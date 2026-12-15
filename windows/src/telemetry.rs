use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::{
    collections::HashMap,
    io::{self, Read, Write},
    net::TcpStream,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::Security::Cryptography::{
    BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
};

pub const MAGIC: &[u8; 4] = b"IXS1";
const REQUEST: &[u8] = b"expander/monitor/request/v1";
const RESPONSE: &[u8] = b"expander/monitor/response/v1";

#[derive(Debug, Default, Clone, Copy)]
pub struct Sample {
    pub connected: bool,
    pub jobs: usize,
    pub rx: u64,
    pub tx: u64,
}
struct State {
    sessions: HashMap<u16, bool>,
    last_contact: Option<Instant>,
    at: Instant,
    previous: [u64; 2],
    rates: [u64; 2],
}
pub struct Meter {
    state: Mutex<State>,
    pub rx: AtomicU64,
    pub tx: AtomicU64,
}
impl Default for Meter {
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                sessions: HashMap::new(),
                last_contact: None,
                at: Instant::now(),
                previous: [0; 2],
                rates: [0; 2],
            }),
            rx: AtomicU64::new(0),
            tx: AtomicU64::new(0),
        }
    }
}
impl Meter {
    pub fn register(&self, port: u16) {
        self.state.lock().unwrap().sessions.insert(port, false);
    }
    pub fn finish(&self, port: u16) {
        self.state.lock().unwrap().sessions.remove(&port);
    }
    pub fn server_log(&self, line: &str) {
        // Pinned ffmpeg-over-ip 7 logs the assigned local socket on both lifecycle events.
        let Some((event, addr)) = line.trim_end().rsplit_once(" (from 127.0.0.1:") else {
            return;
        };
        let Some(port) = addr.strip_suffix(')').and_then(|v| v.parse::<u16>().ok()) else {
            return;
        };
        let running = if (event.contains("running ffmpeg [")
            || event.contains("running ffmpeg.exe ["))
            && event
                .split_ascii_whitespace()
                .any(|v| v == "h264_nvenc" || v == "h264_nvenc]")
        {
            true
        } else if event.contains("process exited with code ") {
            false
        } else {
            return;
        };
        if let Some(job) = self.state.lock().unwrap().sessions.get_mut(&port) {
            *job = running;
        }
    }
    pub fn sample(&self) -> Sample {
        let mut s = self.state.lock().unwrap();
        let now = Instant::now();
        let elapsed = now.duration_since(s.at);
        if elapsed >= Duration::from_secs(1) {
            let totals = [
                self.rx.load(Ordering::Relaxed),
                self.tx.load(Ordering::Relaxed),
            ];
            for (i, total) in totals.iter().enumerate() {
                s.rates[i] = ((total.saturating_sub(s.previous[i])) as f64 / elapsed.as_secs_f64())
                    .round() as u64;
            }
            s.previous = totals;
            s.at = now;
        }
        Sample {
            connected: s
                .last_contact
                .is_some_and(|t| now.duration_since(t) < Duration::from_secs(18)),
            jobs: s.sessions.values().filter(|v| **v).count(),
            rx: s.rates[0],
            tx: s.rates[1],
        }
    }
    pub fn respond(&self, mut socket: &TcpStream, key: &[u8], ready: bool) -> io::Result<()> {
        socket.set_read_timeout(Some(Duration::from_secs(2)))?;
        socket.set_write_timeout(Some(Duration::from_secs(2)))?;
        let mut magic = [0; 4];
        socket.read_exact(&mut magic)?;
        if &magic != MAGIC {
            return Err(io::Error::other("Unknown status request"));
        }
        let mut nonce = [0u8; 32];
        if unsafe {
            BCryptGenRandom(
                std::ptr::null_mut(),
                nonce.as_mut_ptr(),
                32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        } != 0
        {
            return Err(io::Error::other("Status nonce failed"));
        }
        let mut hello = [0; 36];
        hello[..4].copy_from_slice(MAGIC);
        hello[4..].copy_from_slice(&nonce);
        socket.write_all(&hello)?;
        let mut proof = [0; 32];
        socket.read_exact(&mut proof)?;
        let mut auth = Hmac::<Sha256>::new_from_slice(key).expect("HMAC key");
        auth.update(REQUEST);
        auth.update(&nonce);
        auth.verify_slice(&proof)
            .map_err(|_| io::Error::other("Status authentication failed"))?;
        self.state.lock().unwrap().last_contact = Some(Instant::now());
        let sample = self.sample();
        let mut payload = Vec::with_capacity(53);
        payload.push(u8::from(ready));
        payload.extend((sample.jobs as u32).to_be_bytes());
        payload.extend(sample.rx.to_be_bytes());
        payload.extend(sample.tx.to_be_bytes());
        let mut auth = Hmac::<Sha256>::new_from_slice(key).expect("HMAC key");
        auth.update(RESPONSE);
        auth.update(&nonce);
        auth.update(&payload);
        payload.extend(auth.finalize().into_bytes());
        socket.write_all(&payload)
    }
}
pub struct Counted<'a> {
    pub socket: &'a TcpStream,
    pub bytes: &'a AtomicU64,
}
impl Write for Counted<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.socket.write(buf)?;
        self.bytes.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn count_only_conversions_from_live_streams() {
        let m = Meter::default();
        m.register(5182);
        m.server_log("running ffmpeg.exe [-version] (from 127.0.0.1:5182)");
        assert_eq!(m.sample().jobs, 0);
        m.server_log("running ffmpeg.exe [-c:v h264_nvenc out.mp4] (from 127.0.0.1:5182)");
        assert_eq!(m.sample().jobs, 1);
        m.finish(5182);
        m.server_log("running ffmpeg.exe [-c:v h264_nvenc out.mp4] (from 127.0.0.1:5182)");
        assert_eq!(m.sample().jobs, 0);
    }
}
