use crate::network::Route;
use std::{
    collections::HashMap,
    io,
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::Path,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::{JobObjects::*, Threading::CREATE_NO_WINDOW},
};

struct Job(HANDLE);
impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
impl Job {
    fn attach(child: &Child) -> io::Result<Self> {
        unsafe {
            let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if h.is_null() {
                return Err(io::Error::last_os_error());
            }
            let job = Self(h);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                h,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of_val(&limits) as u32,
            ) == 0
                || AssignProcessToJobObject(h, child.as_raw_handle()) == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(job)
        }
    }
}
// The public listener belongs to the controller. Only the authenticated FFmpeg server is reachable behind it.
struct Connections {
    stopped: bool,
    clients: HashMap<u64, (TcpStream, TcpStream)>,
}
pub struct Encoder {
    pub route: Route,
    child: Child,
    _job: Job,
    connections: Arc<Mutex<Connections>>,
    listener: Option<thread::JoinHandle<()>>,
}
impl Encoder {
    pub fn start(dir: &Path, route: Route, key: &str) -> io::Result<Self> {
        let public = TcpListener::bind((route.address, route.port))?;
        public.set_nonblocking(true)?;
        for name in ["ffmpeg.exe", "ffprobe.exe", "ffmpeg-over-ip-server.exe"] {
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
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let job = match Job::attach(&child) {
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
        let connections = Arc::new(Mutex::new(Connections {
            stopped: false,
            clients: HashMap::new(),
        }));
        let state = connections.clone();
        let listener = thread::spawn(move || {
            let mut id = 0;
            while !state.lock().unwrap().stopped {
                let (client, addr) = match public.accept() {
                    Ok(pair) => pair,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(80));
                        continue;
                    }
                    Err(_) => break,
                };
                let SocketAddr::V4(v4) = addr else { continue };
                if !route.accepts(*v4.ip()) || state.lock().unwrap().clients.len() >= 8 {
                    continue;
                }
                let Ok(backend) = TcpStream::connect_timeout(&local, Duration::from_secs(1)) else {
                    continue;
                };
                // Winsock inherits nonblocking mode from the listening socket.
                if client.set_nonblocking(false).is_err() {
                    continue;
                }
                let (Ok(c), Ok(b)) = (client.try_clone(), backend.try_clone()) else {
                    continue;
                };
                let _ = client.set_nodelay(true);
                let _ = backend.set_nodelay(true);
                id += 1;
                let key = id;
                let state = state.clone();
                {
                    let mut s = state.lock().unwrap();
                    if s.stopped {
                        break;
                    }
                    s.clients.insert(key, (c, b));
                }
                thread::spawn(move || {
                    thread::scope(|scope| {
                        scope.spawn(|| copy_half(&client, &backend));
                        copy_half(&backend, &client);
                    });
                    state.lock().unwrap().clients.remove(&key);
                });
            }
        });
        Ok(Self {
            route,
            child,
            _job: job,
            connections,
            listener: Some(listener),
        })
    }
    pub fn clients(&self) -> usize {
        self.connections.lock().unwrap().clients.len()
    }
    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
            && self.listener.as_ref().is_some_and(|t| !t.is_finished())
    }
}
fn copy_half(mut src: &TcpStream, mut dest: &TcpStream) {
    if io::copy(&mut src, &mut dest).is_ok() {
        let _ = dest.shutdown(Shutdown::Write);
    } else {
        let _ = src.shutdown(Shutdown::Both);
        let _ = dest.shutdown(Shutdown::Both);
    }
}
impl Drop for Encoder {
    fn drop(&mut self) {
        {
            let mut state = self.connections.lock().unwrap();
            state.stopped = true;
            for (a, b) in state.clients.values() {
                let _ = a.shutdown(Shutdown::Both);
                let _ = b.shutdown(Shutdown::Both);
            }
        }
        if let Some(t) = self.listener.take() {
            let _ = t.join();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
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
pub fn test_gpu(dir: &Path) -> io::Result<bool> {
    let mut child = Command::new(dir.join("ffmpeg.exe"))
        .creation_flags(CREATE_NO_WINDOW)
        .current_dir(dir)
        .args([
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=size=320x180:rate=5",
            "-frames:v",
            "5",
            "-c:v",
            "h264_nvenc",
            "-f",
            "null",
            "-",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let until = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(s) = child.try_wait()? {
            return Ok(s.success());
        }
        if Instant::now() >= until {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(false);
        }
        thread::sleep(Duration::from_millis(125));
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
    #[ignore = "requires the ffmpeg-over-ip 7.0.0 Windows binaries and an NVIDIA GPU"]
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
        let mut server = Encoder::start(Path::new(&dir), route, &key).unwrap();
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
                "-i",
                "color=size=320x180:rate=5",
                "-frames:v",
                "5",
                "-c:v",
                "h264_nvenc",
                "-f",
                "null",
                "-",
            ])
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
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
        drop(server);
        assert!(TcpListener::bind((local, port)).is_ok());
    }
}
