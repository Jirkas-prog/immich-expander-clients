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

#[derive(Debug, Clone, serde::Deserialize)]
pub struct Video {
    #[serde(flatten)]
    pub original: OriginalPath,
    #[serde(default)]
    pub id: String,
    #[serde(default, rename = "canSkip")]
    pub can_skip: bool,
    #[serde(default)]
    pub skipping: bool,
    pub name: String,
    pub duration: Option<f64>,
    pub position: f64,
    pub elapsed: Option<f64>,
    pub eta: Option<f64>,
}
#[derive(Debug, Clone, serde::Deserialize)]
pub struct Attempt {
    pub name: String,
    pub reason: String,
}
#[derive(Debug, Clone, serde::Deserialize)]
pub struct Conversion {
    #[serde(flatten)]
    pub original: OriginalPath,
    pub name: String,
    pub engine: String,
    pub ended: f64,
    pub elapsed: f64,
    pub input_bytes: Option<u64>,
    pub output_bytes: Option<u64>,
    pub result: String,
    pub attempts: Vec<Attempt>,
}
#[derive(Debug, Clone, serde::Deserialize)]
pub struct OriginalPath {
    pub source_path: Option<String>,
    pub windows_path: Option<String>,
}
#[derive(Debug, Clone, serde::Deserialize)]
pub struct Average {
    pub minutes: u32,
    pub per_min: f64,
    pub realtime: f64,
}
#[derive(Debug, Clone, serde::Deserialize)]
pub struct Activity {
    #[serde(default, rename = "skipProtocol")]
    pub skip_protocol: u8,
    pub videos: Vec<Video>,
    pub averages: Vec<Average>,
    pub coverage: u64,
    #[serde(default)]
    pub history: Vec<Conversion>,
    #[serde(default)]
    pub protocol: u8,
    #[serde(default)]
    pub drain: bool,
}

#[derive(Debug, Default, Clone)]
pub struct Sample {
    pub connected: bool,
    pub jobs: usize,
    pub activity: Option<Activity>,
    pub rx: u64,
    pub tx: u64,
}
struct State {
    skip: Option<String>,
    sessions: HashMap<u16, bool>,
    last_contact: Option<Instant>,
    activity: Option<(Instant, Activity)>,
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
                skip: None,
                sessions: HashMap::new(),
                last_contact: None,
                activity: None,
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
    pub fn request_skip(&self, id: String) {
        let mut state = self.state.lock().unwrap();
        if state.activity.as_ref().is_some_and(|(at, a)| {
            at.elapsed() < Duration::from_secs(18)
                && a.skip_protocol == 1
                && a.videos.iter().any(|v| v.can_skip && v.id == id)
        }) {
            state.skip = Some(id);
        }
    }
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
            && event.split_ascii_whitespace().any(|v| {
                matches!(
                    v.trim_end_matches(']'),
                    "h264_nvenc" | "hevc_nvenc" | "av1_nvenc" | "libx264" | "libx265" | "libsvtav1"
                )
            }) {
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
            activity: s
                .activity
                .as_ref()
                .filter(|(at, _)| now.duration_since(*at) < Duration::from_secs(18))
                .map(|(_, data)| data.clone()),
            jobs: s.sessions.values().filter(|v| **v).count(),
            rx: s.rates[0],
            tx: s.rates[1],
        }
    }
    pub fn respond(
        &self,
        mut socket: &TcpStream,
        key: &[u8],
        ready: bool,
        admission: impl FnOnce(bool) -> [u8; 2],
    ) -> io::Result<()> {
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
        socket.write_all(&payload)?;
        // Older add-ons close the socket immediately after the authenticated reading.
        let mut verifier = [0; 32];
        if socket.read_exact(&mut verifier).is_err() {
            return Ok(());
        }
        let mut confirmation = Hmac::<Sha256>::new_from_slice(key).expect("HMAC key");
        confirmation.update(b"expander/activity/accept");
        confirmation.update(&nonce);
        confirmation.update(&verifier);
        socket.write_all(&confirmation.finalize().into_bytes())?;
        let mut length = [0; 4];
        socket.read_exact(&mut length)?;
        let count = u32::from_be_bytes(length) as usize;
        if count > 32768 {
            return Err(io::Error::other("Activity update too large"));
        }
        let mut body = vec![0; count];
        socket.read_exact(&mut body)?;
        let mut signature = [0; 32];
        socket.read_exact(&mut signature)?;
        let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC key");
        mac.update(b"expander/activity/v1");
        mac.update(&nonce);
        mac.update(&verifier);
        mac.update(&body);
        mac.verify_slice(&signature)
            .map_err(|_| io::Error::other("Invalid activity signature"))?;
        let activity: Activity = serde_json::from_slice(&body)?;
        if activity.protocol == 2 {
            let mut state = admission(activity.drain);
            let mut reading = self.state.lock().unwrap();
            let skip = reading
                .skip
                .as_ref()
                .filter(|id| {
                    activity.skip_protocol == 1
                        && activity
                            .videos
                            .iter()
                            .any(|v| v.can_skip && !v.skipping && &v.id == *id)
                })
                .and_then(|id| decode_job(id));
            if skip.is_some() {
                state[0] |= 4;
            } else {
                reading.skip = None;
            }
            drop(reading);
            let mut auth = Hmac::<Sha256>::new_from_slice(key).expect("HMAC key");
            auth.update(b"expander/admission/v1");
            auth.update(&nonce);
            auth.update(&verifier);
            auth.update(&state);
            socket.write_all(&state)?;
            socket.write_all(&auth.finalize().into_bytes())?;
            if let Some(job) = skip {
                let mut auth = Hmac::<Sha256>::new_from_slice(key).expect("HMAC key");
                auth.update(b"expander/skip/v1");
                auth.update(&nonce);
                auth.update(&verifier);
                auth.update(&job);
                socket.write_all(&job)?;
                socket.write_all(&auth.finalize().into_bytes())?;
            }
        }
        self.state.lock().unwrap().activity = Some((Instant::now(), activity));
        Ok(())
    }
}
fn decode_job(id: &str) -> Option<[u8; 16]> {
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = [0; 16];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = u8::from_str_radix(&id[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(bytes)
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
    #[ignore = "requires Python and the companion add-on sources"]
    fn receive_activity_from_paired_addon() {
        use std::{net::TcpListener, process::Command, thread};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let meter = Meter::default();
        let addr = listener.local_addr().unwrap().to_string();
        thread::scope(|scope| {
            let handler = scope.spawn(|| {
                for round in 0..2 {
                    let (s, _) = listener.accept().unwrap();
                    meter
                        .respond(&s, b"ephemeral-test", true, |drain| {
                            [if drain { 2 } else { 0 }, 1]
                        })
                        .unwrap();
                    if round == 0 {
                        meter.request_skip("1234567890abcdef1234567890abcdef".to_owned());
                    }
                }
            });
            let code = r#"import sys, monitor
summary={"protocol":2,"skipProtocol":1,"drain":True,"videos":[{"id":"1234567890abcdef1234567890abcdef","canSkip":True,"name":"video-test.mp4","position":24,"duration":60}],"coverage":60,"averages":[{"minutes":1,"per_min":2,"realtime":1.5}]}
summary["videos"][0].update(source_path="/media/sample/clip.mp4",windows_path=r"M:\sample\clip.mp4")
r=monitor.poll({"address":sys.argv[1],"secret":"ephemeral-test"},summary)
assert r["remoteDrain"] and r["streams"]==1
r=monitor.poll({"address":sys.argv[1],"secret":"ephemeral-test"},summary)
assert r["skipJob"] == summary["videos"][0]["id"]
"#;
            let status = Command::new("python")
                .args(["-c", code, &addr])
                .current_dir(
                    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../video_tunnel"),
                )
                .status()
                .unwrap();
            assert!(status.success());
            handler.join().unwrap();
        });
        let reading = meter.sample().activity.unwrap();
        assert_eq!(reading.videos[0].position, 24.);
        assert_eq!(reading.videos[0].duration, Some(60.));
        assert_eq!(
            reading.videos[0].original.windows_path.as_deref(),
            Some(r"M:\sample\clip.mp4")
        );
        assert_eq!(reading.averages[0].realtime, 1.5);
    }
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
