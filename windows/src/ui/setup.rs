use super::*;
use crate::{
    network::{self, Networks, Route},
    settings::is_tail,
};
use std::net::Ipv4Addr;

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
        });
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
                                    "H.264   ✓"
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
                                    "No usable H.264 encoder selected. See Settings → Hardware.",
                                    "Vyber funkční kodér H.264 v Nastavení → Hardware.",
                                ),
                            ),
                        );
                    } else if action(ui, tr(cs, ("Choose network", "Vybrat síť"))) {
                        self.setup = Wizard::new(&self.cfg);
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
                    let busy = s.admission.is_some_and(|(_, _, n)| n > 0);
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
                if s.traffic.connected {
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
                        ui.label(tr(cs,("Assign this PC under Offloading → Video encoding, then run Test video under Pairing.","V sekci Offloading → Kódování videí přiřaď tento počítač a v Párování spusť Otestovat video.")));
                        if action(ui, tr(cs, ("Finish setup", "Dokončit průvodce"))) {
                            let mut next = self.cfg.clone();
                            next.setup_pending = false;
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
