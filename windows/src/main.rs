#![windows_subsystem = "windows"]
mod encoder;
mod firewall;
mod instance;
mod network;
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
    if has("--diagnose") {
        let cfg = Settings::load()?;
        let nets = network::discover()?;
        let (address, route, mode) = network::decide(&cfg, &nets, false);
        let key_ok = settings::secret()?.len() == 44;
        println!(
            "{}",
            serde_json::json!({"version":env!("CARGO_PKG_VERSION"),"enabled":cfg.enabled,"homeOnly":cfg.home_only,"mode":format!("{mode:?}"),"endpoint":address.map(|a|format!("{a}:{}",cfg.port)),"selectedProfiles":nets.lans.len(),"atHomeOrAllowed":route.is_some(),"autostart":settings::autostart()?,"pairingReadable":key_ok})
        );
        return Ok(());
    }
    if has("--gpu-check") {
        if !encoder::test_gpu(&dir)? {
            return Err(io::Error::other("H.264 NVENC test failed").into());
        }
        println!("H.264 NVENC: OK");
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
    let hidden = has("--tray") || has("--test-peer");
    let cfg = Settings::load()?;
    let key = settings::secret()?;
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Immich Expander")
            .with_inner_size([790., 670.])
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
