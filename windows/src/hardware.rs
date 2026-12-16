//! Device identities come from Windows. Advertise a codec only after a real encode.
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io,
    mem::{offset_of, size_of},
    os::windows::process::CommandExt,
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};
use windows::{
    Wdk::Graphics::Direct3D::*,
    Win32::{Foundation::LUID, Graphics::Dxgi::*},
};
use windows_sys::Win32::{
    Foundation::{FreeLibrary, ERROR_INSUFFICIENT_BUFFER},
    System::{
        LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
        SystemInformation::{
            GetLogicalProcessorInformationEx, RelationAll, RelationProcessorCore,
            RelationProcessorPackage, GROUP_AFFINITY, PROCESSOR_RELATIONSHIP,
            SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
        },
        Threading::CREATE_NO_WINDOW,
    },
};
use winreg::{enums::HKEY_LOCAL_MACHINE, RegKey};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Inventory {
    pub cpus: Vec<Cpu>,
    pub devices: Vec<Device>,
}

impl Inventory {
    pub fn cores(&self) -> usize {
        self.cpus.iter().map(|cpu| cpu.cores).sum()
    }

    pub fn threads(&self) -> usize {
        self.cpus.iter().map(|cpu| cpu.threads).sum()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cpu {
    pub name: String,
    pub cores: usize,
    pub threads: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Device {
    /// Persistent selection key. Never persist an ordinal in place of this key.
    pub id: String,
    pub name: String,
    pub backend: String,
    /// CUDA ordinal for NVENC, DXGI adapter number for QSV and AMF.
    pub index: usize,
    /// Current Windows adapter LUID for matching performance counters.
    pub luid: u64,
    pub h264: bool,
    pub hevc: bool,
    pub av1: bool,
}

fn wait(child: &mut Child, timeout: Duration) -> io::Result<ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        let error = match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(30));
                continue;
            }
            Ok(None) => io::Error::new(io::ErrorKind::TimedOut, "Hardware probe"),
            Err(error) => error,
        };
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
}

fn processor_name(logical: usize) -> String {
    let path = format!(r"HARDWARE\DESCRIPTION\System\CentralProcessor\{logical}");
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(path)
        .and_then(|key| key.get_value::<String, _>("ProcessorNameString"))
        .map(|name| name.trim().to_owned())
        .ok()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "CPU".into())
}

// Each physical core belongs to one processor group. A socket can span several
// groups, and a hybrid processor can have both single- and dual-threaded cores.
fn topology(mut bytes: &[u8]) -> Option<Vec<Cpu>> {
    type Record = SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX;
    const HEADER: usize = offset_of!(Record, Anonymous);
    const MASKS: usize = HEADER + offset_of!(PROCESSOR_RELATIONSHIP, GroupMask);
    const COUNT: usize = HEADER + offset_of!(PROCESSOR_RELATIONSHIP, GroupCount);
    let mut cores = Vec::new();
    let mut sockets = Vec::new();
    while !bytes.is_empty() {
        let relation = i32::from_ne_bytes(bytes.get(..4)?.try_into().ok()?);
        let size = u32::from_ne_bytes(bytes.get(4..8)?.try_into().ok()?) as usize;
        if size < HEADER || size > bytes.len() {
            return None;
        }
        let (row, next) = bytes.split_at(size);
        bytes = next;
        if relation != RelationProcessorCore && relation != RelationProcessorPackage {
            continue;
        }
        let count = u16::from_ne_bytes(row.get(COUNT..COUNT + 2)?.try_into().ok()?) as usize;
        let masks = row.get(MASKS..MASKS + count * size_of::<GROUP_AFFINITY>())?;
        let group: Vec<_> = masks
            .chunks_exact(size_of::<GROUP_AFFINITY>())
            .map(|part| {
                // Each chunk is exactly one GROUP_AFFINITY, containing integers only.
                unsafe { part.as_ptr().cast::<GROUP_AFFINITY>().read_unaligned() }
            })
            .collect();
        if relation == RelationProcessorCore {
            cores.push(*group.first()?);
        } else {
            sockets.push(group);
        }
    }
    if cores.is_empty() {
        return None;
    }
    let mut cpus = Vec::new();
    for socket in sockets {
        let mut cpu = Cpu::default();
        for (index, core) in cores.iter().enumerate() {
            if socket
                .iter()
                .any(|a| a.Group == core.Group && a.Mask & core.Mask != 0)
            {
                if cpu.cores == 0 {
                    let logical = cores[..index]
                        .iter()
                        .map(|m| m.Mask.count_ones() as usize)
                        .sum();
                    cpu.name = processor_name(logical);
                }
                cpu.cores += 1;
                cpu.threads += core.Mask.count_ones() as usize;
            }
        }
        if cpu.cores > 0 {
            cpus.push(cpu);
        }
    }
    if cpus.iter().map(|c| c.cores).sum::<usize>() != cores.len() {
        // Some virtual machines expose cores but omit socket relationships.
        return Some(vec![Cpu {
            name: processor_name(0),
            cores: cores.len(),
            threads: cores.iter().map(|m| m.Mask.count_ones() as usize).sum(),
        }]);
    }
    Some(cpus)
}

fn native_processors() -> Option<Vec<Cpu>> {
    let mut bytes = 0;
    unsafe { GetLogicalProcessorInformationEx(RelationAll, std::ptr::null_mut(), &mut bytes) };
    if io::Error::last_os_error().raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32)
        || bytes == 0
    {
        return None;
    }
    // Keep the variable-sized Win32 buffer aligned for the native API.
    let mut data = vec![0usize; (bytes as usize).div_ceil(size_of::<usize>())];
    if unsafe {
        GetLogicalProcessorInformationEx(RelationAll, data.as_mut_ptr().cast(), &mut bytes)
    } == 0
    {
        return None;
    }
    topology(unsafe { std::slice::from_raw_parts(data.as_ptr().cast(), bytes as usize) })
}

fn processors() -> Vec<Cpu> {
    native_processors().unwrap_or_else(|| {
        vec![Cpu {
            name: processor_name(0),
            // A logical thread count is not a physical core count. Zero denotes unknown.
            cores: 0,
            threads: thread::available_parallelism().map_or(1, usize::from),
        }]
    })
}

fn pci_location(luid: LUID) -> Option<String> {
    let mut adapter = D3DKMT_OPENADAPTERFROMLUID {
        AdapterLuid: luid,
        hAdapter: 0,
    };
    let mut address = D3DKMT_ADAPTERADDRESS::default();
    // The D3DKMT handle lives only for the duration of this synchronous query.
    unsafe {
        D3DKMTOpenAdapterFromLuid(&mut adapter).ok().ok()?;
        let mut query = D3DKMT_QUERYADAPTERINFO {
            hAdapter: adapter.hAdapter,
            Type: KMTQAITYPE_ADAPTERADDRESS,
            pPrivateDriverData: std::ptr::addr_of_mut!(address).cast(),
            PrivateDriverDataSize: size_of_val(&address) as u32,
        };
        let result = D3DKMTQueryAdapterInfo(&mut query);
        let _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER {
            hAdapter: adapter.hAdapter,
        });
        result.ok().ok()?;
    }
    Some(format!(
        "{:02x}:{:02x}.{}",
        address.BusNumber, address.DeviceNumber, address.FunctionNumber
    ))
}

fn cuda_ordinals() -> HashMap<u64, usize> {
    // DXGI numbers include Intel and AMD devices. CUDA has its own enumeration
    // order, which can even differ from nvidia-smi on multi-GPU systems.
    let mut result = HashMap::new();
    unsafe {
        let dll = LoadLibraryExW(
            windows_sys::core::w!("nvcuda.dll"),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if dll.is_null() {
            return result;
        }
        if let (Some(init), Some(count), Some(luid)) = (
            GetProcAddress(dll, c"cuInit".as_ptr().cast()),
            GetProcAddress(dll, c"cuDeviceGetCount".as_ptr().cast()),
            GetProcAddress(dll, c"cuDeviceGetLuid".as_ptr().cast()),
        ) {
            let init: unsafe extern "system" fn(u32) -> i32 = std::mem::transmute(init);
            let count: unsafe extern "system" fn(*mut i32) -> i32 = std::mem::transmute(count);
            let luid: unsafe extern "system" fn(*mut u8, *mut u32, i32) -> i32 =
                std::mem::transmute(luid);
            let mut cards = 0;
            if init(0) == 0 && count(&mut cards) == 0 {
                for ordinal in 0..cards {
                    let mut bytes = [0; 8];
                    let mut mask = 0;
                    if luid(bytes.as_mut_ptr(), &mut mask, ordinal) == 0 {
                        result.insert(u64::from_le_bytes(bytes), ordinal as usize);
                    }
                }
            }
        }
        FreeLibrary(dll);
    }
    result
}

pub fn adapters() -> io::Result<Vec<Device>> {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.map_err(io::Error::other)?;
    let mut devices = Vec::new();
    let mut cuda = None;
    for ordinal in 0.. {
        let adapter = match unsafe { factory.EnumAdapters1(ordinal) } {
            Ok(adapter) => adapter,
            Err(error) if error.code() == DXGI_ERROR_NOT_FOUND || !devices.is_empty() => break,
            Err(error) => return Err(io::Error::other(error)),
        };
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            // A disappearing adapter must not hide another GPU at a later ordinal.
            continue;
        };
        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }
        let luid = ((desc.AdapterLuid.HighPart as u64) << 32) | desc.AdapterLuid.LowPart as u64;
        let location = pci_location(desc.AdapterLuid).unwrap_or_else(|| format!("luid-{luid:x}"));
        let id = format!(
            "pci-{:04x}-{:04x}-{:08x}-{location}",
            desc.VendorId, desc.DeviceId, desc.SubSysId
        );
        let mut index = ordinal as usize;
        let backend = match desc.VendorId {
            0x10de => match cuda.get_or_insert_with(cuda_ordinals).get(&luid) {
                Some(&cuda_index) => {
                    index = cuda_index;
                    "nvenc"
                }
                None => "unknown",
            },
            0x8086 => "qsv",
            0x1002 => "amf",
            _ => "unknown",
        };
        devices.push(Device {
            id,
            name: String::from_utf16_lossy(&desc.Description)
                .trim_end_matches('\0')
                .trim()
                .to_owned(),
            backend: backend.into(),
            index,
            luid,
            ..Device::default()
        });
    }
    Ok(devices)
}

/// Arguments before the first input and in the output section, respectively.
pub fn device_args(device: &Device) -> (Vec<String>, Vec<String>) {
    match device.backend.as_str() {
        "nvenc" => (vec![], vec!["-gpu".into(), device.index.to_string()]),
        "qsv" => (vec!["-qsv_device".into(), device.index.to_string()], vec![]),
        // AMF accepts a D3D11 device context. Without it, a working default GPU
        // could make a second adapter look supported or receive its jobs.
        "amf" => (
            vec![
                "-init_hw_device".into(),
                format!("d3d11va=expander:{}", device.index),
            ],
            vec![],
        ),
        _ => (vec![], vec![]),
    }
}

fn probe(ffmpeg: &Path, device: &Device, codec: &str) -> io::Result<bool> {
    let encoder = match device.backend.as_str() {
        "cpu" => match codec {
            "h264" => "libx264".to_owned(),
            "hevc" => "libx265".to_owned(),
            _ => "libsvtav1".to_owned(),
        },
        "unknown" => return Ok(false),
        backend => format!("{codec}_{backend}"),
    };
    let (input, output) = device_args(device);
    let mut command = Command::new(ffmpeg);
    command
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-filter_threads",
            "1",
        ])
        .args(input)
        .args([
            "-f",
            "lavfi",
            "-i",
            "color=size=320x240:rate=25",
            "-frames:v",
            "3",
            "-c:v",
            &encoder,
        ])
        .args(output);
    if device.backend == "cpu" {
        command.args(["-threads", "2"]);
        match codec {
            "hevc" => {
                command.args(["-x265-params", "pools=none"]);
            }
            "av1" => {
                command.args(["-preset", "12", "-svtav1-params", "lp=2"]);
            }
            _ => {}
        }
    } else {
        command.args(["-pix_fmt", "nv12"]);
    }
    let mut child = command
        .args(["-f", "null", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    match wait(&mut child, Duration::from_secs(7)) {
        Ok(status) => Ok(status.success()),
        Err(error) if error.kind() == io::ErrorKind::TimedOut => Ok(false),
        Err(error) => Err(error),
    }
}

pub fn detect(dir: &Path) -> io::Result<Inventory> {
    let mut ffmpeg = dir.join("ffmpeg-real.exe");
    if !ffmpeg.is_file() {
        ffmpeg = dir.join("ffmpeg.exe");
    }
    if !ffmpeg.is_file() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "FFmpeg"));
    }
    let cpus = processors();
    let devices = probe_devices(adapters(), |device, codec| probe(&ffmpeg, device, codec))?;
    Ok(Inventory { cpus, devices })
}

fn probe_devices(
    gpus: io::Result<Vec<Device>>,
    mut test: impl FnMut(&Device, &str) -> io::Result<bool>,
) -> io::Result<Vec<Device>> {
    // DXGI may be unavailable in a remote session or without a display driver.
    // Always check the software encoders, even if a GPU probe failed earlier.
    let mut devices = gpus.unwrap_or_default();
    devices.push(Device {
        id: "cpu".into(),
        name: "CPU".into(),
        backend: "cpu".into(),
        ..Device::default()
    });
    let mut error = None;
    for device in &mut devices {
        let mut supported = |codec| {
            test(device, codec).unwrap_or_else(|e| {
                error = Some(e);
                false
            })
        };
        let caps = [supported("h264"), supported("hevc"), supported("av1")];
        [device.h264, device.hevc, device.av1] = caps;
    }
    if let Some(error) = error {
        if !devices.iter().any(|d| d.h264 || d.hevc || d.av1) {
            return Err(error);
        }
    }
    Ok(devices)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_reports_physical_cores_without_wmi() {
        let cpus = native_processors().expect("Win32 processor topology");
        assert!(!cpus.is_empty());
        for cpu in cpus {
            assert!(!cpu.name.is_empty());
            assert!(cpu.cores > 0 && cpu.threads >= cpu.cores);
        }
    }

    #[test]
    fn inconsistent_records_do_not_loop_or_read_past_buffer() {
        assert!(topology(&[]).is_none());
        assert!(topology(&[0; 8]).is_none());
        assert!(topology(&[0, 0, 0, 0, 8, 0, 0, 0]).is_none());
        assert!(topology(&[0, 0, 0, 0, 255, 0, 0, 0]).is_none());
    }

    #[test]
    fn cpu_encoders_survive_unavailable_dxgi_and_empty_adapter_list() {
        for devices in [Err(io::Error::other("DXGI unavailable")), Ok(Vec::new())] {
            let devices = probe_devices(devices, |device, codec| {
                assert_eq!(device.backend, "cpu");
                Ok(codec == "h264")
            })
            .unwrap();
            assert_eq!(devices.len(), 1);
            assert!(devices[0].h264 && !devices[0].hevc && !devices[0].av1);
        }
    }

    #[test]
    fn driver_failure_is_confined_to_one_adapter_and_codec() {
        let gpus = ["nvenc", "qsv", "amf"].map(|backend| Device {
            backend: backend.into(),
            ..Device::default()
        });
        let devices = probe_devices(Ok(gpus.into()), |device, codec| {
            if device.backend == "nvenc" && codec == "h264" {
                Err(io::Error::other("Driver failed"))
            } else {
                Ok(true)
            }
        })
        .unwrap();
        assert!(!devices[0].h264 && devices[0].hevc);
        assert_eq!(devices.len(), 4);
        assert!(devices[1..].iter().all(|d| d.h264 && d.hevc && d.av1));
        assert!(probe_devices(Ok(Vec::new()), |_, _| Err(io::Error::other("FFmpeg"))).is_err());
    }

    #[test]
    fn selection_is_per_adapter_and_per_encoder() {
        let mut device = Device {
            backend: "nvenc".into(),
            index: 2,
            ..Device::default()
        };
        assert_eq!(device_args(&device).1, ["-gpu", "2"]);
        device.backend = "qsv".into();
        assert_eq!(device_args(&device).0, ["-qsv_device", "2"]);
        device.backend = "amf".into();
        assert_eq!(
            device_args(&device).0,
            ["-init_hw_device", "d3d11va=expander:2"]
        );
        device.backend = "cpu".into();
        assert_eq!(device_args(&device), (vec![], vec![]));
    }
}
