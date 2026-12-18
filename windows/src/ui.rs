mod ai;
mod design;
mod help;
mod performance;
mod setup;
use crate::telemetry::Sample;
use crate::{
    firewall::{
        self, Action as FirewallAction, Endpoint as FirewallEndpoint, State as FirewallState,
    },
    instance::{Instance, Signal},
    network::Mode,
    routing::{self, Codec},
    settings::{self, Settings},
    worker::{Command, Status, Worker},
};
use eframe::egui::{self, Color32 as C, RichText, Ui};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc,
    },
    thread,
    time::Duration,
};
use tray_icon::{
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
    Icon, TrayIcon, TrayIconBuilder, TrayIconEvent,
};

const BG: C = C::from_rgb(6, 8, 12);
const PANEL: C = C::from_rgb(16, 21, 29);
const EDGE: C = C::from_rgb(40, 54, 68);
const TEXT: C = C::from_rgb(237, 241, 249);
const DIM: C = C::from_rgb(169, 181, 201);
const ACC: C = C::from_rgb(173, 207, 255);
const GOOD: C = C::from_rgb(129, 221, 177);
type Pair = (&'static str, &'static str);
fn tr(cs: bool, words: Pair) -> &'static str {
    if cs {
        words.1
    } else {
        words.0
    }
}
const SAVE_ERROR: Pair = (
    "Could not save your settings.",
    "Nastavení se nepodařilo uložit.",
);
const STARTUP_ERROR: Pair = (
    "Could not change startup at sign-in.",
    "Automatické spouštění po přihlášení se nepodařilo změnit.",
);

fn preference_error(cs: bool, action: Pair, error: &std::io::Error) -> String {
    let advice = match error.kind() {
        std::io::ErrorKind::PermissionDenied => (
            "Windows denied access. Check your account permissions and try again.",
            "Windows odepřel přístup. Zkontroluj oprávnění svého účtu a zkus to znovu.",
        ),
        std::io::ErrorKind::InvalidInput => (
            "Check the values you entered and try again.",
            "Zkontroluj zadané hodnoty a zkus to znovu.",
        ),
        _ => (
            "Try again. If the problem persists, check your Windows account permissions.",
            "Zkus to znovu. Pokud potíže trvají, zkontroluj oprávnění účtu ve Windows.",
        ),
    };
    let mut message = format!("{} {}", tr(cs, action), tr(cs, advice));
    if let Some(code) = error.raw_os_error() {
        message.push_str(&format!(" (Windows {code})"));
    }
    message
}

fn contact_label(traffic: &Sample) -> Pair {
    if traffic.connected {
        ("Connected", "Připojeno")
    } else if traffic.jobs > 0 {
        ("Updates delayed", "Údaje mají zpoždění")
    } else {
        ("No recent contact", "Bez aktuálního spojení")
    }
}
#[derive(Clone, Copy, PartialEq)]
enum Page {
    Help,
    Setup,
    Encoder,
    Ai,
    Pairing,
    Network,
    Settings,
}
#[derive(Clone, Copy, PartialEq)]
enum Section {
    All,
    Hardware,
    Limits,
    General,
}
enum Event {
    Open,
    Toggle,
    Quit,
    Trial(bool),
    Gpu(Result<(), String>),
    Firewall(FirewallEndpoint, FirewallState),
}
pub fn app_icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../icon.png")).expect("bundled icon")
}
fn show(ctx: &egui::Context) {
    for c in [
        egui::ViewportCommand::Visible(true),
        egui::ViewportCommand::Minimized(false),
        egui::ViewportCommand::Focus,
    ] {
        ctx.send_viewport_cmd(c);
    }
    ctx.request_repaint();
}
#[derive(Clone, Copy)]
struct AppWindow(isize);
impl AppWindow {
    fn from_context(
        cc: &eframe::CreationContext<'_>,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let RawWindowHandle::Win32(handle) = cc.window_handle()?.as_raw() else {
            return Err(std::io::Error::other("Missing Windows window").into());
        };
        Ok(Self(handle.hwnd.get()))
    }
    fn reveal(self) {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let hwnd = self.0 as windows_sys::Win32::Foundation::HWND;
        unsafe {
            let cmd = if IsIconic(hwnd) != 0 {
                SW_RESTORE
            } else {
                SW_SHOW
            };
            ShowWindowAsync(hwnd, cmd);
            SetForegroundWindow(hwnd);
        }
    }
}
fn send_ui(tx: &Sender<Event>, ctx: &egui::Context, window: AppWindow, event: Event) {
    let reveal = matches!(event, Event::Open | Event::Quit);
    let _ = tx.send(event);
    if reveal {
        // A hidden viewport may not receive another frame to service an egui visibility command.
        window.reveal();
    }
    ctx.request_repaint();
}
struct Tray {
    _icon: TrayIcon,
    open: MenuItem,
    toggle: MenuItem,
    quit: MenuItem,
}
fn tray_labels(cs: bool, enabled: bool) -> [&'static str; 3] {
    [
        tr(cs, ("Open Immich Expander", "Otevřít Immich Expander")),
        if enabled {
            tr(
                cs,
                ("Finish jobs and pause", "Dokončit převody a pozastavit"),
            )
        } else {
            tr(cs, ("Enable encoding", "Povolit kódování"))
        },
        tr(cs, ("Quit", "Ukončit")),
    ]
}
impl Tray {
    fn new(
        ctx: &egui::Context,
        tx: &Sender<Event>,
        window: AppWindow,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let menu = Menu::new();
        let open = MenuItem::new("Open Immich Expander", true, None);
        let toggle = MenuItem::new("Pause encoding", true, None);
        let quit = MenuItem::new("Quit", true, None);
        menu.append_items(&[&open, &toggle, &PredefinedMenuItem::separator(), &quit])?;
        let i = app_icon();
        let tray = TrayIconBuilder::new()
            .with_tooltip("Immich Expander")
            .with_menu(Box::new(menu))
            .with_icon(Icon::from_rgba(i.rgba, i.width, i.height)?)
            .with_menu_on_left_click(false)
            .build()?;
        let (a, b, c) = (open.id().clone(), toggle.id().clone(), quit.id().clone());
        let target = tx.clone();
        let ui = ctx.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
            if e.id == a {
                send_ui(&target, &ui, window, Event::Open)
            } else if e.id == b {
                send_ui(&target, &ui, window, Event::Toggle)
            } else if e.id == c {
                send_ui(&target, &ui, window, Event::Quit)
            }
        })));
        let target = tx.clone();
        let ui = ctx.clone();
        TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
            if matches!(
                e,
                TrayIconEvent::Click {
                    button: tray_icon::MouseButton::Left,
                    button_state: tray_icon::MouseButtonState::Up,
                    ..
                }
            ) {
                send_ui(&target, &ui, window, Event::Open);
            }
        }));
        Ok(Self {
            _icon: tray,
            open,
            toggle,
            quit,
        })
    }
    fn labels(&self, cs: bool, enabled: bool) {
        let [open, toggle, quit] = tray_labels(cs, enabled);
        self.open.set_text(open);
        self.toggle.set_text(toggle);
        self.quit.set_text(quit);
    }
}
pub struct Desktop {
    window: AppWindow,
    cfg: Settings,
    draft: Settings,
    port: String,
    secret: String,
    worker: Worker,
    dir: PathBuf,
    tray: Tray,
    rx: Receiver<Event>,
    tx: Sender<Event>,
    running: Arc<AtomicBool>,
    page: Page,
    setup: setup::Wizard,
    section: Section,
    search: String,
    expanded: [bool; 6],
    first: bool,
    hidden: bool,
    startup_frame: bool,
    quitting: bool,
    auto: Option<bool>,
    gpu: Option<Result<(), String>>,
    gpu_busy: bool,
    firewall_busy: bool,
    firewall_result: Option<(FirewallEndpoint, FirewallState)>,
    feedback: String,
}
impl Desktop {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        cfg: Settings,
        key: String,
        dir: PathBuf,
        instance: Instance,
        hidden: bool,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let ctx = &cc.egui_ctx;
        design::configure(ctx);
        let (tx, rx) = mpsc::channel();
        let window = AppWindow::from_context(cc)?;
        let tray = Tray::new(ctx, &tx, window)?;
        let running = Arc::new(AtomicBool::new(true));
        let alive = running.clone();
        let target = tx.clone();
        let ui = ctx.clone();
        thread::spawn(move || {
            while alive.load(Ordering::Acquire) {
                if let Some(s) = instance.poll() {
                    send_ui(
                        &target,
                        &ui,
                        window,
                        match s {
                            Signal::Open => Event::Open,
                            Signal::Trial => Event::Trial(true),
                            Signal::End => Event::Trial(false),
                            Signal::Quit => Event::Quit,
                        },
                    );
                }
                thread::sleep(Duration::from_millis(150));
            }
        });
        let worker = Worker::new(cfg.clone(), key.clone(), dir.clone());
        tray.labels(cfg.language == "cs", cfg.enabled && !cfg.drain);
        if !hidden {
            window.reveal();
        }
        Ok(Self {
            window,
            draft: cfg.clone(),
            port: cfg.port.to_string(),
            secret: key,
            worker,
            dir,
            tray,
            rx,
            tx,
            running,
            page: if cfg.needs_guide() {
                Page::Setup
            } else {
                Page::Encoder
            },
            setup: setup::Wizard::new(&cfg),
            section: Section::All,
            search: String::new(),
            expanded: [false; 6],
            first: cfg.language.is_empty(),
            hidden,
            startup_frame: true,
            quitting: false,
            auto: settings::autostart().ok(),
            gpu: None,
            gpu_busy: false,
            firewall_busy: false,
            firewall_result: None,
            feedback: String::new(),
            cfg,
        })
    }
    fn cs(&self) -> bool {
        self.cfg.language == "cs"
    }
    fn save(&mut self, cfg: Settings) -> bool {
        if let Err(e) = cfg.save() {
            let cs = if self.first {
                cfg.language == "cs"
            } else {
                self.cs()
            };
            self.feedback = preference_error(cs, SAVE_ERROR, &e);
            return false;
        }
        self.feedback.clear();
        self.tray
            .labels(cfg.language == "cs", cfg.enabled && !cfg.drain);
        self.draft.enabled = cfg.enabled;
        self.draft.setup_pending = cfg.setup_pending;
        self.draft.setup_deferred = cfg.setup_deferred;
        self.draft.drain = cfg.drain;
        self.draft.performance = cfg.performance.clone();
        self.draft.ai = cfg.ai;
        self.draft.max_jobs = cfg.max_jobs;
        self.draft.language = cfg.language.clone();
        self.cfg = cfg.clone();
        let _ = self.worker.tx.send(Command::Apply(cfg));
        true
    }
    fn toggle(&mut self) {
        let mut cfg = self.cfg.clone();
        cfg.drain = cfg.enabled && !cfg.drain;
        cfg.enabled = true;
        self.save(cfg);
    }
    fn language(&mut self, choice: &str) {
        let mut cfg = self.cfg.clone();
        cfg.language = choice.into();
        if self.save(cfg) {
            self.first = false;
            self.feedback.clear();
        }
    }
    fn status_text(&self, s: &Status) -> &'static str {
        tr(
            self.cs(),
            if s.error.is_some()
                || s.missing_encoder
                || (s.inventory.is_none() && s.scan_error.is_some())
            {
                ("Encoder needs attention", "Kodér vyžaduje kontrolu")
            } else if s.scanning && s.inventory.is_none() {
                ("Testing available encoders", "Ověřuji dostupné kodéry")
            } else if s.waiting && s.traffic.jobs > 0 && s.report.paused {
                (
                    "Paused while you use this PC",
                    "Pozastaveno při práci na PC",
                )
            } else if s.waiting && s.traffic.jobs == 0 && !self.cfg.drain {
                ("Waiting for inactivity", "Čeká na nečinnost")
            } else if s.waiting && s.traffic.jobs > 0 {
                (
                    "Finishing active transfers",
                    "Dokončují se rozpracované převody",
                )
            } else if let Some((local, remote, count)) = s.admission.filter(|(l, r, _)| *l || *r) {
                match (count, local, remote) {
                    (0, _, _) => (
                        "Paused · safe to close",
                        "Pozastaveno · notebook můžeš vypnout",
                    ),
                    _ => (
                        "Finishing active transfers",
                        "Dokončují se rozpracované převody",
                    ),
                }
            } else if delayed(&s.traffic) {
                (
                    "Encoding · progress delayed",
                    "Kódování · průběh má zpoždění",
                )
            } else if s.traffic.jobs > 0 {
                ("Encoding video", "Probíhá kódování")
            } else if full(s, self.cfg.max_jobs) {
                ("All slots in use", "Všechna místa obsazena")
            } else if s.ready {
                ("Ready to encode", "Připraven ke kódování")
            } else {
                match s.mode {
                    Mode::Off => ("Encoding paused", "Kódování pozastaveno"),
                    Mode::NoTail => ("Waiting for Tailscale", "Čeká na Tailscale"),
                    Mode::Away => ("Waiting for the home network", "Čeká na domácí síť"),
                    Mode::NoLan => ("Waiting for a private network", "Čeká na privátní síť"),
                    Mode::Ready => ("Starting encoder", "Spouští se kodér"),
                }
            },
        )
    }
    fn encoder(&mut self, ui: &mut Ui, s: &Status) {
        let cs = self.cs();
        if self.cfg.setup_pending {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(
                    DIM,
                    tr(cs, ("Setup is unfinished.", "Nastavení není dokončené.")),
                );
                if ui
                    .link(tr(cs, ("Resume setup guide", "Pokračovat v průvodci")))
                    .clicked()
                {
                    self.page = Page::Setup;
                    self.feedback.clear();
                }
            });
        }
        heading(
            ui,
            tr(cs, ("Video encoding", "Kódování videí")),
            tr(
                cs,
                (
                    "Immich controls the resolution and bitrate. This PC decides when and where to encode.",
                    "Rozlišení a datový tok nastavuješ v Immichu. Tady volíš kodér a podmínky pro převod.",
                ),
            ),
        );
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                metric_icon(ui, MetricIcon::Encoder, if s.ready { GOOD } else { ACC });
                ui.label(RichText::new(self.status_text(s)).strong().size(20.));
            });
            if let Some(error) = &s.error {
                ui.label(error);
            }
            self.encoder_summary(ui, s);
            if s.trial_left > 0 {
                ui.colored_label(
                    GOOD,
                    format!(
                        "{}  {}:{:02}",
                        tr(cs, ("Temporary access", "Dočasný přístup")),
                        s.trial_left / 60,
                        s.trial_left % 60
                    ),
                );
            }
            ui.separator();
            let kind = if self.cfg.peer.is_empty() {
                "LAN"
            } else {
                "Tailscale"
            };
            let endpoint = s
                .address
                .map_or("—".into(), |a| format!("{a}:{}", self.cfg.port));
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(DIM, format!("{kind}  ·  {endpoint}"));
                if let Some(age) = s.traffic.contact_age_secs {
                    ui.colored_label(
                        DIM,
                        format!(
                            "{} {}",
                            tr(cs, ("Last contact", "Poslední spojení")),
                            ago(age, cs)
                        ),
                    );
                }
            });
            let online = contact_label(&s.traffic);
            let intake = if s.ready {
                ("Ready", "Připraven")
            } else if full(s, self.cfg.max_jobs) {
                ("At capacity", "Plně obsazeno")
            } else if s.waiting {
                ("Waiting for idle", "Čeká na nečinnost")
            } else if s.admission.is_some_and(|(l, r, _)| l || r)
                && !s.missing_encoder
                && s.error.is_none()
            {
                ("Paused", "Pozastaveno")
            } else {
                ("Unavailable", "Nedostupný")
            };
            let contact = |ui: &mut Ui| {
                metric(
                    ui,
                    MetricIcon::Link,
                    "Home Assistant",
                    tr(cs, online),
                    if s.traffic.connected { GOOD } else { DIM },
                )
            };
            let ready = |ui: &mut Ui| {
                metric(
                    ui,
                    MetricIcon::Encoder,
                    tr(cs, ("New jobs", "Nové úlohy")),
                    tr(cs, intake),
                    if s.ready { GOOD } else { ACC },
                )
            };
            let receive = |ui: &mut Ui| {
                metric(
                    ui,
                    MetricIcon::Receive,
                    tr(cs, ("Receiving", "Příjem")),
                    &rate(s.traffic.rx, cs),
                    GOOD,
                )
            };
            let send = |ui: &mut Ui| {
                metric(
                    ui,
                    MetricIcon::Send,
                    tr(cs, ("Sending", "Odesílání")),
                    &rate(s.traffic.tx, cs),
                    ACC,
                )
            };
            if ui.available_width() >= 555. {
                ui.columns(2, |cols| {
                    contact(&mut cols[0]);
                    ready(&mut cols[1]);
                    receive(&mut cols[0]);
                    send(&mut cols[1]);
                });
            } else {
                contact(ui);
                ready(ui);
                ui.horizontal_wrapped(|ui| {
                    receive(ui);
                    send(ui);
                });
            }
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                metric_icon(ui, MetricIcon::Video, ACC);
                ui.label(format!(
                    "{}  {}  /",
                    tr(cs, ("Active videos / limit", "Aktivní videa / limit")),
                    s.traffic.jobs
                ));
                let mut count = self.cfg.max_jobs;
                if ui
                    .add(egui::DragValue::new(&mut count).range(1..=8))
                    .changed()
                {
                    let mut cfg = self.cfg.clone();
                    cfg.max_jobs = count;
                    self.save(cfg);
                }
            });
            if action(
                ui,
                tr(
                    cs,
                    if self.cfg.enabled && !self.cfg.drain {
                        ("Finish jobs and pause", "Dokončit převody a pozastavit")
                    } else {
                        ("Enable encoding", "Povolit kódování")
                    },
                ),
            ) {
                self.toggle();
            }
            if s.admission.is_some_and(|(_, remote, _)| remote) {
                ui.colored_label(
                    DIM,
                    tr(
                        cs,
                        (
                            "New jobs are paused in the add-on under Offloading > Devices and pairing.",
                            "Příjem úloh je pozastavený v doplňku v části Offloading > Zařízení a párování.",
                        ),
                    ),
                );
            }
        });
        card(ui, |ui| video_activity(ui, cs, &s.traffic, &self.worker.tx));
        if ui
            .link(tr(
                cs,
                (
                    "Hardware & performance settings",
                    "Nastavení hardwaru a výkonu",
                ),
            ))
            .clicked()
        {
            self.page = Page::Settings;
            self.section = Section::Hardware;
            self.expanded[design::Group::Discovery as usize] = true;
            self.search.clear();
        }
    }
    fn pairing(&mut self, ui: &mut Ui, ctx: &egui::Context, s: &Status) {
        let cs = self.cs();
        heading(
            ui,
            tr(cs, ("Pairing", "Párování")),
            tr(
                cs,
                (
                    "Add this computer to Immich Expander on your Home Assistant.",
                    "Přidej tento počítač do Immich Expanderu v Home Assistantu.",
                ),
            ),
        );
        card(ui, |ui| {
            row(
                ui,
                tr(cs, ("Computer", "Počítač")),
                &std::env::var("COMPUTERNAME").unwrap_or_default(),
            );
            row(
                ui,
                tr(cs, ("Endpoint", "Adresa kodéru")),
                &s.address
                    .map_or("—".into(), |a| format!("{}:{}", a, self.cfg.port)),
            );
            let peer = if self.cfg.peer.is_empty() {
                &self.cfg.firewall_lan_peer
            } else {
                &self.cfg.peer
            };
            if !peer.is_empty() {
                row(
                    ui,
                    tr(cs, ("Allowed Home Assistant", "Povolený Home Assistant")),
                    peer,
                );
            }
            ui.separator();
            ui.label(tr(
                cs,
                (
                    "1. Copy the pairing code from this computer.",
                    "1. Zkopíruj párovací údaj tohoto počítače.",
                ),
            ));
            ui.label(tr(cs,("2. In the add-on, open Offloading > Devices and pairing > Pair computer. Name this PC and paste the code.","2. V doplňku otevři Offloading > Zařízení a párování > Spárovat počítač. Pojmenuj počítač a vlož údaj.")));
            ui.label(tr(
                cs,
                (
                    "3. Under Offloading > Encoding rules, assign this PC and save its priority.",
                    "3. V nabídce Offloading > Pravidla kódování přiřaď počítač a ulož jeho pořadí.",
                ),
            ));
            ui.colored_label(design::WARN, tr(cs, (
                "The code contains a secret. Paste it only into your own add-on, then remove it from clipboard history.",
                "Údaj obsahuje tajný klíč. Vlož ho jen do svého doplňku a potom ho odstraň z historie schránky."
            )));
            let usable = setup::pairing_address(&self.cfg, s);
            ui.add_enabled_ui(usable.is_some(), |ui| {
                if action(ui, tr(cs, ("Copy pairing code", "Kopírovat párovací údaj"))) {
                    if let Some(a) = usable {
                        ctx.copy_text(settings::pair_code(a, &self.cfg, &self.secret));
                        self.feedback =
                            tr(cs, ("Pairing code copied", "Párovací údaj zkopírován")).into();
                    }
                }
            });
            if usable.is_none() {
                ui.colored_label(
                    DIM,
                    tr(
                        cs,
                        (
                            "Waiting for the encoder port. Check Network and the Home Assistant address.",
                            "Čekám na otevření portu kodéru. V sekci Síť zkontroluj připojení a adresu Home Assistantu.",
                        ),
                    ),
                );
            }
        });
    }
    fn network(&mut self, ui: &mut Ui, s: &Status) {
        let cs = self.cs();
        heading(
            ui,
            tr(cs, ("Network", "Síť")),
            tr(
                cs,
                (
                    "Choose where this computer can accept encoding jobs.",
                    "Nastav, ve které síti může počítač přijímat videa ke zpracování.",
                ),
            ),
        );
        card(ui, |ui| {
            ui.label(
                RichText::new(tr(cs, ("Home network", "Domácí síť")))
                    .strong()
                    .size(18.),
            );
            ui.checkbox(
                &mut self.draft.home_only,
                tr(
                    cs,
                    ("Only allow encoding at home", "Povolit kódování jen doma"),
                ),
            );
            let title = s
                .nets
                .lans
                .iter()
                .find(|l| l.id.eq_ignore_ascii_case(&self.draft.network))
                .map(|l| l.name.as_str())
                .unwrap_or(if self.draft.network.is_empty() {
                    tr(cs, ("Select network", "Vyber síť"))
                } else {
                    tr(
                        cs,
                        ("Saved network (disconnected)", "Uložená síť (odpojena)"),
                    )
                });
            egui::ComboBox::from_id_salt("network")
                .width(ui.available_width().min(300.))
                .selected_text(title)
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut self.draft.network,
                        String::new(),
                        tr(cs, ("No selected profile", "Bez vybraného profilu")),
                    );
                    for l in &s.nets.lans {
                        ui.selectable_value(
                            &mut self.draft.network,
                            l.id.clone(),
                            format!("{} · {}", l.name, l.address),
                        );
                    }
                });
            ui.label(tr(cs, ("Home gateway MAC", "MAC domácí brány")));
            ui.text_edit_singleline(&mut self.draft.gateway);
            if let Some(mac) = s
                .nets
                .lans
                .iter()
                .find(|l| l.id.eq_ignore_ascii_case(&self.draft.network))
                .and_then(|l| l.gateway_mac.as_ref())
            {
                if ui
                    .small_button(format!(
                        "{}  {}",
                        tr(cs, ("Use gateway", "Použít bránu")),
                        mac
                    ))
                    .clicked()
                {
                    self.draft.gateway = mac.clone();
                }
            }
        });
        card(ui, |ui| {
            ui.label(
                RichText::new(tr(cs, ("Encoder connection", "Připojení kodéru")))
                    .strong()
                    .size(18.),
            );
            ui.label(tr(
                cs,
                (
                    "Home Assistant Tailscale IPv4 (leave empty for LAN)",
                    "Tailscale IPv4 Home Assistantu (pro LAN ponech prázdné)",
                ),
            ));
            ui.text_edit_singleline(&mut self.draft.peer);
            if self.draft.peer.trim().is_empty() {
                ui.label(tr(
                    cs,
                    (
                        "Home Assistant LAN IPv4 for incoming connections",
                        "LAN IPv4 Home Assistantu pro příchozí spojení",
                    ),
                ));
                ui.text_edit_singleline(&mut self.draft.firewall_lan_peer);
            }
            ui.label(tr(cs, ("Listening port", "Port kodéru")));
            ui.add(egui::TextEdit::singleline(&mut self.port).desired_width(90.));
            ui.colored_label(DIM,tr(cs,("After changing the endpoint, update this computer’s pairing code in Expander.","Po změně adresy nebo portu aktualizuj párovací údaj počítače v Expanderu.")));
            if action(
                ui,
                tr(cs, ("Save network settings", "Uložit nastavení sítě")),
            ) {
                let mut next = self.draft.clone();
                next.peer = next.peer.trim().into();
                next.firewall_lan_peer = next.firewall_lan_peer.trim().into();
                if !next.peer.is_empty() {
                    next.firewall_lan_peer.clear();
                }
                let gateway = next.gateway.trim();
                next.gateway = settings::mac(gateway).unwrap_or_else(|| gateway.into());
                next.port = self.port.trim().parse().unwrap_or(0);
                if let Err(message) = setup::validate_network(&next, s) {
                    self.feedback = tr(cs, message).into();
                } else if self.save(next.clone()) {
                    self.draft = next;
                    self.setup = setup::Wizard::new(&self.cfg);
                    self.feedback =
                        tr(cs, ("Network settings saved", "Nastavení sítě uloženo")).into();
                }
            }
        });
        self.firewall_panel(ui, s);
        if !self.cfg.home_only {
            return;
        }
        let active = s.trial_left > 0;
        if ui
            .add_enabled(
                self.cfg.enabled && !self.cfg.peer.is_empty() && s.nets.tail.is_some(),
                egui::Button::new(tr(
                    cs,
                    if active {
                        ("End temporary access", "Ukončit dočasný přístup")
                    } else {
                        (
                            "Allow paired Pi for 5 minutes",
                            "Povolit spárované Pi na 5 minut",
                        )
                    },
                )),
            )
            .clicked()
        {
            let _ = self.worker.tx.send(Command::Trial(!active));
        }
        ui.colored_label(DIM,tr(cs,("Temporary access works away from home for the configured Tailscale peer and expires automatically.","Dočasný přístup funguje i mimo domov pouze pro nastavený Home Assistant přes Tailscale a sám vyprší.")));
    }
    fn firewall_request(&mut self, ui: &Ui, target: FirewallEndpoint, action: FirewallAction) {
        self.firewall_busy = true;
        let tx = self.tx.clone();
        let ctx = ui.ctx().clone();
        let window = self.window;
        thread::spawn(move || {
            let result = firewall::apply(target, action).unwrap_or(FirewallState::Failed(-1));
            send_ui(&tx, &ctx, window, Event::Firewall(target, result));
        });
    }
    fn firewall_panel(&mut self, ui: &mut Ui, status: &Status) {
        let cs = self.cs();
        let peer = if self.cfg.peer.is_empty() {
            &self.cfg.firewall_lan_peer
        } else {
            &self.cfg.peer
        };
        let target = FirewallEndpoint {
            peer: peer.parse().ok(),
            local: status.address,
            port: self.cfg.port,
        };
        let state = self
            .firewall_result
            .filter(|(endpoint, _)| *endpoint == target)
            .map(|(_, value)| value);
        if state.is_none() && !self.firewall_busy {
            self.firewall_request(ui, target, FirewallAction::Read);
        }
        card(ui, |ui| {
            ui.label(
                RichText::new(tr(cs, ("Windows Firewall", "Windows Firewall")))
                    .strong()
                    .size(18.),
            );
            if let (Some(peer), Some(local)) = (target.peer, target.local) {
                ui.monospace(format!("{peer} -> {local}  ·  TCP {}", target.port));
            } else {
                ui.label(tr(cs,("Save the Home Assistant address and connect this computer to the network to open the port.","Pro otevření portu ulož adresu Home Assistantu a připoj počítač k síti.")));
            }
            ui.colored_label(DIM,tr(cs,("The rule applies to this app on private networks and stays in effect after restart. Windows asks for administrator approval when you change it.","Pravidlo platí pro tuto aplikaci na soukromých sítích a zůstane uložené po restartu. Změnu potvrdíš jako správce Windows.")));
            let message = match state {
                Some(FirewallState::Open) => (
                    "Access allowed for Home Assistant",
                    "Přístup pro Home Assistant je povolen",
                ),
                Some(FirewallState::Closed) => (
                    "Port blocked for this app",
                    "Port je pro tuto aplikaci zablokovaný",
                ),
                Some(FirewallState::Unmanaged) => (
                    "No rule managed by the client",
                    "Klient zatím nespravuje žádné pravidlo",
                ),
                Some(FirewallState::Different) => (
                    "Close the previous rule before opening the new endpoint.",
                    "Před otevřením nové adresy zavři původní pravidlo.",
                ),
                Some(FirewallState::Incomplete) => (
                    "Rule incomplete. Close it and open it again.",
                    "Pravidlo je neúplné. Zavři ho a znovu otevři.",
                ),
                Some(FirewallState::Failed(1223)) => (
                    "Administrator approval cancelled",
                    "Potvrzení správce bylo zrušeno",
                ),
                Some(FirewallState::Failed(_)) => (
                    "Windows could not complete the operation",
                    "Windows nemohl operaci dokončit",
                ),
                None => ("Reading firewall policy…", "Načítám stav firewallu…"),
            };
            ui.label(tr(cs, message));
            if let Some(FirewallState::Failed(code)) = state {
                ui.monospace(format!("Windows · {code}"));
            }
            ui.horizontal_wrapped(|ui| {
                let ready = !self.firewall_busy;
                let can_open = ready
                    && target.peer.is_some()
                    && target.local.is_some()
                    && !matches!(
                        state,
                        Some(
                            FirewallState::Open
                                | FirewallState::Different
                                | FirewallState::Incomplete
                        )
                    );
                if ui
                    .add_enabled(
                        can_open,
                        egui::Button::new(tr(
                            cs,
                            ("Open for Home Assistant", "Otevřít pro Home Assistant"),
                        )),
                    )
                    .clicked()
                {
                    self.firewall_request(ui, target, FirewallAction::Open);
                }
                if ui
                    .add_enabled(
                        ready && state != Some(FirewallState::Closed),
                        egui::Button::new(tr(cs, ("Close port", "Zavřít port"))),
                    )
                    .clicked()
                {
                    self.firewall_request(ui, target, FirewallAction::Close);
                }
                if ui
                    .add_enabled(
                        ready,
                        egui::Button::new(tr(cs, ("Refresh", "Obnovit stav"))),
                    )
                    .clicked()
                {
                    self.firewall_request(ui, target, FirewallAction::Read);
                }
                if self.firewall_busy {
                    ui.spinner();
                }
            });
        });
    }
    fn general(&mut self, ui: &mut Ui) {
        let cs = self.cs();
        card(ui, |ui| {
            ui.label(
                RichText::new(tr(cs, ("Language", "Jazyk")))
                    .strong()
                    .size(18.),
            );
            ui.horizontal(|ui| {
                if ui.selectable_label(!cs, "English").clicked() {
                    self.language("en");
                }
                if ui.selectable_label(cs, "Čeština").clicked() {
                    self.language("cs");
                }
            });
        });
        card(ui, |ui| {
            ui.label(
                RichText::new(tr(cs, ("Startup", "Spouštění")))
                    .strong()
                    .size(18.),
            );
            let Some(mut value) = self.auto else {
                ui.label(tr(cs, (
                    "Could not read the Windows startup setting. Check your account permissions.",
                    "Nastavení spouštění ve Windows se nepodařilo načíst. Zkontroluj oprávnění svého účtu.",
                )));
                if ui.button(tr(cs, ("Try again", "Zkusit znovu"))).clicked() {
                    self.auto = settings::autostart().ok();
                }
                return;
            };
            if ui
                .checkbox(
                    &mut value,
                    tr(
                        cs,
                        (
                            "Start in the notification area at Windows sign-in",
                            "Po přihlášení do Windows spustit v oznamovací oblasti",
                        ),
                    ),
                )
                .changed()
            {
                match std::env::current_exe().and_then(|exe| settings::set_autostart(value, &exe)) {
                    Ok(()) => {
                        self.auto = Some(value);
                        self.feedback.clear();
                    }
                    Err(e) => self.feedback = preference_error(cs, STARTUP_ERROR, &e),
                }
            }
            ui.colored_label(DIM,tr(cs,("Closing the window keeps the encoder in the notification area. To stop it, choose Quit from the tray menu.","Zavřením okna se kodér přesune do oznamovací oblasti. Úplně ho vypneš volbou Ukončit v nabídce u hodin.")));
        });
    }
}
#[derive(Clone, Copy)]
enum MetricIcon {
    Link,
    Encoder,
    Receive,
    Send,
    Video,
}
fn metric_icon(ui: &mut Ui, kind: MetricIcon, color: C) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(29., 29.), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, 6., color.gamma_multiply(0.13));
    let point = |x: f32, y: f32| r.min + egui::vec2(4. + x, 4. + y);
    let st = egui::Stroke::new(1.7_f32, color);
    let line =
        |a: (f32, f32), b: (f32, f32)| p.line_segment([point(a.0, a.1), point(b.0, b.1)], st);
    match kind {
        MetricIcon::Link => {
            p.rect_stroke(
                egui::Rect::from_two_pos(point(2., 3.), point(19., 15.)),
                2.,
                st,
                egui::StrokeKind::Inside,
            );
            line((10.5, 15.), (10.5, 18.));
            line((7., 18.), (14., 18.));
        }
        MetricIcon::Video => {
            p.rect_stroke(
                egui::Rect::from_two_pos(point(2., 5.), point(19., 16.)),
                2.,
                st,
                egui::StrokeKind::Inside,
            );
            for x in [6., 15.] {
                line((x, 5.), (x, 16.));
            }
            for y in [9., 12.] {
                line((2., y), (6., y));
                line((15., y), (19., y));
            }
        }
        MetricIcon::Encoder => {
            p.rect_stroke(
                egui::Rect::from_two_pos(point(3., 3.), point(18., 18.)),
                2.,
                st,
                egui::StrokeKind::Inside,
            );
            p.add(egui::Shape::convex_polygon(
                vec![point(8., 7.), point(8., 14.), point(14., 10.5)],
                color,
                egui::Stroke::NONE,
            ));
        }
        MetricIcon::Receive | MetricIcon::Send => {
            let down = matches!(kind, MetricIcon::Receive);
            let (tail, head) = if down { (3., 14.) } else { (15., 4.) };
            let bend = if down { head - 4. } else { head + 4. };
            line((10.5, tail), (10.5, head));
            line((6.5, bend), (10.5, head));
            line((14.5, bend), (10.5, head));
            line((4., 18.), (17., 18.));
        }
    }
}
fn metric(ui: &mut Ui, icon: MetricIcon, label: &str, value: &str, color: C) {
    ui.horizontal_wrapped(|ui| {
        metric_icon(ui, icon, color);
        ui.label(RichText::new(label).color(DIM));
        ui.label(RichText::new(value).strong());
    });
}
fn rate(bytes: u64, cs: bool) -> String {
    let (div, unit) = if bytes >= 1_048_576 {
        (1_048_576., "MiB/s")
    } else if bytes >= 1024 {
        (1024., "KiB/s")
    } else {
        return format!("{bytes} B/s");
    };
    let text = format!("{:.1} {unit}", bytes as f64 / div);
    if cs {
        text.replace('.', ",")
    } else {
        text
    }
}
fn heading(ui: &mut Ui, title: &str, desc: &str) {
    ui.label(RichText::new(title).size(22.).strong());
    ui.colored_label(DIM, desc);
    ui.add_space(9.);
}
fn card(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(BG)
        .corner_radius(16)
        .stroke(egui::Stroke::new(1_f32, EDGE))
        .inner_margin(17)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            body(ui);
        });
    ui.add_space(4.);
}
fn row(ui: &mut Ui, label: &str, value: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.add_sized(
            [145., 23.],
            egui::Label::new(RichText::new(label).color(DIM)),
        );
        ui.label(RichText::new(value).strong());
    });
}
fn video_time(value: f64) -> String {
    let seconds = value as u64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}
fn original_path(ui: &mut Ui, cs: bool, path: &crate::telemetry::OriginalPath) {
    let (label, value) = match (&path.windows_path, &path.source_path) {
        (Some(win), _) => (tr(cs, ("Original in Windows", "Originál ve Windows")), win),
        (_, Some(server)) => (tr(cs, ("Original in Immich", "Originál v Immichu")), server),
        _ => {
            ui.weak(tr(
                cs,
                (
                    "Original path unavailable",
                    "Cesta k originálu není dostupná",
                ),
            ));
            return;
        }
    };
    ui.horizontal_wrapped(|ui| {
        ui.weak(label);
        if ui
            .small_button(tr(cs, ("Copy path", "Kopírovat cestu")))
            .clicked()
        {
            ui.ctx().copy_text(value.clone());
        }
    });
    ui.add(
        egui::Label::new(RichText::new(value).monospace())
            .wrap()
            .selectable(true),
    );
}

fn full(s: &Status, max: usize) -> bool {
    !s.ready
        && !s.waiting
        && !s.missing_encoder
        && s.error.is_none()
        && s.admission
            .is_some_and(|(local, remote, count)| !local && !remote && count >= max)
}
fn delayed(traffic: &Sample) -> bool {
    traffic.jobs > 0
        && (traffic.activity_stale
            || traffic
                .activity
                .as_ref()
                .is_none_or(|a| a.videos.is_empty()))
}
fn ago(age: u64, cs: bool) -> String {
    let value = if age < 60 {
        format!("{age} s")
    } else {
        format!("{} min", age / 60)
    };
    if cs {
        format!("před {value}")
    } else {
        format!("{value} ago")
    }
}
fn video_activity(
    ui: &mut Ui,
    cs: bool,
    traffic: &Sample,
    commands: &std::sync::mpsc::Sender<Command>,
) {
    ui.label(
        RichText::new(tr(cs, ("Video progress", "Průběh převodu")))
            .strong()
            .size(19.),
    );
    let stale = traffic.activity_stale;
    if let Some(age) = traffic.activity_age_secs {
        let label = if stale {
            ("Last recorded progress", "Poslední známý průběh")
        } else {
            ("Updated", "Aktualizováno")
        };
        ui.colored_label(
            if stale { design::WARN } else { DIM },
            format!("{} {}", tr(cs, label), ago(age, cs)),
        );
    }
    if delayed(traffic) {
        ui.colored_label(
            design::WARN,
            tr(
                cs,
                (
                    "Encoding continues. Waiting for fresh progress from Home Assistant.",
                    "Kódování pokračuje. Čekám na aktuální průběh z Home Assistantu.",
                ),
            ),
        );
    }
    let Some(a) = traffic.activity.as_ref() else {
        if traffic.jobs > 0 {
            return;
        }
        ui.colored_label(
            DIM,
            tr(
                cs,
                (
                    "Waiting for a reading from Home Assistant.",
                    "Čeká na údaje z Home Assistantu.",
                ),
            ),
        );
        return;
    };
    if a.videos.is_empty() && traffic.jobs == 0 {
        ui.colored_label(
            DIM,
            tr(
                cs,
                (
                    "No video currently reporting progress.",
                    "Právě žádné video nehlásí průběh.",
                ),
            ),
        );
    }
    for video in &a.videos {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(&video.name).strong());
            if !stale && a.skip_protocol == 1 && video.can_skip {
                let label = if video.skipping {
                    tr(cs, ("Skipping…", "Přeskakuji…"))
                } else {
                    tr(cs, ("Skip video", "Přeskočit video"))
                };
                if ui
                    .add_enabled(!video.skipping, egui::Button::new(label))
                    .clicked()
                {
                    let _ = commands.send(Command::Skip(video.id.clone()));
                }
            }
        });
        original_path(ui, cs, &video.original);
        if let Some(total) = video.duration.filter(|x| *x > 0.) {
            let ratio = (video.position / total).clamp(0., 1.);
            ui.add(
                egui::ProgressBar::new(ratio as f32)
                    .fill(if stale { DIM } else { ACC })
                    .text(format!(
                        "{:.0} %   ·   {} / {}",
                        (ratio * 100.).floor(),
                        video_time(video.position),
                        video_time(total)
                    )),
            );
        } else {
            ui.label(format!(
                "{} · {}",
                video_time(video.position),
                tr(cs, ("Duration unknown", "Délka neznámá"))
            ));
        }
        if stale {
            continue;
        }
        let passed = video.elapsed.map_or_else(|| "—".into(), video_time);
        let left = video
            .eta
            .map_or_else(|| "—".into(), |v| video_time(v.ceil()));
        ui.label(format!(
            "{} {}   ·   {} {}",
            tr(cs, ("Elapsed", "Běží")),
            passed,
            tr(cs, ("Est. remaining", "Zbývá asi")),
            left
        ));
    }
    ui.separator();
    ui.label(
        RichText::new(tr(
            cs,
            ("Processing averages", "Průměrná rychlost zpracování"),
        ))
        .strong(),
    );
    egui::Grid::new("video-speed-windows")
        .spacing([18., 5.])
        .show(ui, |ui| {
            for title in [
                tr(cs, ("Window", "Období")),
                tr(cs, ("Videos/min", "Videa/min")),
                tr(cs, ("Realtime speed", "Rychlost vůči přehrávání")),
            ] {
                ui.colored_label(DIM, title);
            }
            ui.end_row();
            for m in [1, 5, 10, 30, 60] {
                ui.label(format!("{m} min"));
                let avg = a.averages.iter().find(|r| r.minutes == m);
                let number = |v: f64| {
                    let n = format!("{v:.2}");
                    if cs {
                        n.replace('.', ",")
                    } else {
                        n
                    }
                };
                ui.label(avg.map_or_else(|| "—".into(), |r| number(r.per_min)));
                ui.label(avg.map_or_else(|| "—".into(), |r| format!("{}×", number(r.realtime))));
                ui.end_row();
            }
        });
    if a.averages.is_empty() {
        ui.colored_label(
            DIM,
            tr(
                cs,
                (
                    "History starts with the first remote conversion.",
                    "Historie začíná prvním vzdáleným převodem.",
                ),
            ),
        );
    } else if a.coverage < 3600 {
        ui.colored_label(
            DIM,
            format!(
                "{} {}",
                tr(cs, ("Available history", "Dostupná historie")),
                video_time(a.coverage as f64)
            ),
        );
    }
    ui.separator();
    egui::CollapsingHeader::new(tr(cs, ("Conversion history", "Historie převodů"))).show(
        ui,
        |ui| {
            if a.history.is_empty() {
                ui.label(tr(
                    cs,
                    (
                        "No recorded conversions yet.",
                        "Zatím žádné zaznamenané převody.",
                    ),
                ));
            }
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs_f64();
            for row in &a.history {
                ui.label(RichText::new(&row.name).strong());
                original_path(ui, cs, &row.original);
                let age = ((now - row.ended).max(0.) / 60.) as u64;
                ui.label(format!(
                    "{} · {} · {} · {}",
                    row.engine,
                    reason(&row.result, cs),
                    video_time(row.elapsed),
                    if cs {
                        format!("před {age} min")
                    } else {
                        format!("{age} min ago")
                    }
                ));
                if let Some(src) = row.input_bytes {
                    let size = |n: u64| format!("{:.2} MiB", n as f64 / 1048576.);
                    if let Some(dst) = row.output_bytes.filter(|_| src > 0) {
                        ui.label(format!(
                            "{} -> {}   ·   {} {} ({:+.1} %)",
                            size(src),
                            size(dst),
                            size(src.abs_diff(dst)),
                            if dst <= src {
                                tr(cs, ("smaller", "méně"))
                            } else {
                                tr(cs, ("larger", "více"))
                            },
                            100. * (dst as f64 / src as f64 - 1.)
                        ));
                    } else {
                        ui.label(format!(
                            "{} {}",
                            tr(cs, ("Original", "Originál")),
                            size(src)
                        ));
                    }
                }
                for attempt in &row.attempts {
                    ui.colored_label(
                        DIM,
                        format!("{} · {}", attempt.name, reason(&attempt.reason, cs)),
                    );
                }
                ui.separator();
            }
        },
    );
}
fn reason(value: &str, cs: bool) -> &str {
    match value {
        "Done" => tr(cs, ("Completed", "Dokončeno")),
        "Skipped" => tr(cs, ("Skipped", "Přeskočeno")),
        "Offline" => tr(cs, ("Offline", "Nedostupný")),
        "Draining" => tr(cs, ("Finishing jobs, paused", "Pozastaven příjem")),
        "NotAccepting" => tr(cs, ("Encoder not accepting work", "Kodér nepřijímá úlohy")),
        "Disabled" => tr(cs, ("Offloading disabled", "Offloading vypnutý")),
        "LocalCodec" => tr(
            cs,
            ("Local codec or options", "Místní kodek nebo parametry"),
        ),
        "ConnectionLost" => tr(cs, ("Connection lost", "Ztráta spojení")),
        "Cancelled" => tr(cs, ("Cancelled", "Zrušeno")),
        _ => value,
    }
}
fn action(ui: &mut Ui, label: &str) -> bool {
    ui.add(
        egui::Button::new(RichText::new(label).color(BG).strong())
            .fill(ACC)
            .corner_radius(18)
            .min_size(egui::vec2(0., 36.)),
    )
    .clicked()
}
impl eframe::App for Desktop {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Open => {
                    self.hidden = false;
                    show(ctx)
                }
                Event::Toggle => self.toggle(),
                Event::Quit => {
                    self.quitting = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close)
                }
                Event::Gpu(ok) => {
                    self.gpu_busy = false;
                    self.gpu = Some(ok)
                }
                Event::Firewall(target, result) => {
                    self.firewall_busy = false;
                    self.firewall_result = Some((target, result));
                }
                Event::Trial(start) => {
                    let _ = self.worker.tx.send(Command::Trial(start));
                }
            }
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.hidden = true;
        }
        let cs = self.cs();
        let s = self.worker.state.lock().unwrap().clone();
        let old_page = self.page;
        if design::chrome(
            ctx,
            &mut self.page,
            &mut self.search,
            cs,
            self.first,
            &s,
            self.cfg.max_jobs,
        ) {
            self.section = Section::All;
        }
        if old_page != self.page {
            self.feedback.clear();
            if self.page != Page::Settings {
                self.search.clear();
            }
        }
        let inset = if ctx.screen_rect().width() < 760. {
            12
        } else {
            22
        };
        if !self.feedback.is_empty() {
            egui::TopBottomPanel::bottom("desktop-feedback")
                .frame(egui::Frame::new().fill(PANEL).inner_margin(12))
                .show(ctx, |ui| {
                    ui.add(egui::Label::new(RichText::new(&self.feedback).color(ACC)).wrap());
                });
        }
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(BG)
                    .inner_margin(egui::Margin::symmetric(inset, 18)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt((
                        self.page as u8,
                        self.section as u8,
                        self.setup.step as u8,
                        self.search.is_empty(),
                    ))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if self.first {
                            heading(ui, "Choose your language", "Vyber si jazyk rozhraní.");
                            ui.horizontal(|ui| {
                                if action(ui, "English") {
                                    self.language("en");
                                }
                                if ui.button("Čeština").clicked() {
                                    self.language("cs");
                                }
                            });
                        } else {
                            match self.page {
                                Page::Help => self.help(ui, &s),
                                Page::Setup => self.setup_guide(ui, &s),
                                Page::Encoder => self.encoder(ui, &s),
                                Page::Ai => self.ai(ui, &s),
                                Page::Pairing => self.pairing(ui, ctx, &s),
                                Page::Network => self.network(ui, &s),
                                Page::Settings => self.preferences(ui, &s),
                            }
                        }
                    });
            });
        // eframe shows its root window after the very first paint, even for a tray launch.
        if std::mem::take(&mut self.startup_frame) && self.hidden {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        if !self.hidden {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }
}
impl Drop for Desktop {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preference_errors_are_actionable_and_do_not_echo_private_details() {
        let denied = std::io::Error::from_raw_os_error(5);
        for cs in [false, true] {
            for action in [SAVE_ERROR, STARTUP_ERROR] {
                let message = preference_error(cs, action, &denied);
                assert!(message.starts_with(tr(cs, action)));
                assert!(message.contains(if cs { "oprávnění" } else { "permissions" }));
                assert!(message.ends_with("(Windows 5)"));
                let error = std::io::Error::other("private details");
                assert!(!preference_error(cs, action, &error).contains("private details"));
            }
        }
    }

    #[test]
    fn tray_and_disconnection_follow_the_selected_language() {
        let mut sample = Sample::default();
        for cs in [true, false, true] {
            let [open, pause, quit] = tray_labels(cs, true);
            assert!(open.starts_with(if cs { "Otevřít" } else { "Open" }));
            assert_eq!(quit, if cs { "Ukončit" } else { "Quit" });
            assert_ne!(pause, tray_labels(cs, false)[1]);
            sample.connected = false;
            sample.jobs = 0;
            assert_eq!(
                tr(cs, contact_label(&sample)),
                if cs {
                    "Bez aktuálního spojení"
                } else {
                    "No recent contact"
                }
            );
            sample.jobs = 1;
            assert_eq!(
                tr(cs, contact_label(&sample)),
                if cs {
                    "Údaje mají zpoždění"
                } else {
                    "Updates delayed"
                }
            );
            sample.connected = true;
            assert_eq!(
                tr(cs, contact_label(&sample)),
                if cs { "Připojeno" } else { "Connected" }
            );
        }
    }
}
