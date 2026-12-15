use crate::{
    encoder::{test_gpu, Backend, Endpoint},
    network::{decide, discover, Mode, Networks, Route},
    settings::Settings,
    telemetry::Sample,
};
use std::{
    net::Ipv4Addr,
    path::PathBuf,
    sync::{
        mpsc::{self, Receiver, Sender},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Debug)]
pub struct Status {
    pub nets: Networks,
    pub address: Option<Ipv4Addr>,
    pub mode: Mode,
    pub ready: bool,
    pub admission: Option<(bool, bool, usize)>,
    pub traffic: Sample,
    pub trial_left: u64,
    pub error: Option<String>,
}
impl Default for Status {
    fn default() -> Self {
        Self {
            nets: Networks::default(),
            address: None,
            mode: Mode::NoLan,
            ready: false,
            admission: None,
            traffic: Sample::default(),
            trial_left: 0,
            error: None,
        }
    }
}
pub enum Command {
    Skip(String),
    Apply(Settings),
    Trial(bool),
    Stop,
}
pub struct Worker {
    pub tx: Sender<Command>,
    pub state: Arc<Mutex<Status>>,
    handle: Option<thread::JoinHandle<()>>,
}
impl Worker {
    pub fn new(cfg: Settings, key: String, dir: PathBuf) -> Self {
        let (tx, rx) = mpsc::channel();
        let state = Arc::new(Mutex::new(Status::default()));
        let shared = state.clone();
        let handle = thread::spawn(move || run(cfg, &key, dir, rx, shared));
        Self {
            tx,
            state,
            handle: Some(handle),
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Stop);
        if let Some(t) = self.handle.take() {
            let _ = t.join();
        }
    }
}
fn run(
    mut cfg: Settings,
    key: &str,
    dir: PathBuf,
    rx: Receiver<Command>,
    state: Arc<Mutex<Status>>,
) {
    let mut endpoint: Option<Endpoint> = None;
    let mut backend: Option<Backend> = None;
    let mut gpu_ok = false;
    let mut trial = None::<Instant>;
    let mut failed = None::<(Route, Instant, String)>;
    loop {
        let mut status = Status::default();
        match discover() {
            Ok(nets) => {
                let now = Instant::now();
                status.trial_left = trial
                    .and_then(|t| t.checked_duration_since(now))
                    .map_or(0, |t| t.as_secs() + 1);
                let (address, route, mode) = decide(&cfg, &nets, status.trial_left > 0);
                status.address = address;
                status.mode = mode;
                status.nets = nets;
                // Pausing encoding leaves the authenticated monitor available on permitted networks.
                let allowed = if cfg.enabled {
                    route
                } else {
                    let allowed_settings = Settings {
                        enabled: true,
                        ..cfg.clone()
                    };
                    decide(&allowed_settings, &status.nets, false).1
                };
                if endpoint
                    .as_ref()
                    .is_some_and(|e| Some(e.route) != allowed || !e.alive())
                {
                    endpoint = None;
                    backend = None;
                    failed = None;
                }
                if let Some(allowed) = allowed {
                    if endpoint.is_none() {
                        match Endpoint::start(allowed, key) {
                            Ok(e) => endpoint = Some(e),
                            Err(e) => status.error = Some(e.to_string()),
                        }
                    }
                    if let Some(ep) = endpoint.as_mut() {
                        status.admission = Some(ep.local_policy(cfg.drain, cfg.max_jobs));
                        if route.is_none() {
                            ep.set_backend(None);
                            backend = None;
                            failed = None;
                        } else {
                            if backend.as_mut().is_some_and(|b| !b.alive()) {
                                ep.set_backend(None);
                                backend = None;
                                failed = Some((allowed, now, "Encoder stopped".into()));
                            }
                            if backend.is_none()
                                && failed.as_ref().is_none_or(|(_, at, _)| {
                                    at.elapsed() >= Duration::from_secs(15)
                                })
                            {
                                let start = (|| {
                                    if !gpu_ok {
                                        gpu_ok = test_gpu(&dir)?;
                                        if !gpu_ok {
                                            return Err(std::io::Error::other(
                                                "H.264 NVENC test failed",
                                            ));
                                        }
                                    }
                                    Backend::start(&dir, key, ep.meter.clone())
                                })();
                                match start {
                                    Ok(b) => {
                                        ep.set_backend(Some(b.address));
                                        backend = Some(b);
                                        failed = None;
                                    }
                                    Err(e) => {
                                        failed = Some((allowed, Instant::now(), e.to_string()))
                                    }
                                }
                            }
                            status.ready = ep.accepts_job();
                            if let Some((_, _, e)) = &failed {
                                status.error = Some(e.clone());
                            }
                        }
                        status.traffic = ep.meter.sample();
                    }
                }
            }
            Err(e) => {
                endpoint = None;
                backend = None;
                failed = None;
                status.error = Some(e.to_string());
            }
        }
        *state.lock().unwrap() = status;
        match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(Command::Skip(id)) => {
                if let Some(ep) = &endpoint {
                    ep.meter.request_skip(id);
                }
            }
            Ok(Command::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Ok(Command::Apply(new)) => {
                if cfg.peer != new.peer
                    || cfg.gateway != new.gateway
                    || cfg.network != new.network
                    || !new.enabled
                    || cfg.home_only != new.home_only
                {
                    trial = None;
                }
                cfg = new;
                failed = None;
            }
            Ok(Command::Trial(start)) => {
                trial = if start && cfg.enabled && !cfg.peer.is_empty() {
                    Some(Instant::now() + Duration::from_secs(300))
                } else {
                    None
                };
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}
