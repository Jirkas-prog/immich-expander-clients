use crate::{
    governor::Governor,
    network::Route,
    telemetry::{Counted, Meter, MAGIC},
};
use std::{
    collections::HashMap,
    io::{self, BufRead, BufReader, Read},
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    os::windows::process::CommandExt,
    path::Path,
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

pub struct Backend {
    pub address: SocketAddr,
    child: Child,
    pub governor: Governor,
}
impl Backend {
    pub fn start(dir: &Path, key: &str, meter: Arc<Meter>) -> io::Result<Self> {
        for name in [
            "ffmpeg.exe",
            "ffmpeg-real.exe",
            "ffprobe.exe",
            "ffmpeg-over-ip-server.exe",
        ] {
            if !dir.join(name).is_file() {
                return Err(io::Error::new(io::ErrorKind::NotFound, name));
            }
        }
        let local = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?.local_addr()?;
        let mut child = Command::new(dir.join("ffmpeg-over-ip-server.exe"))
            .current_dir(dir)
            .creation_flags(CREATE_NO_WINDOW)
            .env_remove("FFMPEG_OVER_IP_SERVER_CONFIG")
            .env("FFMPEG_OVER_IP_SERVER_ADDRESS", local.to_string())
            .env("FFMPEG_OVER_IP_SERVER_AUTH_SECRET", key)
            .env("FFMPEG_OVER_IP_SERVER_LOG", "stderr")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;
        let governor = match Governor::attach(&child) {
            Ok(j) => j,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        };
        let until = Instant::now() + Duration::from_secs(5);
        // Verify the listener belongs to this process before allowing the paired peer through.
        while !owns_port(local.port(), child.id())? {
            if child.try_wait()?.is_some() || Instant::now() >= until {
                return Err(io::Error::other("Encoder did not open its local listener"));
            }
            thread::sleep(Duration::from_millis(80));
        }

        let log = child.stderr.take().expect("piped encoder stderr");
        thread::spawn(move || {
            let mut reader = BufReader::new(log);
            let mut line = Vec::new();
            loop {
                line.clear();
                match (&mut reader).take(16 * 1024).read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if let Ok(text) = std::str::from_utf8(&line) {
                            meter.server_log(text);
                        }
                    }
                }
            }
        });
        Ok(Self {
            address: local,
            child,
            governor,
        })
    }
    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}
impl Drop for Backend {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Gate {
    max_jobs: usize,
    idle_seconds: u32,
    stopped: bool,
    local_drain: bool,
    remote_drain: bool,
    backend: Option<SocketAddr>,
    streams: HashMap<u16, (TcpStream, TcpStream)>,
}
impl Gate {
    fn accepts_job(&self) -> bool {
        !self.stopped
            && !self.local_drain
            && !self.remote_drain
            && self.backend.is_some()
            && self.streams.len() < self.max_jobs
            && (self.idle_seconds == 0 || crate::governor::idle_seconds() >= self.idle_seconds)
    }
}
pub struct Endpoint {
    pub route: Route,
    pub meter: Arc<Meter>,
    gate: Arc<Mutex<Gate>>,
    listener: Option<thread::JoinHandle<()>>,
}
impl Endpoint {
    pub fn start(route: Route, key: &str, ai: Arc<crate::ai::Service>) -> io::Result<Self> {
        let public = TcpListener::bind((route.address, route.port))?;
        public.set_nonblocking(true)?;
        let gate = Arc::new(Mutex::new(Gate {
            max_jobs: 1,
            idle_seconds: 0,
            stopped: false,
            local_drain: false,
            remote_drain: false,
            backend: None,
            streams: HashMap::new(),
        }));
        let meter = Arc::new(Meter::default());
        let access = gate.clone();
        let stats = meter.clone();
        let key: Arc<str> = key.into();
        let listener = thread::spawn(move || {
            let in_use = Arc::new(AtomicUsize::new(0));
            while !access.lock().unwrap().stopped {
                let (client, addr) = match public.accept() {
                    Ok(pair) => pair,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(50));
                        continue;
                    }
                    Err(_) => break,
                };
                let SocketAddr::V4(v4) = addr else { continue };
                if !route.accepts(*v4.ip()) || in_use.load(Ordering::Relaxed) >= 24 {
                    continue;
                }
                let (slots, gate, meter, key) =
                    (in_use.clone(), access.clone(), stats.clone(), key.clone());
                slots.fetch_add(1, Ordering::Relaxed);
                let ai = ai.clone();
                thread::spawn(move || {
                    let _ = serve(client, &gate, &meter, &key, &ai);
                    slots.fetch_sub(1, Ordering::Relaxed);
                });
            }
        });
        Ok(Self {
            route,
            meter,
            gate,
            listener: Some(listener),
        })
    }
    pub fn alive(&self) -> bool {
        self.listener.as_ref().is_some_and(|t| !t.is_finished())
    }
    pub fn accepts_job(&self) -> bool {
        self.gate.lock().unwrap().accepts_job()
    }
    pub fn local_policy(
        &self,
        value: bool,
        max_jobs: usize,
        idle_seconds: u32,
    ) -> (bool, bool, usize) {
        let mut g = self.gate.lock().unwrap();
        g.max_jobs = max_jobs;
        g.idle_seconds = idle_seconds;
        g.local_drain = value;
        (g.local_drain, g.remote_drain, g.streams.len())
    }
    pub fn set_backend(&mut self, address: Option<SocketAddr>) {
        let mut g = self.gate.lock().unwrap();
        if g.backend != address {
            g.backend = address;
            for (a, b) in g.streams.values() {
                let _ = a.shutdown(Shutdown::Both);
                let _ = b.shutdown(Shutdown::Both);
            }
        }
    }
}
fn serve(
    client: TcpStream,
    gate: &Mutex<Gate>,
    meter: &Meter,
    key: &str,
    ai: &crate::ai::Service,
) -> io::Result<()> {
    client.set_nonblocking(false)?;
    client.set_nodelay(true)?;
    // Keep silent sockets bounded. The listener also caps the number of handshakes.
    client.set_read_timeout(Some(Duration::from_secs(3)))?;
    // Only the two companion protocols consume their preamble here. FFmpeg keeps its Hello.
    let mut prefix = [0; 1];
    match client.peek(&mut prefix) {
        Ok(0) => return Ok(()),
        Ok(_) if prefix[0] == MAGIC[0] => {
            let mut magic = [0; 4];
            crate::telemetry::read_by(
                &client,
                &mut magic,
                Instant::now() + Duration::from_secs(3),
            )?;
            if &magic == crate::ai::MAGIC {
                return ai.serve(&client, key.as_bytes(), || !gate.lock().unwrap().stopped);
            }
            if &magic != MAGIC {
                return Err(io::Error::other("Unknown companion request"));
            }
            let ready = gate.lock().unwrap().accepts_job();
            return meter.respond(&client, key.as_bytes(), ready, |drain| {
                let mut g = gate.lock().unwrap();
                g.remote_drain = drain;
                [
                    u8::from(g.local_drain) | (u8::from(g.remote_drain) << 1),
                    g.streams.len() as u8,
                ]
            });
        }
        Ok(_) => (),
        Err(e) => return Err(e),
    }
    client.set_read_timeout(None)?;
    let address = gate.lock().unwrap().backend;
    let Some(address) = address else {
        return Ok(());
    };
    let backend = TcpStream::connect_timeout(&address, Duration::from_secs(1))?;
    backend.set_nodelay(true)?;
    let port = backend.local_addr()?.port();
    {
        let mut g = gate.lock().unwrap();
        if !g.accepts_job() || g.backend != Some(address) {
            return Ok(());
        }
        g.streams
            .insert(port, (client.try_clone()?, backend.try_clone()?));
        meter.register(port);
    }
    thread::scope(|scope| {
        scope.spawn(|| copy_half(&client, &backend, &meter.rx));
        copy_half(&backend, &client, &meter.tx);
    });
    gate.lock().unwrap().streams.remove(&port);
    meter.finish(port);
    Ok(())
}
fn copy_half(mut src: &TcpStream, dest: &TcpStream, count: &AtomicU64) {
    if io::copy(
        &mut src,
        &mut Counted {
            socket: dest,
            bytes: count,
        },
    )
    .is_ok()
    {
        let _ = dest.shutdown(Shutdown::Write);
    } else {
        let _ = src.shutdown(Shutdown::Both);
        let _ = dest.shutdown(Shutdown::Both);
    }
}
impl Drop for Endpoint {
    fn drop(&mut self) {
        self.gate.lock().unwrap().stopped = true;
        self.set_backend(None);
        if let Some(t) = self.listener.take() {
            let _ = t.join();
        }
    }
}
fn owns_port(port: u16, pid: u32) -> io::Result<bool> {
    use windows_sys::Win32::{
        Foundation::ERROR_INSUFFICIENT_BUFFER, NetworkManagement::IpHelper::*,
        Networking::WinSock::AF_INET,
    };
    let mut size = 0;
    let mut buffer = Vec::<u32>::new();
    loop {
        let p = if buffer.is_empty() {
            std::ptr::null_mut()
        } else {
            buffer.as_mut_ptr().cast()
        };
        let rc = unsafe {
            GetExtendedTcpTable(
                p,
                &mut size,
                0,
                u32::from(AF_INET),
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if rc == ERROR_INSUFFICIENT_BUFFER {
            buffer.resize((size as usize).div_ceil(4), 0);
            continue;
        }
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(rc as i32));
        }
        if buffer.is_empty() {
            return Ok(false);
        }
        let count = buffer[0] as usize;
        let rows = unsafe {
            std::slice::from_raw_parts(buffer.as_ptr().add(1).cast::<MIB_TCPROW_OWNER_PID>(), count)
        };
        return Ok(rows.iter().any(|r| {
            r.dwOwningPid == pid
                && u16::from_be(r.dwLocalPort as u16) == port
                && Ipv4Addr::from(r.dwLocalAddr.to_ne_bytes()) == Ipv4Addr::LOCALHOST
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine};
    use windows_sys::Win32::Security::Cryptography::{
        BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
    };

    #[test]
    #[ignore = "requires an installed client, detected devices and the ffmpeg-over-ip 7.0.0 binaries"]
    fn encode_over_loopback() {
        let dir = std::env::var_os("EXPANDER_ENCODER_DIR").expect("EXPANDER_ENCODER_DIR");
        let probe = std::env::var_os("EXPANDER_CLIENT_EXE").expect("EXPANDER_CLIENT_EXE");
        let local = Ipv4Addr::LOCALHOST;
        let port = TcpListener::bind((local, 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let route = Route {
            address: local,
            port,
            peer: Some(local),
            prefix: 32,
        };
        let mut bytes = [0u8; 32];
        assert_eq!(
            unsafe {
                BCryptGenRandom(
                    std::ptr::null_mut(),
                    bytes.as_mut_ptr(),
                    32,
                    BCRYPT_USE_SYSTEM_PREFERRED_RNG,
                )
            },
            0
        );
        let key = STANDARD.encode(bytes);
        let mut endpoint = Endpoint::start(route, &key, Arc::default()).unwrap();
        let mut server = Backend::start(Path::new(&dir), &key, endpoint.meter.clone()).unwrap();
        let hold_seconds = std::env::var("EXPANDER_PAUSE_TEST_SECONDS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        endpoint.local_policy(false, 1, u32::MAX);
        endpoint.set_backend(Some(server.address));
        assert!(!endpoint.accepts_job());
        endpoint.local_policy(false, 1, 0);
        assert!(endpoint.accepts_job());
        assert!(server.alive());
        let mut client = Command::new(probe)
            .env("FFMPEG_OVER_IP_CLIENT_ADDRESS", format!("{local}:{port}"))
            .env("FFMPEG_OVER_IP_CLIENT_AUTH_SECRET", key)
            .env_remove("FFMPEG_OVER_IP_CLIENT_CONFIG")
            .args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-progress",
                "pipe:1",
                "-re",
                "-i",
                "color=size=320x180:rate=5",
                "-frames:v",
                if hold_seconds > 0 { "40" } else { "16" },
                "-c:v",
                "h264_nvenc",
                "-f",
                "null",
                "-",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(30 + hold_seconds);
        let mut observed_job = false;
        let mut observed_rx = false;
        let mut observed_tx = false;
        loop {
            let sample = endpoint.meter.sample();
            if !observed_job && sample.jobs == 1 {
                let (_, _, streams) = endpoint.local_policy(true, 1, 0);
                assert!(streams > 0);
                assert!(!endpoint.accepts_job());
                let mut refused = TcpStream::connect((local, port)).unwrap();
                use std::io::Write;
                refused.write_all(b"test").unwrap();
                refused
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut b = [0; 1];
                assert!(!matches!(refused.read(&mut b), Ok(1)));
                if hold_seconds > 0 {
                    use crate::governor::Limits;
                    server
                        .governor
                        .configure(Limits {
                            idle_seconds: u32::MAX,
                            ..Limits::default()
                        })
                        .unwrap();
                    thread::sleep(Duration::from_secs(6));
                    assert!(server.governor.status().paused);
                    thread::sleep(Duration::from_secs(hold_seconds));
                    assert!(
                        client.try_wait().unwrap().is_none(),
                        "Remote session ended during idle pause"
                    );
                    assert!(server.governor.status().error.is_none());
                    server.governor.configure(Limits::default()).unwrap();
                    assert!(!server.governor.status().paused);
                }
                observed_job = true;
            }
            observed_rx |= sample.rx > 0;
            observed_tx |= sample.tx > 0;
            if let Some(result) = client.try_wait().unwrap() {
                assert!(result.success(), "{result}");
                break;
            }
            if Instant::now() >= deadline {
                let _ = client.kill();
                let _ = client.wait();
                panic!("Encoder timed out");
            }
            thread::sleep(Duration::from_millis(100));
        }
        let mut output = String::new();
        client
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut output)
            .unwrap();
        assert!(
            output
                .lines()
                .filter_map(|line| line.strip_prefix("out_time_us="))
                .filter_map(|val| val.parse::<i64>().ok())
                .any(|us| us > 0),
            "No encoded timestamp came back through the tunnel: {output}"
        );
        assert!(output.contains("progress=end"));
        assert!(observed_job, "No active conversion was reported");
        assert!(observed_rx && observed_tx, "Missing traffic measurements");
        drop(server);
        drop(endpoint);
        assert!(TcpListener::bind((local, port)).is_ok());
    }
}
