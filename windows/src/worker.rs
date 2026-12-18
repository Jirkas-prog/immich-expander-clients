use crate::{
    encoder::{Backend, Endpoint},
    governor::{self, Report},
    hardware::{self, Inventory},
    network::{decide, discover, Mode, Networks, Route},
    routing::{resolve, Codec},
    settings::{self, Settings},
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
    pub inventory: Option<Arc<Inventory>>,
    pub scanning: bool,
    pub scan_error: Option<String>,
    pub report: Report,
    pub waiting: bool,
    pub missing_encoder: bool,
    pub nets: Networks,
    pub address: Option<Ipv4Addr>,
    pub listener: Option<Route>,
    pub mode: Mode,
    pub ready: bool,
    pub admission: Option<(bool, bool, usize)>,
    pub traffic: Sample,
    pub ai: crate::ai::Snapshot,
    pub trial_left: u64,
    pub error: Option<String>,
}
impl Default for Status {
    fn default() -> Self {
        Self {
            inventory: None,
            scanning: false,
            scan_error: None,
            report: Report::default(),
            waiting: false,
            missing_encoder: false,
            nets: Networks::default(),
            address: None,
            listener: None,
            mode: Mode::NoLan,
            ready: false,
            admission: None,
            traffic: Sample::default(),
            ai: crate::ai::Snapshot::default(),
            trial_left: 0,
            error: None,
        }
    }
}
pub enum Command {
    Scan,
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
    let ai = Arc::<crate::ai::Service>::default();
    let mut backend: Option<Backend> = None;
    let scan = || {
        let dir = dir.clone();
        thread::spawn(move || hardware::detect(&dir))
    };
    let mut pending = Some(scan());
    let mut inventory = None::<Arc<Inventory>>;
    let mut scan_error = None;
    let mut trial = None::<Instant>;
    let mut failed = None::<(Route, Instant, String)>;
    loop {
        if pending.as_ref().is_some_and(|job| job.is_finished()) {
            let result = pending
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| Err(std::io::Error::other("Device detection stopped")))
                .and_then(|devices| {
                    settings::store_hardware(&devices)?;
                    Ok(devices)
                });
            match result {
                Ok(devices) => {
                    inventory = Some(Arc::new(devices));
                    scan_error = None;
                }
                Err(e) => scan_error = Some(e.to_string()),
            }
        }
        let perf = &cfg.performance;
        let missing_encoder = inventory.as_ref().is_some_and(|inv| {
            resolve(inv, Codec::H264, &perf.encoders[0]).is_none()
                || (cfg.max_jobs > 1
                    && !perf.extra_h264.is_empty()
                    && resolve(inv, Codec::H264, &perf.extra_h264).is_none())
        });
        let unavailable = inventory.is_none() || missing_encoder;
        let mut limits = perf.limits;
        if perf.finish_on_input {
            limits.idle_seconds = 0;
        }
        let idle_seconds = governor::idle_seconds();
        let mut status = Status {
            inventory: inventory.clone(),
            scanning: pending.is_some(),
            scan_error: scan_error.clone(),
            missing_encoder,
            waiting: cfg.enabled && perf.waiting(idle_seconds),
            report: Report {
                idle_seconds,
                ..Report::default()
            },
            ..Status::default()
        };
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
                        match Endpoint::start(allowed, key, ai.clone()) {
                            Ok(e) => endpoint = Some(e),
                            Err(e) => status.error = Some(e.to_string()),
                        }
                    }
                    if let Some(ep) = endpoint.as_mut() {
                        status.listener = Some(ep.route);
                        status.admission = Some(ep.local_policy(
                            cfg.drain || unavailable,
                            cfg.max_jobs,
                            perf.limits.idle_seconds,
                        ));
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
                                && !unavailable
                                && failed.as_ref().is_none_or(|(_, at, _)| {
                                    at.elapsed() >= Duration::from_secs(15)
                                })
                            {
                                let start = Backend::start(&dir, key, ep.meter.clone()).and_then(
                                    |mut b| {
                                        b.governor.configure(limits)?;
                                        Ok(b)
                                    },
                                );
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
                            if let Some(b) = backend.as_mut() {
                                let error = b.governor.configure(limits).err();
                                status.report = b.governor.status();
                                status.error = error
                                    .map(|e| e.to_string())
                                    .or_else(|| status.report.error.clone());
                                if status.error.is_some() {
                                    status.admission = Some(ep.local_policy(
                                        true,
                                        cfg.max_jobs,
                                        perf.limits.idle_seconds,
                                    ));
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
        status.ai = ai.configure(
            cfg.ai,
            status.listener.is_some()
                && status.mode == Mode::Ready
                && !cfg.drain
                && !status.waiting,
        );
        *state.lock().unwrap() = status;
        match rx.recv_timeout(if pending.is_some() {
            Duration::from_millis(450)
        } else {
            Duration::from_secs(1)
        }) {
            Ok(Command::Scan) => {
                if pending.is_none() {
                    pending = Some(scan());
                }
            }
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
