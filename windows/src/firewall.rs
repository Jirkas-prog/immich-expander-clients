use base64::{engine::general_purpose::STANDARD, Engine};
use std::{io, net::Ipv4Addr, os::windows::process::CommandExt, path::PathBuf, process::Command};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Endpoint {
    pub peer: Option<Ipv4Addr>,
    pub local: Option<Ipv4Addr>,
    pub port: u16,
}

#[derive(Clone, Copy)]
pub enum Action {
    Read,
    Open,
    Close,
}

#[derive(Clone, Copy, PartialEq)]
pub enum State {
    Open,
    Closed,
    Unmanaged,
    Different,
    Incomplete,
    Failed(i32),
}

fn literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn encoded(value: &str) -> String {
    STANDARD.encode(
        value
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>(),
    )
}

pub fn apply(target: Endpoint, action: Action) -> io::Result<State> {
    let exe = std::env::current_exe()?;
    let windows = std::env::var_os("SystemRoot").ok_or_else(|| io::Error::other("SystemRoot"))?;
    let shell = PathBuf::from(windows).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let run = |op: &str, elevate: bool| -> io::Result<i32> {
        let mut call = format!(
            "& {{\n{}\n}} -Operation {} -Program {} -Port {}",
            include_str!("../firewall.ps1"),
            op,
            literal(&exe.to_string_lossy()),
            target.port
        );
        if let Some(ip) = target.peer {
            call.push_str(&format!(" -Peer {ip}"));
        }
        if let Some(ip) = target.local {
            call.push_str(&format!(" -Endpoint {ip}"));
        }
        let payload = encoded(&call);
        let mut child = Command::new(&shell);
        child
            .creation_flags(0x08000000)
            .args(["-NoLogo", "-NoProfile", "-NonInteractive"]);
        if elevate {
            let launch = format!("try {{ $p=Start-Process -FilePath {} -Verb RunAs -WindowStyle Hidden -ArgumentList '-NoLogo -NoProfile -NonInteractive -EncodedCommand {}' -Wait -PassThru -ErrorAction Stop; exit $p.ExitCode }} catch {{ if ($_.Exception.NativeErrorCode -eq 1223) {{ exit 1223 }}; exit 1 }}",literal(&shell.to_string_lossy()),payload);
            child.args(["-Command", &launch]);
        } else {
            child.args(["-EncodedCommand", &payload]);
        }
        Ok(child.status()?.code().unwrap_or(-1))
    };
    if !matches!(action, Action::Read) {
        let code = run(
            if matches!(action, Action::Open) {
                "open"
            } else {
                "close"
            },
            true,
        )?;
        if code != 0 {
            return Ok(State::Failed(code));
        }
    }
    Ok(match run("status", false)? {
        0 => State::Open,
        2 => State::Closed,
        3 => State::Unmanaged,
        4 => State::Different,
        5 => State::Incomplete,
        code => State::Failed(code),
    })
}
