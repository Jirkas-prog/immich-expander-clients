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
const FRESH: Duration = Duration::from_secs(18);
const CONTACT_LIMIT: Duration = Duration::from_secs(10 * 60);
const SNAPSHOT_LIMIT: Duration = Duration::from_secs(30 * 60);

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
    pub contact_age_secs: Option<u64>,
    pub activity_age_secs: Option<u64>,
    pub activity_stale: bool,
    pub jobs: usize,
    pub activity: Option<Activity>,
    pub rx: u64,
    pub tx: u64,
}
struct State {
    skip: Option<String>,
    sessions: HashMap<u16, bool>,
    // Ports still active from the last signed batch. A reused port must not
    // inherit an older batch, even when the number of transfers stays equal.
    reported_ports: Vec<u16>,
    batch_changed: bool,
    generation: u64,
    last_poll: Option<Instant>,
    last_contact: Option<Instant>,
    activity: Option<(Instant, Activity)>,
    at: Instant,
    previous: [u64; 2],
    rates: [u64; 2],
}
impl State {
    // The protocol doesn't associate job IDs with local ports. Keep the last
    // confirmed batch read-only during a partial turnover, never guess which
    // individual filename corresponds to the newly opened or closed stream.
    fn changed(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.skip = None;
        self.reported_ports
            .retain(|p| self.sessions.get(p) == Some(&true));
        self.batch_changed = !self.reported_ports.is_empty();
        if !self.batch_changed {
            if let Some((_, activity)) = &mut self.activity {
                activity.videos.clear();
            }
        }
    }

    fn accept(
        &mut self,
        started: Instant,
        generation: u64,
        now: Instant,
        mut data: Activity,
    ) -> bool {
        if generation != self.generation || self.last_poll.is_some_and(|last| started <= last) {
            return false;
        }
        self.last_poll = Some(started);
        let previous = self
            .activity
            .as_ref()
            .filter(|(at, _)| now.duration_since(*at) < FRESH);
        if previous.is_none() {
            self.skip = None;
        }
        for video in &mut data.videos {
            // Avoid extrapolating from startup latency or a single burst of frames.
            let advanced = previous.is_some_and(|(_, prev)| {
                prev.videos.iter().any(|old| {
                    !video.id.is_empty() && old.id == video.id && video.position > old.position
                })
            });
            if !advanced || video.elapsed.unwrap_or_default() < 8.0 || video.position < 1.0 {
                video.eta = None;
            }
        }
        self.last_contact = Some(now);
        self.batch_changed = false;
        self.reported_ports = self
            .sessions
            .iter()
            .filter_map(|(&port, &active)| active.then_some(port))
            .collect();
        self.activity = Some((now, data));
        true
    }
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
                reported_ports: Vec::new(),
                batch_changed: false,
                generation: 0,
                last_poll: None,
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
        if !state.batch_changed
            && state.activity.as_ref().is_some_and(|(at, a)| {
                at.elapsed() < FRESH
                    && a.skip_protocol == 1
                    && a.videos
                        .iter()
                        .any(|v| v.can_skip && !v.skipping && v.id == id)
            })
        {
            state.skip = Some(id);
        }
    }
    pub fn register(&self, port: u16) {
        let mut state = self.state.lock().unwrap();
        if state.sessions.insert(port, false) == Some(true) {
            state.changed();
        }
    }
    pub fn finish(&self, port: u16) {
        let mut state = self.state.lock().unwrap();
        if state.sessions.remove(&port) == Some(true) {
            state.changed();
        }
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
        let mut state = self.state.lock().unwrap();
        if let Some(job) = state.sessions.get_mut(&port) {
            if *job != running {
                *job = running;
                state.changed();
            }
        }
    }
    pub fn sample(&self) -> Sample {
        self.sample_at(Instant::now())
    }
    fn sample_at(&self, now: Instant) -> Sample {
        let mut s = self.state.lock().unwrap();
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
        let jobs = s.sessions.values().filter(|v| **v).count();
        let contact = s.last_contact.map(|t| now.duration_since(t));
        let age = s.activity.as_ref().map(|(at, _)| now.duration_since(*at));
        let stale = s.batch_changed || age.is_some_and(|d| d >= FRESH);
        if stale {
            s.skip = None;
            if jobs == 0
                || (s.batch_changed && age.is_some_and(|d| d >= Duration::from_secs(45)))
                || !contact.is_some_and(|d| d < CONTACT_LIMIT)
                || age.is_some_and(|d| d >= SNAPSHOT_LIMIT)
                || s.activity
                    .as_ref()
                    .is_some_and(|(_, a)| a.videos.is_empty())
            {
                s.activity = None;
            }
        }
        let mut activity = s.activity.as_ref().map(|(_, data)| data.clone());
        if let Some(data) = &mut activity {
            for video in &mut data.videos {
                if stale {
                    video.can_skip = false;
                }
                if stale || age.is_some_and(|d| d >= Duration::from_secs(10)) {
                    video.eta = None;
                }
            }
        }
        Sample {
            connected: contact.is_some_and(|d| d < FRESH),
            contact_age_secs: contact.map(|d| d.as_secs()),
            activity_age_secs: age.filter(|_| activity.is_some()).map(|d| d.as_secs()),
            activity_stale: stale && activity.is_some(),
            activity,
            jobs,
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
        let started = Instant::now();
        let generation = self.state.lock().unwrap().generation;
        // One deadline for the entire challenge, even for a client sending one byte at a time.
        let deadline = started + Duration::from_secs(6);
        socket.set_write_timeout(Some(Duration::from_secs(2)))?;
        let mut magic = [0; 4];
        read_by(socket, &mut magic, deadline)?;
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
        read_by(socket, &mut proof, deadline)?;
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
        let deadline = Instant::now() + Duration::from_secs(8);
        socket.set_write_timeout(Some(Duration::from_secs(6)))?;
        let mut verifier = [0; 32];
        if read_by(socket, &mut verifier, deadline).is_err() {
            return Ok(());
        }
        let mut confirmation = Hmac::<Sha256>::new_from_slice(key).expect("HMAC key");
        confirmation.update(b"expander/activity/accept");
        confirmation.update(&nonce);
        confirmation.update(&verifier);
        socket.write_all(&confirmation.finalize().into_bytes())?;
        let mut length = [0; 4];
        read_by(socket, &mut length, deadline)?;
        let count = u32::from_be_bytes(length) as usize;
        if count > 32768 {
            return Err(io::Error::other("Activity update too large"));
        }
        let mut body = vec![0; count];
        read_by(socket, &mut body, deadline)?;
        let mut signature = [0; 32];
        read_by(socket, &mut signature, deadline)?;
        let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC key");
        mac.update(b"expander/activity/v1");
        mac.update(&nonce);
        mac.update(&verifier);
        mac.update(&body);
        mac.verify_slice(&signature)
            .map_err(|_| io::Error::other("Invalid activity signature"))?;
        let activity: Activity = serde_json::from_slice(&body)?;
        let (protocol, drain) = (activity.protocol, activity.drain);
        // A verified update is authoritative even if the return leg drops before the ACK.
        let skip = {
            let mut reading = self.state.lock().unwrap();
            if !reading.accept(started, generation, Instant::now(), activity) {
                return Ok(());
            }
            let activity = &reading.activity.as_ref().unwrap().1;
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
            if skip.is_none() {
                reading.skip = None;
            }
            skip
        };
        if protocol == 2 {
            let mut state = admission(drain);
            if skip.is_some() {
                state[0] |= 4;
            }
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
        Ok(())
    }
}
fn read_by(mut socket: &TcpStream, mut buf: &mut [u8], deadline: Instant) -> io::Result<()> {
    while !buf.is_empty() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        socket.set_read_timeout(Some(remaining))?;
        let n = socket.read(buf)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        buf = &mut buf[n..];
    }
    Ok(())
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
    fn snapshot(position: f64) -> Activity {
        serde_json::from_value(serde_json::json!({
            "protocol":2,"skipProtocol":1,"averages":[],"coverage":22,
            "videos":[{"id":"1234567890abcdef1234567890abcdef","canSkip":true,
                "name":"one.mp4","position":position,"duration":600,"elapsed":20,"eta":80}]
        }))
        .unwrap()
    }

    fn running() -> (Meter, Instant) {
        let m = Meter::default();
        m.register(83);
        m.server_log("running ffmpeg.exe [-c:v h264_nvenc out.mp4] (from 127.0.0.1:83)");
        let t = Instant::now();
        assert!(m.state.lock().unwrap().accept(t, 1, t, snapshot(10.)));
        assert_eq!(m.sample_at(t).activity.unwrap().videos[0].eta, None);
        let now = t + Duration::from_secs(3);
        assert!(m.state.lock().unwrap().accept(now, 1, now, snapshot(30.)));
        assert_eq!(m.sample_at(now).activity.unwrap().videos[0].eta, Some(80.));
        (m, now)
    }

    #[test]
    fn overlapping_encodes_do_not_blank_the_last_verified_batch() {
        let (m, now) = running();
        m.register(84);
        m.server_log("running ffmpeg.exe [-c:v h264_nvenc next.mp4] (from 127.0.0.1:84)");
        let partial = m.sample_at(now);
        assert_eq!(partial.jobs, 2);
        assert!(partial.activity_stale);
        let batch = partial.activity.unwrap();
        assert_eq!(batch.videos[0].position, 30.);
        assert!(!batch.videos[0].can_skip);
        assert_eq!(batch.videos[0].eta, None);
        m.request_skip(batch.videos[0].id.clone());
        assert!(m.state.lock().unwrap().skip.is_none());
        let next = now + Duration::from_secs(1);
        assert!(m.state.lock().unwrap().accept(next, 2, next, snapshot(31.)));
        assert!(!m.sample_at(next).activity_stale);
        m.finish(83);
        assert!(m.sample_at(next).activity_stale);
        assert_eq!(m.sample_at(next).activity.unwrap().videos.len(), 1);
        m.register(83);
        m.server_log("running ffmpeg.exe [-c:v h264_nvenc reused.mp4] (from 127.0.0.1:83)");
        m.finish(84);
        assert_eq!(m.sample_at(next).jobs, 1);
        assert!(m.sample_at(next).activity.unwrap().videos.is_empty());
    }

    #[test]
    fn mixed_batch_cannot_outlive_a_short_gap() {
        let (m, now) = running();
        m.register(84);
        m.server_log("running ffmpeg.exe [-c:v libx264 another.mp4] (from 127.0.0.1:84)");
        assert!(m
            .sample_at(now + Duration::from_secs(45))
            .activity
            .is_none());
    }

    #[test]
    fn frozen_while_active_then_expires_even_if_only_status_is_signed() {
        let (m, now) = running();
        let s = m.sample_at(now + FRESH);
        assert!(!s.connected && s.activity_stale);
        assert_eq!(s.activity_age_secs, Some(18));
        assert_eq!(s.contact_age_secs, Some(18));
        let a = s.activity.unwrap();
        assert_eq!(a.videos[0].position, 30.);
        assert_eq!(a.videos[0].eta, None);
        assert!(!a.videos[0].can_skip);
        let later = now + Duration::from_secs(120);
        m.state.lock().unwrap().last_contact = Some(later);
        let s = m.sample_at(later);
        assert!(s.connected && s.activity_stale);
        assert_eq!(s.activity_age_secs, Some(120));
        assert_eq!(s.activity.unwrap().videos[0].position, 30.);
        m.state.lock().unwrap().last_contact = Some(now + SNAPSHOT_LIMIT);
        assert!(m.sample_at(now + SNAPSHOT_LIMIT).activity.is_none());
    }

    #[test]
    fn snapshot_does_not_resurrect_after_disconnect_or_session_replacement() {
        let (m, now) = running();
        assert!(m.sample_at(now + CONTACT_LIMIT).activity.is_none());
        m.state.lock().unwrap().last_contact = Some(now + CONTACT_LIMIT);
        assert!(m.sample_at(now + CONTACT_LIMIT).activity.is_none());
        let (m, now) = running();
        let poll = now + Duration::from_secs(1);
        m.finish(83);
        assert!(m.sample_at(poll).activity.unwrap().videos.is_empty());
        m.register(83);
        m.server_log("running ffmpeg.exe [-c:v h264_nvenc next.mp4] (from 127.0.0.1:83)");
        assert!(!m.state.lock().unwrap().accept(poll, 1, poll, snapshot(31.)));
        assert!(m.sample_at(poll).activity.unwrap().videos.is_empty());
        assert!(m.sample_at(now + FRESH).activity.is_none());
    }

    #[test]
    fn signed_completion_wins_over_delayed_poll_and_clears_skip() {
        let (m, now) = running();
        let later = now + Duration::from_secs(5);
        let mut done = snapshot(60.);
        done.videos.clear();
        assert!(m.state.lock().unwrap().accept(later, 1, later, done));
        assert!(!m.state.lock().unwrap().accept(now, 1, later, snapshot(39.)));
        assert!(m.sample_at(later).activity.unwrap().videos.is_empty());
        assert!(m.sample_at(later + FRESH).activity.is_none());
    }

    #[test]
    fn delayed_log_exit_clears_frozen_activity_and_pending_action() {
        let (m, now) = running();
        m.request_skip("1234567890abcdef1234567890abcdef".to_owned());
        assert!(m.state.lock().unwrap().skip.is_some());
        let paused = now + Duration::from_secs(40);
        assert!(m.sample_at(paused).activity_stale);
        assert!(m.state.lock().unwrap().skip.is_none());
        m.server_log("process exited with code 0 (from 127.0.0.1:83)");
        assert!(m.sample_at(paused).activity.is_none());
        assert_eq!(m.sample_at(paused).jobs, 0);
    }

    #[test]
    #[ignore = "requires Python and the bundled protocol reference"]
    fn receive_activity_from_paired_addon() {
        use std::{net::TcpListener, process::Command, thread, time::Duration};
        let reference = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/reference");
        assert!(
            reference.join("monitor.py").is_file(),
            "Missing protocol reference"
        );
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let meter = Meter::default();
        let addr = listener.local_addr().unwrap().to_string();
        thread::scope(|scope| {
            let handler = scope.spawn(|| {
                for round in 0..2 {
                    // A missing Python interpreter or a failed poll must not block scope cleanup.
                    // The initial poll includes Python startup on the Windows host.
                    let timeout = if round == 0 { 120 } else { 15 };
                    let deadline = std::time::Instant::now() + Duration::from_secs(timeout);
                    let s = loop {
                        match listener.accept() {
                            Ok((stream, _)) => break stream,
                            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                                assert!(
                                    std::time::Instant::now() < deadline,
                                    "Missing poll {round}"
                                );
                                thread::sleep(Duration::from_millis(5));
                            }
                            Err(e) => panic!("Failed to accept poll {round}: {e}"),
                        }
                    };
                    s.set_nonblocking(false).unwrap();
                    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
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
assert r.get("remoteDrain") and r["streams"]==1, r.get("state")
r=monitor.poll({"address":sys.argv[1],"secret":"ephemeral-test"},summary)
assert r.get("skipJob") == summary["videos"][0]["id"], r.get("state")
"#;
            let status = Command::new("python")
                .args(["-B", "-S", "-c", code, &addr])
                .current_dir(&reference)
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
