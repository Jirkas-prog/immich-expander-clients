//! CPU and scheduling policy for one isolated ffmpeg-over-ip process tree.
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    ffi::CStr,
    io,
    mem::{size_of, size_of_val},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    process::Child,
    ptr::{null, null_mut},
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, HANDLE},
    System::{
        JobObjects::*,
        Performance::*,
        SystemInformation::{
            GetLogicalProcessorInformation, GetTickCount, RelationProcessorCore,
            SYSTEM_LOGICAL_PROCESSOR_INFORMATION,
        },
        Threading::*,
    },
    UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    pub cpu_percent: u8,
    pub gpu_percent: u8,
    pub max_cores: usize,
    pub idle_seconds: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            cpu_percent: 100,
            gpu_percent: 100,
            max_cores: 0,
            idle_seconds: 0,
        }
    }
}

#[derive(Clone, Default, Debug)]
pub struct Report {
    pub idle_seconds: u32,
    pub paused: bool,
    pub gpu_percent: Option<u8>,
    pub gpu_fallback: bool,
    pub error: Option<String>,
}

pub fn idle_seconds() -> u32 {
    let mut last = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // Both timestamps use the same 32-bit tick clock, which wraps after 49.7 days.
    unsafe {
        if GetLastInputInfo(&mut last) == 0 {
            return 0;
        }
        GetTickCount().wrapping_sub(last.dwTime) / 1000
    }
}

fn core_mask(max: usize) -> io::Result<usize> {
    let mut allowed = 0;
    let mut system = 0;
    let mut bytes = 0;
    unsafe {
        if GetProcessAffinityMask(GetCurrentProcess(), &mut allowed, &mut system) == 0 {
            return Err(io::Error::last_os_error());
        }
        if max == 0 {
            return Ok(allowed);
        }
        GetLogicalProcessorInformation(null_mut(), &mut bytes);
        if bytes == 0
            || io::Error::last_os_error().raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32)
        {
            return Err(io::Error::last_os_error());
        }
    }
    let mut topology = vec![
        SYSTEM_LOGICAL_PROCESSOR_INFORMATION::default();
        bytes as usize / size_of::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION>()
    ];
    if unsafe { GetLogicalProcessorInformation(topology.as_mut_ptr(), &mut bytes) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // Count physical cores and retain both SMT siblings where Windows permits them.
    let mask = topology
        .iter()
        .filter(|item| item.Relationship == RelationProcessorCore)
        .map(|item| item.ProcessorMask & allowed)
        .filter(|mask| *mask != 0)
        .take(max)
        .fold(0, |mask, part| mask | part);
    if mask == 0 {
        return Err(io::Error::other("No available processor cores"));
    }
    Ok(mask)
}

fn set_affinity(job: &OwnedHandle, affinity: usize) -> io::Result<()> {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if affinity != 0 {
        limits.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_AFFINITY;
        limits.BasicLimitInformation.Affinity = affinity;
    }
    if unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of_val(&limits) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn set_cpu(job: &OwnedHandle, percent: u8) -> io::Result<()> {
    let mut rate = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION::default();
    if percent < 100 {
        rate.ControlFlags =
            JOB_OBJECT_CPU_RATE_CONTROL_ENABLE | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP;
        rate.Anonymous.CpuRate = u32::from(percent) * 100;
    }
    if unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectCpuRateControlInformation,
            (&rate as *const JOBOBJECT_CPU_RATE_CONTROL_INFORMATION).cast(),
            size_of_val(&rate) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn kill_on_close(child: &Child) -> io::Result<OwnedHandle> {
    let handle = unsafe { CreateJobObjectW(null(), null()) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    let job = unsafe { OwnedHandle::from_raw_handle(handle) };
    set_affinity(&job, 0)?;
    if unsafe { AssignProcessToJobObject(handle, child.as_raw_handle()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(job)
}

pub struct Governor {
    job: OwnedHandle,
    limits: Limits,
    changes: Option<mpsc::Sender<Limits>>,
    report: Arc<Mutex<Report>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Governor {
    pub fn attach(child: &Child) -> io::Result<Self> {
        let job = kill_on_close(child)?;
        let watched = job.try_clone()?;
        let report = Arc::new(Mutex::new(Report::default()));
        let shared = report.clone();
        let (changes, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("encoder-policy".into())
            .spawn(move || supervise(watched, rx, shared))?;
        Ok(Self {
            job,
            limits: Limits::default(),
            changes: Some(changes),
            report,
            worker: Some(worker),
        })
    }

    pub fn configure(&mut self, limits: Limits) -> io::Result<()> {
        if !(1..=100).contains(&limits.cpu_percent) || !(1..=100).contains(&limits.gpu_percent) {
            return Err(io::Error::other("Invalid encoder percentage"));
        }
        if self.worker.as_ref().is_none_or(|t| t.is_finished()) {
            return Err(io::Error::other("Encoder policy worker stopped"));
        }
        if limits == self.limits {
            return Ok(());
        }
        if limits.max_cores != self.limits.max_cores {
            set_affinity(&self.job, core_mask(limits.max_cores)?)?;
        }
        if limits.cpu_percent != self.limits.cpu_percent {
            if let Err(err) = set_cpu(&self.job, limits.cpu_percent) {
                if limits.max_cores != self.limits.max_cores {
                    set_affinity(&self.job, core_mask(self.limits.max_cores)?)?;
                }
                return Err(err);
            }
        }
        self.changes
            .as_ref()
            .unwrap()
            .send(limits)
            .map_err(|_| io::Error::other("Encoder policy worker stopped"))?;
        self.limits = limits;
        Ok(())
    }

    pub fn status(&self) -> Report {
        let mut current = self.report.lock().unwrap().clone();
        current.idle_seconds = idle_seconds();
        current.paused = current.idle_seconds < self.limits.idle_seconds;
        current
    }
}

impl Drop for Governor {
    fn drop(&mut self) {
        self.changes.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[link(name = "ntdll")]
extern "system" {
    fn NtSuspendProcess(process: HANDLE) -> i32;
    fn NtResumeProcess(process: HANDLE) -> i32;
}

struct Encoder {
    handle: OwnedHandle,
    started: Instant,
    paused: bool,
    software: bool,
}

impl Encoder {
    fn from_job(job: &OwnedHandle, pid: u32) -> Option<Self> {
        let raw = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SUSPEND_RESUME,
                0,
                pid,
            )
        };
        if raw.is_null() {
            return None;
        }
        let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
        // Check the open handle, not just the PID, in case a process exited and Windows reused it.
        let mut member = 0;
        let mut name = [0u16; 1024];
        let mut size = name.len() as u32;
        if unsafe { IsProcessInJob(raw, job.as_raw_handle(), &mut member) } == 0
            || member == 0
            || unsafe { QueryFullProcessImageNameW(raw, 0, name.as_mut_ptr(), &mut size) } == 0
        {
            return None;
        }
        let path = String::from_utf16_lossy(&name[..size as usize]);
        if !path
            .rsplit('\\')
            .next()?
            .eq_ignore_ascii_case("ffmpeg-real.exe")
        {
            return None;
        }
        Some(Self {
            handle,
            started: Instant::now(),
            paused: false,
            software: false,
        })
    }

    fn pause(&mut self, value: bool) -> io::Result<()> {
        if value == self.paused {
            return Ok(());
        }
        let status = unsafe {
            if value {
                NtSuspendProcess(self.handle.as_raw_handle())
            } else {
                NtResumeProcess(self.handle.as_raw_handle())
            }
        };
        if status < 0 {
            return Err(io::Error::other(format!(
                "Encoder pause/resume: {status:#x}"
            )));
        }
        self.paused = value;
        Ok(())
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        let _ = self.pause(false);
    }
}

fn refresh(job: &OwnedHandle, engines: &mut HashMap<u32, Encoder>) -> io::Result<()> {
    // Server + at most eight launcher/engine pairs, with room for probes and shutdown races.
    #[repr(C)]
    struct Members {
        assigned: u32,
        returned: u32,
        ids: [usize; 128],
    }
    let mut members = Members {
        assigned: 0,
        returned: 0,
        ids: [0; 128],
    };
    if unsafe {
        QueryInformationJobObject(
            job.as_raw_handle(),
            JobObjectBasicProcessIdList,
            (&mut members as *mut Members).cast(),
            size_of_val(&members) as u32,
            null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let ids = &members.ids[..members.returned as usize];
    engines.retain(|pid, _| ids.contains(&(*pid as usize)));
    for &id in ids {
        if let std::collections::hash_map::Entry::Vacant(slot) = engines.entry(id as u32) {
            if let Some(engine) = Encoder::from_job(job, id as u32) {
                slot.insert(engine);
            }
        }
        if let Some(engine) = engines.get_mut(&(id as u32)) {
            if !engine.software {
                let name: Vec<_> = format!("Local\\ImmichExpanderCPU-{id}\0")
                    .encode_utf16()
                    .collect();
                let marker = unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, 0, name.as_ptr()) };
                if !marker.is_null() {
                    drop(unsafe { OwnedHandle::from_raw_handle(marker) });
                    engine.software = true;
                }
            }
        }
    }
    Ok(())
}

struct GpuMeter {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
}

impl Drop for GpuMeter {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}

impl GpuMeter {
    fn open() -> Option<Self> {
        let mut query = null_mut();
        if unsafe { PdhOpenQueryA(null(), 0, &mut query) } != 0 {
            return None;
        }
        let mut meter = Self {
            query,
            counter: null_mut(),
        };
        let path = c"\\GPU Engine(*)\\Utilization Percentage";
        if unsafe { PdhAddEnglishCounterA(query, path.as_ptr().cast(), 0, &mut meter.counter) } != 0
        {
            return None;
        }
        // Rates need two consecutive samples.
        unsafe {
            PdhCollectQueryData(query);
        }
        Some(meter)
    }

    fn utilization(&self, engines: &HashMap<u32, Encoder>) -> Option<u8> {
        let mut bytes = 0;
        let mut count = 0;
        unsafe {
            if PdhCollectQueryData(self.query) != 0
                || PdhGetFormattedCounterArrayA(
                    self.counter,
                    PDH_FMT_DOUBLE,
                    &mut bytes,
                    &mut count,
                    null_mut(),
                ) != PDH_MORE_DATA
            {
                return None;
            }
        }
        // PDH places the names after the array in the same aligned allocation.
        let mut data = vec![
            PDH_FMT_COUNTERVALUE_ITEM_A::default();
            (bytes as usize).div_ceil(size_of::<PDH_FMT_COUNTERVALUE_ITEM_A>())
        ];
        if unsafe {
            PdhGetFormattedCounterArrayA(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut bytes,
                &mut count,
                data.as_mut_ptr(),
            )
        } != 0
        {
            return None;
        }
        let mut totals: HashMap<&str, f64> = HashMap::new();
        for item in data.get(..count as usize)? {
            if item.szName.is_null() || item.FmtValue.CStatus > PDH_CSTATUS_NEW_DATA {
                continue;
            }
            let Ok(name) = unsafe { CStr::from_ptr(item.szName.cast()) }.to_str() else {
                continue;
            };
            let Some((pid, engine)) = name.strip_prefix("pid_").and_then(|n| n.split_once('_'))
            else {
                continue;
            };
            if !engine.contains("engtype_VideoEncode") {
                continue;
            }
            let Ok(pid) = pid.parse::<u32>() else {
                continue;
            };
            if engines.get(&pid).is_some_and(|p| !p.software) {
                *totals.entry(engine).or_default() +=
                    unsafe { item.FmtValue.Anonymous.doubleValue };
            }
        }
        totals
            .values()
            .copied()
            .reduce(f64::max)
            .map(|p| p.round().clamp(0., 100.) as u8)
    }
}

// VideoEncode counters are per-engine averages. Adjust the next second's active
// fraction from measured work. When WDDM lacks counters, enforce a time budget.
fn gpu_duty(previous: f64, target: u8, measured: Option<u8>) -> f64 {
    if target >= 100 {
        return 1.;
    }
    let target = f64::from(target);
    match measured {
        Some(0) => 1.,
        // Frames already submitted to the driver keep running after suspension.
        // Let feedback compensate for that delay while preserving forward progress.
        Some(load) => (previous * target / f64::from(load)).clamp(0.01, 1.),
        None => target / 100.,
    }
}

fn supervise(job: OwnedHandle, changes: mpsc::Receiver<Limits>, shared: Arc<Mutex<Report>>) {
    let mut limits = Limits::default();
    let mut engines = HashMap::new();
    let mut meter = None;
    let mut duty = 1.;
    let mut report = Report::default();
    let mut interval = None::<Instant>;
    loop {
        if interval.is_none_or(|t| t.elapsed() >= Duration::from_secs(1)) {
            report.error = refresh(&job, &mut engines).err().map(|e| e.to_string());
            let gpu = engines.values().any(|e| !e.software);
            report.gpu_percent = if gpu {
                if meter.is_none() {
                    meter = GpuMeter::open();
                }
                meter.as_ref().and_then(|m| m.utilization(&engines))
            } else {
                meter = None;
                None
            };
            report.gpu_fallback = gpu && limits.gpu_percent < 100 && report.gpu_percent.is_none();
            duty = if gpu {
                gpu_duty(duty, limits.gpu_percent, report.gpu_percent)
            } else {
                1.
            };
            // Counter collection itself must never consume the encoder's time slice.
            interval = Some(Instant::now());
        }

        report.idle_seconds = idle_seconds();
        report.paused = report.idle_seconds < limits.idle_seconds;
        let phase = interval.unwrap().elapsed();
        let budget = Duration::from_secs_f64(duty);
        for engine in engines.values_mut() {
            // Let ffmpeg-over-ip establish stdin/stdout before the first pause.
            let throttle = !engine.software && duty < 1. && phase >= budget;
            let pause =
                engine.started.elapsed() >= Duration::from_secs(3) && (report.paused || throttle);
            if let Err(e) = engine.pause(pause) {
                report.error = Some(e.to_string());
            }
        }
        *shared.lock().unwrap() = report.clone();
        let boundary = if phase < budget {
            budget
        } else {
            Duration::from_secs(1)
        };
        let timeout = boundary
            .saturating_sub(phase)
            .min(Duration::from_millis(250));
        match changes.recv_timeout(timeout) {
            Ok(new) => {
                limits = new;
                interval = None;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gpu_time_budget_and_feedback() {
        assert_eq!(gpu_duty(1., 40, None), 0.4);
        assert_eq!(gpu_duty(1., 40, Some(80)), 0.5);
        assert_eq!(gpu_duty(0.5, 40, Some(40)), 0.5);
        assert!(gpu_duty(0.25, 25, Some(28)) < 0.25);
        assert_eq!(gpu_duty(0.5, 40, Some(10)), 1.);
        assert_eq!(gpu_duty(0.5, 100, Some(100)), 1.);
    }

    #[test]
    fn core_selection_respects_affinity() {
        let all = core_mask(0).unwrap();
        let first = core_mask(1).unwrap();
        assert_ne!(first, 0);
        assert_eq!(first & all, first);
        assert_eq!(core_mask(usize::MAX).unwrap(), all);
    }

    #[test]
    #[ignore = "requires EXPANDER_ENGINE_EXE pointing to the bundled ffmpeg-real.exe and an NVIDIA GPU"]
    fn limits_pause_and_resume_real_encoding() {
        use std::{
            io::{BufRead, BufReader},
            os::windows::process::CommandExt,
            process::{Command, Stdio},
        };
        let exe = std::env::var_os("EXPANDER_ENGINE_EXE").unwrap();
        let mut child = Command::new(exe)
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-re",
                "-i",
                "testsrc2=size=1280x720:rate=25",
                "-t",
                "18",
                "-progress",
                "pipe:1",
                "-stats_period",
                "0.2",
                "-c:v",
                "h264_nvenc",
                "-f",
                "null",
                "-",
            ])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut control = Governor::attach(&child).unwrap();
        control
            .configure(Limits {
                cpu_percent: 40,
                gpu_percent: 80,
                max_cores: 2,
                idle_seconds: u32::MAX,
            })
            .unwrap();
        let mut mask = 0;
        let mut system = 0;
        assert_ne!(
            unsafe { GetProcessAffinityMask(child.as_raw_handle(), &mut mask, &mut system) },
            0
        );
        assert_eq!(mask, core_mask(2).unwrap());
        let mut rate = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION::default();
        assert_ne!(
            unsafe {
                QueryInformationJobObject(
                    control.job.as_raw_handle(),
                    JobObjectCpuRateControlInformation,
                    (&mut rate as *mut JOBOBJECT_CPU_RATE_CONTROL_INFORMATION).cast(),
                    size_of_val(&rate) as u32,
                    null_mut(),
                )
            },
            0
        );
        assert_eq!(unsafe { rate.Anonymous.CpuRate }, 4000);
        let (sender, receiver) = mpsc::channel();
        let stdout = child.stdout.take().unwrap();
        let reader = thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some(time) = line
                    .strip_prefix("out_time_us=")
                    .and_then(|v| v.parse::<u64>().ok())
                {
                    if sender.send(time).is_err() {
                        break;
                    }
                }
            }
        });
        thread::sleep(Duration::from_secs(5));
        let before = receiver
            .try_iter()
            .max()
            .expect("No encoded frames before pause");
        assert!(before > 0 && control.status().paused);
        println!("Paused at {before} us, policy {:?}", control.status());
        assert!(matches!(
            receiver.recv_timeout(Duration::from_secs(1)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        control.configure(Limits::default()).unwrap();
        assert_ne!(
            unsafe { GetProcessAffinityMask(child.as_raw_handle(), &mut mask, &mut system) },
            0
        );
        assert_eq!(mask, core_mask(0).unwrap());
        assert!(receiver.recv_timeout(Duration::from_secs(3)).unwrap() > before);
        drop(control);
        child.wait().unwrap();
        reader.join().unwrap();
    }
}
