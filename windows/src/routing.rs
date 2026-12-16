//! Translate the transport's codec options locally, keeping the paired address,
//! output format, dimensions, audio and transfer pipes intact.
use crate::{
    governor,
    hardware::{self, Device, Inventory},
    settings::{self, Performance, Settings},
};
use std::{
    io,
    os::windows::{
        io::{FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{GetLastError, ERROR_ALREADY_EXISTS},
    System::Threading::{CreateEventW, CREATE_NO_WINDOW},
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Codec {
    H264,
    Hevc,
    Av1,
}
impl Codec {
    pub const ALL: [Self; 3] = [Self::H264, Self::Hevc, Self::Av1];

    pub fn label(self) -> &'static str {
        match self {
            Self::H264 => "H.264",
            Self::Hevc => "HEVC",
            Self::Av1 => "AV1",
        }
    }

    fn from_encoder(name: &str) -> Option<Self> {
        match name {
            "h264_nvenc" | "h264" | "libx264" => Some(Self::H264),
            "hevc_nvenc" | "hevc" | "libx265" => Some(Self::Hevc),
            "av1_nvenc" | "av1" | "libsvtav1" => Some(Self::Av1),
            _ => None,
        }
    }

    pub fn supports(self, device: &Device) -> bool {
        match self {
            Self::H264 => device.h264,
            Self::Hevc => device.hevc,
            Self::Av1 => device.av1,
        }
    }

    fn encoder(self, device: &Device) -> String {
        if device.backend == "cpu" {
            return ["libx264", "libx265", "libsvtav1"][self as usize].into();
        }
        let codec = ["h264", "hevc", "av1"][self as usize];
        format!("{codec}_{}", device.backend)
    }
}

pub fn resolve<'a>(inventory: &'a Inventory, codec: Codec, id: &str) -> Option<&'a Device> {
    let order = ["nvenc", "qsv", "amf", "cpu"];
    inventory
        .devices
        .iter()
        .filter(|device| codec.supports(device) && (id.is_empty() || id == device.id))
        .filter_map(|device| {
            order
                .iter()
                .position(|&b| b == device.backend)
                .map(|i| (i, device))
        })
        .min_by_key(|(priority, _)| *priority)
        .map(|(_, device)| device)
}

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|p| p[0] == name)
        .map(|p| p[1].as_str())
}

fn translate(args: &[String], device: &Device, codec: Codec) -> io::Result<Vec<String>> {
    let (mut output, device_options) = hardware::device_args(device);
    let software = device.backend == "cpu";
    let nvenc = device.backend == "nvenc";
    let max_rate = flag(args, "-maxrate");
    let mut i = 0;
    while i < args.len() {
        let option = args[i].as_str();
        if !matches!(
            option,
            "-c:v" | "-preset" | "-rc" | "-cq" | "-crf" | "-gpu" | "-pix_fmt" | "-qsv_device"
        ) {
            output.push(args[i].clone());
            i += 1;
            continue;
        }
        let value = args
            .get(i + 1)
            .ok_or_else(|| io::Error::other("Missing FFmpeg argument"))?;
        i += 2;
        match option {
            "-c:v" => {
                output.extend(["-c:v".into(), codec.encoder(device)]);
                output.extend(device_options.iter().cloned());
            }
            "-gpu" | "-qsv_device" => {}
            "-preset" if software => {
                let speed = if codec == Codec::Av1 {
                    "10"
                } else {
                    match value.as_str() {
                        "p1" => "superfast",
                        "p2" => "veryfast",
                        "p3" => "faster",
                        "p4" => "medium",
                        "p5" => "slow",
                        "p6" => "slower",
                        "p7" => "veryslow",
                        _ => value,
                    }
                };
                output.extend(["-preset".into(), speed.into()]);
            }
            "-preset" | "-rc" if !nvenc => {}
            "-crf" | "-cq" if !nvenc => {
                if software {
                    output.extend(["-crf".into(), value.clone()]);
                } else if max_rate.is_none() && flag(args, "-b:v").is_none() {
                    let quality = if device.backend == "amf" {
                        "-qp_i"
                    } else {
                        "-global_quality"
                    };
                    output.extend([quality.into(), value.clone()]);
                    if device.backend == "amf" {
                        output.extend(["-qp_p".into(), value.clone()]);
                    }
                }
            }
            "-pix_fmt" if !nvenc && !software => output.extend(["-pix_fmt".into(), "nv12".into()]),
            _ => output.extend([option.into(), value.clone()]),
        }
    }
    if !software && !nvenc && flag(args, "-b:v").is_none() {
        if let Some(rate) = max_rate {
            let at = output.len().saturating_sub(1);
            output.splice(at..at, ["-b:v".into(), rate.into()]);
        }
    }
    Ok(output)
}

fn marker(name: &str) -> io::Result<(OwnedHandle, bool)> {
    let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let raw = unsafe { CreateEventW(std::ptr::null(), 1, 0, name.as_ptr()) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    let exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    Ok((unsafe { OwnedHandle::from_raw_handle(raw) }, exists))
}

// Only the first live H.264 conversion owns this event. Closing the process
// releases it even when the network peer cancels the job.
fn primary_slot() -> io::Result<Option<OwnedHandle>> {
    let (event, occupied) = marker(r"Local\ImmichExpanderPrimaryH264")?;
    Ok((!occupied).then_some(event))
}

pub fn launch() -> io::Result<i32> {
    let dir = std::env::current_exe()?.parent().unwrap().to_path_buf();
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut software = false;
    let _slot;
    if let Some(codec) = flag(&args, "-c:v").and_then(Codec::from_encoder) {
        let cfg = Settings::load()?.performance;
        let inventory = settings::hardware()?;
        let mut selected = &cfg.encoders[codec as usize];
        if codec == Codec::H264 && !cfg.extra_h264.is_empty() {
            _slot = primary_slot()?;
            if _slot.is_none() {
                selected = &cfg.extra_h264;
            }
        }
        let dev = resolve(&inventory, codec, selected)
            .ok_or_else(|| io::Error::other("Selected encoder unavailable"))?;
        software = dev.backend == "cpu";
        args = translate(&args, dev, codec)?;
    }
    let mut child = Command::new(dir.join("ffmpeg-real.exe"))
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()?;
    let _guard = match governor::kill_on_close(&child) {
        Ok(guard) => guard,
        Err(e) => {
            if let Some(status) = child.try_wait()? {
                return Ok(status.code().unwrap_or(1));
            }
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
    };
    let _cpu_tag = if software {
        Some(marker(&format!(r"Local\ImmichExpanderCPU-{}", child.id()))?)
    } else {
        None
    };
    Ok(child.wait()?.code().unwrap_or(1))
}

pub fn check_selection(
    dir: &Path,
    inventory: &Inventory,
    settings: &Performance,
) -> io::Result<()> {
    for codec in Codec::ALL {
        let id = &settings.encoders[codec as usize];
        if id.is_empty() && resolve(inventory, codec, id).is_none() {
            if codec == Codec::H264 {
                return Err(io::Error::other("H.264"));
            }
            continue;
        }
        let dev = resolve(inventory, codec, id).ok_or_else(|| io::Error::other(codec.label()))?;
        check_device(dir, dev, codec)?;
    }
    if !settings.extra_h264.is_empty() {
        let dev = resolve(inventory, Codec::H264, &settings.extra_h264)
            .ok_or_else(|| io::Error::other("H.264"))?;
        check_device(dir, dev, Codec::H264)?;
    }
    Ok(())
}

pub fn check_device(dir: &Path, device: &Device, codec: Codec) -> io::Result<()> {
    let name = ["h264_nvenc", "hevc_nvenc", "av1_nvenc"][codec as usize];
    let input = [
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=480x270:rate=25",
        "-frames:v",
        "5",
        "-vf",
        "scale=320:180",
        "-c:v",
        name,
        "-preset",
        "p4",
        "-rc",
        "vbr",
        "-cq",
        "23",
        "-maxrate",
        "2500k",
        "-bufsize",
        "5000k",
        "-pix_fmt",
        "yuv420p",
        "-f",
        "null",
        "-",
    ]
    .map(String::from);
    let mut child = Command::new(dir.join("ffmpeg-real.exe"))
        .args(translate(&input, device, codec)?)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            if status.success() {
                return Ok(());
            }
            break;
        }
        if start.elapsed() > Duration::from_secs(12) {
            let _ = child.kill();
            let _ = child.wait();
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(io::Error::other(format!(
        "{} · {}",
        device.name,
        codec.label()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn supported_devices_only_and_explicit_choice() {
        let mut inv = Inventory::default();
        for backend in ["cpu", "qsv", "nvenc"] {
            inv.devices.push(Device {
                id: backend.into(),
                backend: backend.into(),
                h264: true,
                av1: backend != "qsv",
                ..Default::default()
            });
        }
        assert_eq!(resolve(&inv, Codec::H264, "").unwrap().id, "nvenc");
        assert_eq!(resolve(&inv, Codec::H264, "qsv").unwrap().id, "qsv");
        assert!(resolve(&inv, Codec::Av1, "qsv").is_none());
        assert!(resolve(&inv, Codec::H264, "removed").is_none());
    }
    #[test]
    fn h264_translation_keeps_immich_video_and_audio_settings() {
        let input="-i /input.mp4 -c:v h264_nvenc -preset p4 -rc vbr -cq 23 -vf scale=1280:720 -maxrate 2500k -bufsize 5000k -c:a aac /output.mp4".split_whitespace().map(str::to_string).collect::<Vec<_>>();
        let mut dev = Device {
            backend: "qsv".into(),
            index: 2,
            ..Default::default()
        };
        let args = translate(&input, &dev, Codec::H264).unwrap();
        assert_eq!(flag(&args, "-qsv_device"), Some("2"));
        assert_eq!(flag(&args, "-c:v"), Some("h264_qsv"));
        assert_eq!(flag(&args, "-b:v"), Some("2500k"));
        assert_eq!(flag(&args, "-vf"), Some("scale=1280:720"));
        assert_eq!(flag(&args, "-c:a"), Some("aac"));
        dev.backend = "cpu".into();
        let args = translate(&input, &dev, Codec::H264).unwrap();
        assert_eq!(flag(&args, "-crf"), Some("23"));
        assert_eq!(flag(&args, "-c:v"), Some("libx264"));
        assert!(!args.iter().any(|a| a == "-rc" || a == "-cq"));
    }
}
