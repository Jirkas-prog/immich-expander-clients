use super::*;
use crate::{
    network::{self, Networks, Route},
    settings::is_tail,
};
use std::net::Ipv4Addr;

// Only offer credentials or a successful handshake for the currently saved route.
// The worker can still report the previous listener for a frame after Apply.
pub(super) fn pairing_address(cfg: &Settings, status: &Status) -> Option<Ipv4Addr> {
    let active = status.listener?;
    let enabled;
    let cfg = if cfg.enabled {
        cfg
    } else {
        enabled = Settings {
            enabled: true,
            ..cfg.clone()
        };
        &enabled
    };
    let expected = network::decide(cfg, &status.nets, status.trial_left > 0).1?;
    (active == expected).then_some(active.address)
}

pub(super) fn busy(status: &Status) -> bool {
    status.traffic.jobs > 0 || status.admission.is_some_and(|(_, _, n)| n > 0)
}

// Keep older LAN configurations readable, but never let a cleared peer field
// silently expand a newly saved rule from one host to the entire subnet.
pub(super) fn validate_network(next: &Settings, status: &Status) -> Result<(), Pair> {
    if busy(status) {
        return Err((
            "Finish active transfers before changing the network. In Encoder, choose Finish jobs and pause.",
            "Před změnou sítě nech dokončit aktivní přenosy. V Kodéru zvol Dokončit převody a pozastavit.",
        ));
    }
    if !next.valid() {
        return Err((
            "Check the Home Assistant addresses, gateway MAC and port (1024–65535).",
            "Zkontroluj adresy Home Assistantu, MAC brány a port (1024–65535).",
        ));
    }
    let host = if next.peer.is_empty() {
        &next.firewall_lan_peer
    } else {
        &next.peer
    };
    let address = host.parse::<Ipv4Addr>().map_err(|_| (
        "Enter the LAN or Tailscale IPv4 address of Home Assistant to restrict incoming connections.",
        "Pro omezení příchozích spojení zadej LAN nebo Tailscale IPv4 adresu Home Assistantu.",
    ))?;
    if status.nets.tail == Some(address)
        || status.nets.lans.iter().any(|net| net.address == address)
    {
        return Err((
            "This is the address of this PC. Enter the Home Assistant address.",
            "Tohle je adresa tohoto počítače. Zadej adresu Home Assistantu.",
        ));
    }
    if next.home_only && next.network.is_empty() && next.gateway.is_empty() {
        return Err((
            "Choose a trusted home network or enter your home gateway MAC.",
            "Vyber důvěryhodnou domácí síť nebo vyplň MAC domácí brány.",
        ));
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Step {
    Hardware,
    Network,
    Connect,
}

pub(super) struct Wizard {
    pub(super) step: Step,
    host: String,
    network: String,
    home_only: bool,
}
impl Wizard {
    pub(super) fn new(cfg: &Settings) -> Self {
        Self {
            step: if cfg.setup_pending
                && !cfg.language.is_empty()
                && (!cfg.peer.is_empty() || !cfg.firewall_lan_peer.is_empty())
            {
                Step::Connect
            } else {
                Step::Hardware
            },
            host: if cfg.peer.is_empty() {
                cfg.firewall_lan_peer.clone()
            } else {
                cfg.peer.clone()
            },
            network: cfg.network.clone(),
            home_only: cfg.home_only,
        }
    }

    fn configure(&self, cfg: &Settings, nets: &Networks) -> Result<Settings, Pair> {
        let host = self
            .host
            .trim()
            .parse::<Ipv4Addr>()
            .ok()
            .filter(|a| a.is_private() || is_tail(*a))
            .ok_or((
                "Enter the private LAN or Tailscale IPv4 address of Home Assistant.",
                "Zadej místní nebo Tailscale IPv4 adresu Home Assistantu.",
            ))?;
        let tail = is_tail(host);
        if nets.lans.iter().any(|l| l.address == host) || nets.tail == Some(host) {
            return Err((
                "Use the address of Home Assistant, not this PC.",
                "Zadej adresu Home Assistantu místo adresy tohoto PC.",
            ));
        }
        let mut next = cfg.clone();
        next.peer = if tail {
            host.to_string()
        } else {
            String::new()
        };
        next.firewall_lan_peer = if tail {
            String::new()
        } else {
            host.to_string()
        };
        next.home_only = !tail || self.home_only;
        if tail && nets.tail.is_none() {
            return Err((
                "Connect this PC to Tailscale first.",
                "Nejprve připoj tento počítač k Tailscale.",
            ));
        }
        if next.home_only {
            let lan = nets
                .lans
                .iter()
                .find(|l| l.id.eq_ignore_ascii_case(&self.network))
                .ok_or((
                    "Select the connected network you trust.",
                    "Vyber připojenou síť, které důvěřuješ.",
                ))?;
            let scope = Route {
                address: lan.address,
                port: next.port,
                peer: None,
                prefix: lan.prefix,
            };
            if !tail && !scope.accepts(host) {
                return Err(("Choose the network that contains Home Assistant, or use its Tailscale address.","Vyber síť, na které je Home Assistant, nebo použij jeho adresu Tailscale."));
            }
            if next.network != lan.id {
                next.gateway.clear();
            }
            next.network = lan.id.clone();
        }
        if network::decide(
            &Settings {
                enabled: true,
                ..next.clone()
            },
            nets,
            false,
        )
        .1
        .is_none()
        {
            return Err((
                "No matching local address. Check the network.",
                "Chybí místní adresa. Zkontroluj síť.",
            ));
        }
        Ok(next)
    }
}

impl Desktop {
    pub(super) fn setup_guide(&mut self, ui: &mut Ui, s: &Status) {
        let cs = self.cs();
        ui.horizontal_wrapped(|ui| {
            for (step, words) in [
                (Step::Hardware, ("1   Hardware", "1   Hardware")),
                (Step::Network, ("2   Network", "2   Síť")),
                (Step::Connect, ("3   Pairing", "3   Párování")),
            ] {
                let active = self.setup.step == step;
                ui.label(
                    RichText::new(tr(cs, words))
                        .color(if active { ACC } else { DIM })
                        .size(if active { 17. } else { 14. })
                        .strong(),
                );
                if step != Step::Connect {
                    ui.colored_label(EDGE, "/");
                }
            }
            if ui.link(tr(cs, ("Help", "Nápověda"))).clicked() {
                self.page = Page::Help;
                self.feedback.clear();
            }
            if ui
                .button(tr(cs, ("Set up later", "Nastavit později")))
                .clicked()
            {
                let mut next = self.cfg.clone();
                next.setup_deferred = next.setup_pending;
                if next == self.cfg || self.save(next) {
                    self.page = Page::Encoder;
                    self.feedback.clear();
                }
            }
        });
        if self.page != Page::Setup {
            return;
        }
        ui.add_space(8.);
        match self.setup.step {
            Step::Hardware => {
                heading(ui,tr(cs,("Set up this computer","Nastavení tohoto počítače")),
                    tr(cs,("You need Immich Expander in Home Assistant. This PC supplies processing power and keeps its own settings.","V Home Assistantu potřebuješ doplněk Immich Expander. Tento počítač poskytne výkon a bude mít vlastní nastavení.")));
                card(ui, |ui| {
                    if let Some(err) = &s.scan_error {
                        ui.colored_label(ACC, err);
                    }
                    if s.scanning {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(tr(
                                cs,
                                (
                                    "Encoding short test clips…",
                                    "Zkouším převést krátká testovací videa…",
                                ),
                            ));
                        });
                    }
                    let Some(inv) = &s.inventory else {
                        if !s.scanning
                            && ui.button(tr(cs, ("Scan again", "Zkusit znovu"))).clicked()
                        {
                            let _ = self.worker.tx.send(Command::Scan);
                        }
                        return;
                    };
                    for cpu in &inv.cpus {
                        ui.label(RichText::new(&cpu.name).size(17.).strong());
                    }
                    for dev in &inv.devices {
                        ui.horizontal_wrapped(|ui| {
                            ui.colored_label(
                                if dev.h264 { GOOD } else { DIM },
                                if dev.h264 {
                                    "H.264   OK"
                                } else {
                                    "H.264   —"
                                },
                            );
                            ui.label(&dev.name);
                        });
                    }
                    ui.separator();
                    let mut cfg = self.cfg.clone();
                    performance::choose(
                        ui,
                        cs,
                        inv,
                        Codec::H264,
                        &mut cfg.performance.encoders[0],
                        false,
                    );
                    ui.colored_label(DIM,tr(cs,("Auto chooses a tested hardware encoder or the CPU. You can change this later in Settings.","Automatika vybere ověřený grafický kodér nebo procesor. Volbu můžeš kdykoliv změnit v Nastavení.")));
                    ui.horizontal_wrapped(|ui| {
                        ui.label(tr(
                            cs,
                            ("Maximum simultaneous videos", "Maximum souběžných videí"),
                        ));
                        ui.add(egui::DragValue::new(&mut cfg.max_jobs).range(1..=8));
                    });
                    if cfg != self.cfg {
                        self.save(cfg);
                    }
                    if routing::resolve(inv, Codec::H264, &self.cfg.performance.encoders[0])
                        .is_none()
                    {
                        ui.colored_label(
                            ACC,
                            tr(
                                cs,
                                (
                                    "No usable H.264 encoder selected. See Settings > Hardware.",
                                    "Vyber funkční kodér H.264 v Nastavení > Hardware.",
                                ),
                            ),
                        );
                    } else if action(ui, tr(cs, ("Choose network", "Vybrat síť"))) {
                        self.setup.step = Step::Network;
                        self.feedback.clear();
                    }
                });
            }
            Step::Network => {
                heading(ui,tr(cs,("Connect to Home Assistant","Připojení k Home Assistantu")),
                    tr(cs,("Use your local network or a private Tailscale connection. No public port forwarding is needed.","Použij domácí síť nebo privátní připojení Tailscale. Port na routeru otevírat nemusíš.")));
                card(ui, |ui| {
                    ui.label(tr(
                        cs,
                        (
                            "Home Assistant IPv4 address without a port",
                            "IPv4 adresa Home Assistantu bez portu",
                        ),
                    ));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.setup.host)
                            .hint_text("10.0.0.10")
                            .desired_width(255.),
                    );
                    let tail = self
                        .setup
                        .host
                        .trim()
                        .parse::<Ipv4Addr>()
                        .is_ok_and(is_tail);
                    if tail {
                        ui.checkbox(
                            &mut self.setup.home_only,
                            tr(
                                cs,
                                (
                                    "Only while on the selected home network",
                                    "Pouze při připojení k vybrané domácí síti",
                                ),
                            ),
                        );
                    }
                    if !tail || self.setup.home_only {
                        ui.separator();
                        ui.label(tr(
                            cs,
                            (
                                "Select your trusted home network",
                                "Vyber důvěryhodnou domácí síť",
                            ),
                        ));
                        for net in &s.nets.lans {
                            ui.radio_value(
                                &mut self.setup.network,
                                net.id.clone(),
                                format!("{}  ·  {}", net.name, net.address),
                            );
                        }
                        if s.nets.lans.is_empty() {
                            ui.colored_label(
                                DIM,
                                tr(
                                    cs,
                                    (
                                        "Connect to a private Wi-Fi or Ethernet network.",
                                        "Připoj se k místní Wi-Fi nebo Ethernetu.",
                                    ),
                                ),
                            );
                        }
                    }
                    ui.separator();
                    let plan = self.setup.configure(&self.cfg, &s.nets);
                    match &plan {
                        Ok(next) => {
                            ui.colored_label(
                                GOOD,
                                format!(
                                    "{}   ·   TCP {}",
                                    if tail { "Tailscale" } else { "LAN" },
                                    next.port
                                ),
                            );
                        }
                        Err(message) => {
                            ui.colored_label(DIM, tr(cs, *message));
                        }
                    }
                    let busy = busy(s);
                    if busy {
                        ui.colored_label(
                            ACC,
                            tr(
                                cs,
                                (
                                    "Wait for active transfers to finish before changing networks.",
                                    "Před změnou sítě nech dokončit běžící přenosy.",
                                ),
                            ),
                        );
                    }
                    ui.horizontal_wrapped(|ui| {
                        if ui.button(tr(cs, ("Back", "Zpět"))).clicked() {
                            self.setup.step = Step::Hardware;
                        }
                        if let Ok(next) = plan {
                            if !busy
                                && action(ui, tr(cs, ("Save and pair", "Uložit a spárovat")))
                                && self.save(next.clone())
                            {
                                self.draft = next;
                                self.port = self.cfg.port.to_string();
                                self.setup.step = Step::Connect;
                                self.feedback.clear();
                            }
                        }
                    });
                });
            }
            Step::Connect => {
                if let Some(e) = &s.error {
                    ui.colored_label(ACC, e);
                }
                if s.traffic.connected && pairing_address(&self.cfg, s).is_some() {
                    card(ui, |ui| {
                        ui.colored_label(
                            GOOD,
                            RichText::new(tr(
                                cs,
                                (
                                    "Home Assistant verified",
                                    "Spojení s Home Assistantem ověřeno",
                                ),
                            ))
                            .size(19.)
                            .strong(),
                        );
                        ui.label(tr(cs,("Assign this PC under Offloading > Encoding rules, then test a video under Devices and pairing.","V nabídce Offloading > Pravidla kódování přiřaď počítač a v sekci Zařízení a párování vyzkoušej převod videa.")));
                        if action(ui, tr(cs, ("Finish setup", "Dokončit průvodce"))) {
                            let mut next = self.cfg.clone();
                            next.setup_pending = false;
                            next.setup_deferred = false;
                            if self.save(next) {
                                self.page = Page::Encoder;
                                self.feedback.clear();
                            }
                        }
                    });
                } else {
                    ui.colored_label(DIM,tr(cs,("Waiting for verified contact from the add-on. Share the pairing code only with your own Home Assistant.","Čekám na ověřené spojení s doplňkem. Párovací údaj vlož pouze do vlastního Home Assistantu.")));
                }
                if ui
                    .link(tr(cs, ("Back to network selection", "Zpět na výběr sítě")))
                    .clicked()
                {
                    self.setup.step = Step::Network;
                }
                let ctx = ui.ctx().clone();
                self.pairing(ui, &ctx, s);
                self.firewall_panel(ui, s);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::Lan;
    #[test]
    fn setup_and_validation_follow_the_selected_language() {
        for language in ["cs", "en"] {
            let cfg = Settings {
                language: language.into(),
                ..Settings::default()
            };
            let guide = Wizard::new(&cfg);
            assert!(guide.step == Step::Hardware);
            let error = guide.configure(&cfg, &Networks::default()).unwrap_err();
            let cs = language == "cs";
            let message = tr(cs, error);
            assert!(message.contains(if cs { "Zadej" } else { "Enter" }));
            assert!(message.contains("Home Assistant"));
        }
    }
    #[test]
    fn manual_network_changes_cannot_drop_the_peer_or_interrupt_transfers() {
        let mut cfg = Settings {
            network: "private".into(),
            ..Settings::default()
        };
        let mut status = Status::default();
        assert!(validate_network(&cfg, &status).is_err());
        cfg.firewall_lan_peer = "10.1.1.1".into();
        assert!(validate_network(&cfg, &status).is_ok());
        cfg.network.clear();
        assert!(validate_network(&cfg, &status).is_err());
        cfg.gateway = "01:02:03:04:05:06".into();
        status.admission = Some((false, false, 1));
        assert!(validate_network(&cfg, &status).is_err());
        status.admission = None;
        cfg.peer = "100.72.0.10".into();
        status.nets.tail = cfg.peer.parse().ok();
        assert!(validate_network(&cfg, &status).is_err());
        cfg.peer = "100.72.0.11".into();
        assert!(validate_network(&cfg, &status).is_ok());
    }
    #[test]
    fn interrupted_setup_returns_to_pairing_without_resetting_preferences() {
        let mut cfg = Settings {
            setup_deferred: true,
            language: "cs".into(),
            peer: "100.72.0.10".into(),
            max_jobs: 4,
            ..Settings::default()
        };
        assert!(Wizard::new(&cfg).step == Step::Connect);
        cfg.setup_pending = false;
        assert!(Wizard::new(&cfg).step == Step::Hardware);
        assert_eq!(cfg.max_jobs, 4);
    }

    #[test]
    fn pairing_waits_for_current_peer_and_port_and_respects_active_jobs() {
        let mut cfg = Settings {
            peer: "100.72.0.10".into(),
            home_only: false,
            ..Settings::default()
        };
        let mut status = Status::default();
        status.nets.tail = Some("100.72.0.20".parse().unwrap());
        assert!(pairing_address(&cfg, &status).is_none());
        status.listener = network::decide(&cfg, &status.nets, false).1;
        assert_eq!(pairing_address(&cfg, &status), status.nets.tail);
        cfg.enabled = false;
        assert_eq!(pairing_address(&cfg, &status), status.nets.tail);
        cfg.port += 1;
        assert!(pairing_address(&cfg, &status).is_none());
        cfg.port -= 1;
        cfg.peer = "100.72.0.11".into();
        assert!(pairing_address(&cfg, &status).is_none());
        assert!(!busy(&status));
        status.traffic.jobs = 1;
        assert!(busy(&status));
        status.traffic.jobs = 0;
        status.admission = Some((true, false, 1));
        assert!(busy(&status));
    }
    #[test]
    fn setup_checks_network_peer_and_tail_scope() {
        let cfg = Settings::default();
        let mut guide = Wizard::new(&cfg);
        let mut nets = Networks {
            lans: vec![Lan {
                id: "test".into(),
                address: "10.1.1.2".parse().unwrap(),
                prefix: 24,
                name: "LAN".into(),
                gateway_mac: None,
            }],
            tail: None,
        };
        guide.host = "10.1.1.1".into();
        assert!(guide.configure(&cfg, &nets).is_err());
        guide.network = "test".into();
        let lan = guide.configure(&cfg, &nets).unwrap();
        assert_eq!(lan.firewall_lan_peer, "10.1.1.1");
        assert!(lan.home_only && lan.peer.is_empty());
        for value in ["10.1.1.2", "10.2.1.1", "1.1.1.1", "host:8123", "100.65.1.2"] {
            guide.host = value.into();
            assert!(guide.configure(&cfg, &nets).is_err());
        }
        guide.home_only = false;
        nets.tail = Some("100.65.1.1".parse().unwrap());
        let vpn = guide.configure(&cfg, &nets).unwrap();
        assert_eq!(vpn.peer, "100.65.1.2");
        assert!(vpn.firewall_lan_peer.is_empty());
        assert!(!vpn.home_only);
    }
}
