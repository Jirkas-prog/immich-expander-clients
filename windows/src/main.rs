#![windows_subsystem = "windows"]
mod ai;
mod encoder;
mod firewall;
mod governor;
mod hardware;
mod instance;
mod network;
mod routing;
mod settings;
mod telemetry;
mod ui;
mod worker;

use instance::{Instance, Signal};
use settings::Settings;
use std::{io, path::PathBuf};

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let has = |s: &str| args.iter().any(|a| a == s);
    let exe = std::env::current_exe()?;
    let dir: PathBuf = exe
        .parent()
        .ok_or_else(|| io::Error::other("Missing executable directory"))?
        .into();
    if has("--version") {
        println!("Immich Expander Desktop {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if has("--hardware") || has("--hardware-check") {
        let devices = hardware::detect(&dir)?;
        println!("{}", serde_json::to_string_pretty(&devices)?);
        if has("--hardware-check") {
            for dev in &devices.devices {
                for codec in routing::Codec::ALL {
                    if codec.supports(dev) {
                        routing::check_device(&dir, dev, codec)?;
                        println!("{} · {} OK", dev.name, codec.label());
                    }
                }
            }
        }
        return Ok(());
    }
    if has("--diagnose") {
        let cfg = Settings::load()?;
        let nets = network::discover()?;
        let (address, route, mode) = network::decide(&cfg, &nets, false);
        let key_ok = settings::pairing_readable();
        println!(
            "{}",
            serde_json::json!({"version":env!("CARGO_PKG_VERSION"),"enabled":cfg.enabled,"maxJobs":cfg.max_jobs,"drain":cfg.drain,"limits":cfg.performance.limits,"homeOnly":cfg.home_only,"mode":format!("{mode:?}"),"endpoint":address.map(|a|format!("{a}:{}",cfg.port)),"selectedProfiles":nets.lans.len(),"atHomeOrAllowed":route.is_some(),"autostart":settings::autostart()?,"pairingReadable":key_ok,"ai":cfg.ai})
        );
        return Ok(());
    }
    if has("--gpu-check") {
        let inv = hardware::detect(&dir)?;
        let cfg = Settings::load()?;
        let dev = routing::resolve(&inv, routing::Codec::H264, &cfg.performance.encoders[0])
            .ok_or_else(|| io::Error::other("Selected H.264 encoder unavailable"))?;
        routing::check_device(&dir, dev, routing::Codec::H264)?;
        println!("H.264 · {} OK", dev.name);
        return Ok(());
    }
    let request = if has("--quit") {
        Some(Signal::Quit)
    } else if has("--end-test") {
        Some(Signal::End)
    } else if has("--test-peer") {
        Some(Signal::Trial)
    } else if has("--tray") {
        None
    } else {
        Some(Signal::Open)
    };
    let Some((_process_guard, instance)) = Instance::new(request)? else {
        return Ok(());
    };
    let cfg = Settings::load()?;
    let hidden = cfg.start_hidden(has("--tray"), has("--test-peer"));
    let key = settings::secret()?;
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Immich Expander")
            .with_inner_size([900., 745.])
            .with_min_inner_size([450., 390.])
            .with_icon(ui::app_icon())
            .with_visible(!hidden),
        ..Default::default()
    };
    eframe::run_native(
        "Immich Expander",
        options,
        Box::new(move |cc| {
            Ok(Box::new(ui::Desktop::new(
                cc, cfg, key, dir, instance, hidden,
            )?))
        }),
    )?;
    Ok(())
}
fn main() {
    // ffmpeg-over-ip invokes its sibling ffmpeg.exe with pipes and an authenticated
    // file-I/O session. Handle that path before interpreting any desktop options.
    if std::env::current_exe().ok().is_some_and(|p| {
        p.file_name()
            .is_some_and(|f| f.eq_ignore_ascii_case("ffmpeg.exe"))
    }) {
        let code = routing::launch().unwrap_or_else(|error| {
            eprintln!("Immich Expander: {error}");
            1
        });
        std::process::exit(code);
    }
    if let Err(e) = run() {
        let text = e.to_string();
        eprintln!("{text}");
        if !std::env::args().skip(1).any(|s| s.starts_with("--")) {
            let msg: Vec<u16> = text.encode_utf16().chain([0]).collect();
            let title: Vec<u16> = "Immich Expander".encode_utf16().chain([0]).collect();
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
                    std::ptr::null_mut(),
                    msg.as_ptr(),
                    title.as_ptr(),
                    0x10,
                );
            }
        }
        std::process::exit(1);
    }
}
