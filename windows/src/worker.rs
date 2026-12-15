use crate::{
    encoder::Encoder,
    network::{decide, discover, Mode, Networks, Route},
    settings::Settings,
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
    pub clients: usize,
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
            clients: 0,
            trial_left: 0,
            error: None,
        }
    }
}
pub enum Command {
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
    let mut encoder: Option<Encoder> = None;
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
                if let Some(e) = encoder.as_mut() {
                    if Some(e.route) != route {
                        encoder = None;
                    } else if !e.alive() {
                        failed = Some((e.route, now, "Encoder stopped".into()));
                        encoder = None;
                    }
                }
                if let Some(route) = route {
                    if encoder.is_none() {
                        let retry = failed.as_ref().is_none_or(|(last, at, _)| {
                            *last != route || at.elapsed() >= Duration::from_secs(15)
                        });
                        if retry {
                            match Encoder::start(&dir, route, key) {
                                Ok(e) => {
                                    encoder = Some(e);
                                    failed = None
                                }
                                Err(e) => failed = Some((route, Instant::now(), e.to_string())),
                            }
                        }
                        if let Some((_, _, e)) = &failed {
                            status.error = Some(e.clone());
                        }
                    }
                    if let Some(e) = &encoder {
                        status.ready = true;
                        status.clients = e.clients();
                    }
                } else {
                    failed = None;
                }
            }
            Err(e) => {
                encoder = None;
                status.error = Some(e.to_string());
            }
        }
        *state.lock().unwrap() = status;
        match rx.recv_timeout(Duration::from_secs(2)) {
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
