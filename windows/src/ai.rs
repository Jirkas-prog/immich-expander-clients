//! One protected request per connection to the local Immich ML service.
//! The add-on never controls the destination, URL, method or custom headers.
use crate::telemetry::read_by;
use aes_gcm::{
    aead::{AeadInPlace, KeyInit},
    Aes256Gcm, Nonce,
};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::{
    io::{self, Write},
    net::TcpStream,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::Security::Cryptography::{
    BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
};

pub const MAGIC: &[u8; 4] = b"IXA1";
const MODELS: [&str; 3] = ["clip", "facial-recognition", "ocr"];
const MAX_REQUEST: usize = 16 * 1024 * 1024;
const MAX_RESPONSE: usize = 8 * 1024 * 1024;
const TAG: usize = 16;
const REQUEST: [u8; 12] = [0; 12];
const RESPONSE: [u8; 12] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
const LOOPBACK: &str = "http://127.0.0.1:13003";
const PING_TTL: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Policy {
    pub tasks: [bool; 3],
    pub limit: usize,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            tasks: [false; 3],
            limit: 1,
        }
    }
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Snapshot {
    pub online: Option<bool>,
    pub allowed: bool,
    pub active: [usize; 3],
    pub completed: [u64; 3],
    pub errors: [u64; 3],
    pub minutes: [[u32; 10]; 3],
}
#[derive(Default)]
struct State {
    cfg: Policy,
    report: Snapshot,
    checked: Option<Instant>,
    probing: bool,
    pending_bytes: usize,
    minute: Option<Instant>,
}
impl State {
    // Ten rolling minute buckets per capability, all in process memory.
    fn advance(&mut self, now: Instant) {
        let last = self.minute.get_or_insert(now);
        let passed = now.saturating_duration_since(*last).as_secs() / 60;
        if passed == 0 {
            return;
        }
        let n = passed.min(10) as usize;
        *last += Duration::from_secs(passed * 60);
        for line in &mut self.report.minutes {
            line.rotate_left(n);
            line[10 - n..].fill(0);
        }
    }
    fn permitted(&self) -> bool {
        self.report.allowed && self.cfg.tasks.contains(&true)
    }
    fn active(&self) -> usize {
        self.report.active.iter().sum()
    }
    fn online(&self) -> bool {
        self.report.online == Some(true) && self.checked.is_some_and(|t| t.elapsed() <= PING_TTL)
    }
    fn record_ping(&mut self, ok: bool) {
        self.report.online = Some(ok);
        self.checked = Some(Instant::now());
    }
}

#[derive(Default)]
pub struct Service(Mutex<State>);

struct Pending<'a>(&'a Service, usize);
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.0 .0.lock().unwrap().pending_bytes -= self.1;
    }
}
struct Slot<'a>(&'a Service, usize);
impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0 .0.lock().unwrap().report.active[self.1] -= 1;
    }
}

fn agent(seconds: u64) -> ureq::Agent {
    // Loopback only. In particular, do not send previews through an environment proxy.
    ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(1)))
        .timeout_global(Some(Duration::from_secs(seconds)))
        .max_response_header_size(16384)
        .build()
        .into()
}
fn ping(base: &str) -> bool {
    agent(2)
        .get(format!("{base}/ping"))
        .call()
        .is_ok_and(|mut response| {
            response.status().as_u16() == 200
                && response
                    .body_mut()
                    .with_config()
                    .limit(128)
                    .read_to_vec()
                    .is_ok_and(|v| matches!(v.as_slice(), b"pong" | b"\"pong\""))
        })
}
fn predict(base: &str, content_type: &str, data: &[u8], task: usize) -> Result<Vec<u8>, u16> {
    let mut reply = agent(120)
        .post(format!("{base}/predict"))
        .header("Content-Type", content_type)
        .send(data)
        .map_err(|_| 502u16)?;
    if reply.status().as_u16() != 200 {
        return Err(502);
    }
    let body = reply
        .body_mut()
        .with_config()
        .limit((MAX_RESPONSE - 2) as u64)
        .read_to_vec()
        .map_err(|_| 502u16)?;
    // Reject a response for a different model or a malformed local response.
    let json: serde_json::Value = serde_json::from_slice(&body).map_err(|_| 502u16)?;
    if json.get(MODELS[task]).is_none_or(|value| value.is_null()) {
        return Err(502);
    }
    Ok(body)
}

fn parse(frame: &[u8]) -> Option<(usize, &str, &[u8])> {
    let tag = *frame.first()?;
    if !(1..=3).contains(&tag) {
        return None;
    }
    let task = tag as usize - 1;
    let len = u16::from_be_bytes(frame.get(1..3)?.try_into().ok()?) as usize;
    let ct = std::str::from_utf8(frame.get(3..3 + len)?).ok()?;
    let boundary = ct.strip_prefix("multipart/form-data; boundary=")?;
    if !(1..=70).contains(&boundary.len())
        || !boundary
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
    {
        return None;
    }
    let data = frame.get(3 + len..)?;
    // Immich sends the model selection before the image/text. Check the actual model
    // as well as the frame tag so an opt-in to one model cannot enable the others.
    let prefix =
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"entries\"\r\n\r\n");
    let entries = data.strip_prefix(prefix.as_bytes())?;
    let len = entries.iter().take(16385).position(|b| *b == b'\r')?;
    let model: serde_json::Map<String, serde_json::Value> =
        serde_json::from_slice(&entries[..len]).ok()?;
    if model.len() != 1 || !model.contains_key(MODELS[task]) {
        return None;
    }
    let second = format!("\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"");
    let content = entries[len..].strip_prefix(second.as_bytes())?;
    if !content.starts_with(b"image\"") && !(task == 0 && content.starts_with(b"text\"")) {
        return None;
    }
    let end = format!("\r\n--{boundary}--");
    let body = content
        .strip_suffix(b"\r\n")
        .unwrap_or(content)
        .strip_suffix(end.as_bytes())?;
    if body
        .split(|b| *b == b'\n')
        .any(|line| line.starts_with(b"--") && line[2..].starts_with(boundary.as_bytes()))
    {
        return None;
    }
    Some((task, ct, data))
}
fn cipher(secret: &[u8], challenge: &[u8; 32]) -> Aes256Gcm {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(secret).expect("HMAC key");
    mac.update(b"expander/ai/v1");
    mac.update(challenge);
    Aes256Gcm::new(&mac.finalize().into_bytes())
}
impl Service {
    pub fn configure(self: &Arc<Self>, policy: Policy, allowed: bool) -> Snapshot {
        let mut state = self.0.lock().unwrap();
        state.advance(Instant::now());
        state.cfg = policy;
        state.report.allowed = allowed;
        if !state.permitted() {
            state.report.online = None;
            state.checked = None;
        } else if !state.probing
            && state
                .checked
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(5))
        {
            state.probing = true;
            let shared = Arc::clone(self);
            thread::spawn(move || {
                let ok = ping(LOOPBACK);
                let mut s = shared.0.lock().unwrap();
                s.probing = false;
                if s.permitted() {
                    s.record_ping(ok)
                }
            });
        }
        state.report
    }
    fn reserve(&self, size: usize) -> io::Result<Pending<'_>> {
        let mut s = self.0.lock().unwrap();
        // Keep unauthenticated frame allocations bounded, even with many slow peers.
        if !(TAG + 1..=MAX_REQUEST + TAG).contains(&size)
            || s.pending_bytes + size > 2 * (MAX_REQUEST + TAG) + 4096
        {
            return Err(io::Error::other("AI request size"));
        }
        s.pending_bytes += size;
        Ok(Pending(self, size))
    }
    fn slot(&self, task: usize) -> Result<Slot<'_>, u16> {
        let mut s = self.0.lock().unwrap();
        if !s.cfg.tasks[task] {
            return Err(403);
        }
        if !s.permitted() {
            return Err(503);
        }
        if s.active() >= s.cfg.limit {
            return Err(429);
        }
        s.report.active[task] += 1;
        Ok(Slot(self, task))
    }
    fn request(&self, data: &[u8], base: &str) -> Result<Vec<u8>, u16> {
        if data == [0] {
            let s = self.0.lock().unwrap();
            let tasks: Vec<usize> = (0..3).filter(|i| s.cfg.tasks[*i]).map(|i| i + 1).collect();
            let body = serde_json::json!({"ready":s.permitted()&&s.online(),"tasks":tasks,"active":s.active(),"limit":s.cfg.limit});
            return Ok(body.to_string().into_bytes());
        }
        let (task, ct, payload) = parse(data).ok_or(403u16)?;
        let _slot = self.slot(task)?;
        let result = predict(base, ct, payload, task);
        let mut s = self.0.lock().unwrap();
        if result.is_ok() {
            s.advance(Instant::now());
            s.report.minutes[task][9] += 1;
            s.report.completed[task] += 1;
            s.record_ping(true);
        } else {
            s.report.errors[task] += 1;
            s.checked = None;
        }
        drop(s);
        result
    }
    pub fn serve(
        &self,
        mut socket: &TcpStream,
        key: &[u8],
        valid: impl FnOnce() -> bool,
    ) -> io::Result<()> {
        socket.set_write_timeout(Some(Duration::from_secs(6)))?;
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
            return Err(io::Error::other("Random generation failed"));
        }
        socket.write_all(MAGIC)?;
        socket.write_all(&nonce)?;
        let aes = cipher(key, &nonce);
        let mut bytes = [0; 4];
        read_by(socket, &mut bytes, Instant::now() + Duration::from_secs(5))?;
        let size = u32::from_be_bytes(bytes) as usize;
        let pending = self.reserve(size)?;
        let mut frame = vec![0; size];
        read_by(socket, &mut frame, Instant::now() + Duration::from_secs(35))?;
        aes.decrypt_in_place(Nonce::from_slice(&REQUEST), MAGIC, &mut frame)
            .map_err(|_| io::Error::other("Invalid AI authentication"))?;
        drop(pending);
        if !valid() {
            return Ok(());
        }
        let mut reply = match self.request(&frame, LOOPBACK) {
            Ok(data) => {
                let mut result = Vec::with_capacity(data.len() + TAG + 2);
                result.extend(200u16.to_be_bytes());
                result.extend(data);
                result
            }
            Err(status) => status.to_be_bytes().to_vec(),
        };
        drop(frame);
        aes.encrypt_in_place(Nonce::from_slice(&RESPONSE), MAGIC, &mut reply)
            .map_err(|_| io::Error::other("AI response encryption failed"))?;
        socket.write_all(&(reply.len() as u32).to_be_bytes())?;
        socket.write_all(&reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Read},
        net::TcpListener,
    };

    fn frame(kind: u8) -> Vec<u8> {
        let ct = b"multipart/form-data; boundary=TEST";
        let mut f = vec![kind];
        f.extend((ct.len() as u16).to_be_bytes());
        f.extend(ct);
        f.extend(format!("--TEST\r\nContent-Disposition: form-data; name=\"entries\"\r\n\r\n{{\"{}\":{{}}}}\r\n--TEST\r\nContent-Disposition: form-data; name=\"image\"; filename=\"blob\"\r\nContent-Type: image/jpeg\r\n\r\nabc\r\n--TEST--\r\n",MODELS[kind as usize-1]).as_bytes());
        f
    }
    fn enabled() -> Service {
        let service = Service::default();
        {
            let mut s = service.0.lock().unwrap();
            s.cfg.tasks = [true, true, false];
            s.report.allowed = true;
            s.record_ping(true);
        }
        service
    }
    #[test]
    fn python_cryptography_known_answers_and_tamper() {
        let aes = cipher(b"test-only", &std::array::from_fn(|i| i as u8));
        let mut bytes = vec![
            78, 60, 42, 14, 178, 195, 226, 20, 155, 191, 255, 40, 6, 10, 213, 163, 221,
        ];
        let mut changed = bytes.clone();
        changed[0] ^= 1;
        assert!(aes
            .decrypt_in_place(Nonce::from_slice(&REQUEST), MAGIC, &mut changed)
            .is_err());
        aes.decrypt_in_place(Nonce::from_slice(&REQUEST), MAGIC, &mut bytes)
            .unwrap();
        assert_eq!(bytes, [0]);
        let mut reply = vec![0, 200, 123, 125];
        aes.encrypt_in_place(Nonce::from_slice(&RESPONSE), MAGIC, &mut reply)
            .unwrap();
        assert_eq!(
            reply,
            [
                92, 1, 233, 9, 39, 39, 63, 29, 160, 173, 76, 166, 148, 123, 55, 51, 135, 51, 215,
                52
            ]
        );
    }
    #[test]
    fn exact_task_and_safe_headers() {
        for n in 1..=3 {
            assert_eq!(parse(&frame(n)).unwrap().0, n as usize - 1)
        }
        let mut mismatch = frame(1);
        mismatch[0] = 2;
        assert!(parse(&mismatch).is_none());
        let mut bad = frame(1);
        bad[30] = b'\r';
        assert!(parse(&bad).is_none());
        let mut truncated = frame(2);
        truncated.truncate(11);
        assert!(parse(&truncated).is_none());
        let mut duplicate = frame(1);
        duplicate.extend_from_slice(&frame(1));
        assert!(parse(&duplicate).is_none());
        assert!(parse(&[0]).is_none());
    }
    #[test]
    fn one_budget_for_all_enabled_tasks_and_inflight_jobs_finish() {
        let service = enabled();
        let held = service.slot(0).unwrap();
        assert_eq!(service.slot(1).err(), Some(429));
        assert_eq!(service.slot(2).err(), Some(403));
        let status: serde_json::Value =
            serde_json::from_slice(&service.request(&[0], LOOPBACK).unwrap()).unwrap();
        assert_eq!(
            status,
            serde_json::json!({"ready":true,"tasks":[1,2],"active":1,"limit":1})
        );
        service.0.lock().unwrap().report.allowed = false;
        assert_eq!(service.slot(0).err(), Some(503));
        drop(held);
        assert_eq!(service.0.lock().unwrap().active(), 0);
        let budget = service.reserve(MAX_REQUEST + TAG).unwrap();
        let twin = service.reserve(MAX_REQUEST + TAG).unwrap();
        assert!(service.reserve(4097).is_err());
        assert!(service.reserve(MAX_REQUEST + TAG + 1).is_err());
        drop((budget, twin));
        assert_eq!(service.0.lock().unwrap().pending_bytes, 0);
    }
    #[test]
    fn ten_minutes_of_counts_in_memory() {
        let mut s = State::default();
        let now = Instant::now();
        s.advance(now);
        s.report.minutes[2][9] = 12;
        s.advance(now + Duration::from_secs(60));
        assert_eq!(s.report.minutes[2][8], 12);
        s.advance(now + Duration::from_secs(600));
        assert_eq!(s.report.minutes[2], [0; 10]);
    }
    #[test]
    #[ignore = "requires Node.js 22+ and loopback access"]
    fn node_multipart_and_full_status_handshake() {
        use base64::{engine::general_purpose::STANDARD, Engine};
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        server.set_nonblocking(true).unwrap();
        let port = server.local_addr().unwrap().port();
        thread::scope(|scope| {
            let handler = scope.spawn(|| {
                let deadline = Instant::now() + Duration::from_secs(30);
                let stream = loop {
                    match server.accept() {
                        Ok((socket, _)) => break socket,
                        Err(e)
                            if e.kind() == io::ErrorKind::WouldBlock
                                && Instant::now() < deadline =>
                        {
                            thread::sleep(Duration::from_millis(5))
                        }
                        Err(e) => panic!("missing Node request: {e}"),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                let mut preamble = [0; 4];
                read_by(&stream, &mut preamble, deadline).unwrap();
                assert_eq!(&preamble, MAGIC);
                enabled().serve(&stream, b"test-only", || true).unwrap();
            });
            let result = std::process::Command::new("node")
                .args(["tests/ai-wire.cjs", &port.to_string()])
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let data = STANDARD.decode(&result.stdout).unwrap();
            assert_eq!(parse(&data).unwrap().0, 0);
            handler.join().unwrap();
        })
    }

    #[test]
    fn loopback_routes_only_the_model_body_and_rejects_redirects() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        server.set_nonblocking(true).unwrap();
        let base = format!("http://{}", server.local_addr().unwrap());
        let service = enabled();
        let f = frame(1);
        let (_, ct, body) = parse(&f).unwrap();
        thread::scope(|scope| {
            let task=scope.spawn(||{
                for i in 0..3{
                    let deadline=Instant::now()+Duration::from_secs(8);
                    let mut socket=loop {
                        match server.accept(){
                            Ok((stream,_))=>break stream,
                            Err(e) if e.kind()==io::ErrorKind::WouldBlock && Instant::now()<deadline => thread::sleep(Duration::from_millis(5)),
                            Err(e)=>panic!("mock AI request {i}: {e}")
                        }
                    };
                    socket.set_nonblocking(false).unwrap();
                    socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                    let mut r=BufReader::new(&socket);
                    let mut request=String::new();
                    while !request.ends_with("\r\n\r\n"){assert_ne!(r.read_line(&mut request).unwrap(),0)}
                    if i==0{
                        assert!(request.starts_with("GET /ping "));
                        socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\npong").unwrap();
                    }else{
                        assert!(request.starts_with("POST /predict "));
                        assert!(request.to_ascii_lowercase().contains(&format!("content-length: {}",body.len())));
                        assert!(request.contains(ct));
                        let mut data=vec![0;body.len()];r.read_exact(&mut data).unwrap();
                        assert_eq!(data,body);
                        if i==1{
                            socket.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\nc\r\n{\"clip\":\"x\"}\r\n0\r\n\r\n").unwrap();
                        }else{
                            socket.write_all(b"HTTP/1.1 307 Temporary Redirect\r\nLocation: /wrong\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                        }
                    }
                }
            });
            assert!(ping(&base));
            assert_eq!(service.request(&f, &base).unwrap(), br#"{"clip":"x"}"#);
            assert_eq!(service.request(&f, &base).err(), Some(502));
            task.join().unwrap();
        });
        let s = service.0.lock().unwrap();
        assert_eq!(s.active(), 0);
        assert_eq!(s.report.completed[0], 1);
        assert_eq!(s.report.errors[0], 1);
    }
}
