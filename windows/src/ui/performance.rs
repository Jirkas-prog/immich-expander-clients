use super::*;
use crate::{
    hardware::{Device, Inventory},
    settings::Performance,
};

const WARN: C = C::from_rgb(255, 196, 135);

fn title(ui: &mut Ui, label: &str) {
    ui.label(RichText::new(label).strong().size(18.));
}
fn hint(ui: &mut Ui, label: &str) {
    ui.colored_label(DIM, label);
}
fn name(d: &Device) -> String {
    match d.backend.as_str() {
        "cpu" => "CPU".into(),
        "unknown" => d.name.clone(),
        _ => format!("{} · {}", d.name, d.backend.to_uppercase()),
    }
}
pub(super) fn choose(
    ui: &mut Ui,
    cs: bool,
    inv: &Inventory,
    codec: Codec,
    selected: &mut String,
    extra: bool,
) {
    let label = if extra {
        tr(cs, ("Parallel H.264", "Další H.264"))
    } else {
        codec.label()
    };
    let default = if extra {
        tr(cs, ("Same as primary", "Stejně jako první převod")).to_owned()
    } else {
        routing::resolve(inv, codec, "")
            .map(|d| format!("Auto · {}", name(d)))
            .unwrap_or_else(|| tr(cs, ("No encoder available", "Žádný dostupný kodér")).into())
    };
    let text = if selected.is_empty() {
        default.clone()
    } else {
        routing::resolve(inv, codec, selected)
            .map(name)
            .unwrap_or_else(|| {
                tr(
                    cs,
                    ("Unavailable · choose again", "Nedostupný · vyber jiný"),
                )
                .into()
            })
    };
    ui.horizontal_wrapped(|ui| {
        ui.add_sized([108., 28.], egui::Label::new(RichText::new(label).strong()));
        egui::ComboBox::from_id_salt(("codec", codec as u8, extra))
            .width((ui.available_width() - 10.).max(210.))
            .selected_text(text)
            .show_ui(ui, |ui| {
                ui.selectable_value(selected, String::new(), default);
                for dev in &inv.devices {
                    if codec.supports(dev) {
                        ui.selectable_value(selected, dev.id.clone(), name(dev));
                    }
                }
            });
    });
}

fn idle_status(ui: &mut Ui, cs: bool, s: &Status, seconds: u32) {
    let left = seconds.saturating_sub(s.report.idle_seconds);
    if left > 0 {
        ui.colored_label(
            ACC,
            format!(
                "{}  {} s",
                tr(cs, ("Ready after another", "Do spuštění zbývá")),
                left
            ),
        );
    } else {
        ui.colored_label(
            GOOD,
            tr(cs, ("Idle threshold reached", "Doba nečinnosti splněna")),
        );
    }
}

impl Desktop {
    pub(super) fn encoder_summary(&self, ui: &mut Ui, s: &Status) {
        let cs = self.cs();
        let perf = &self.cfg.performance;
        if let Some(err) = &s.scan_error {
            ui.colored_label(WARN, err);
        }
        if s.missing_encoder {
            ui.colored_label(
                WARN,
                tr(
                    cs,
                    (
                        "Choose an available H.264 encoder in Settings → Hardware.",
                        "V Nastavení → Hardware vyber dostupný kodér H.264.",
                    ),
                ),
            );
        } else if let Some(inv) = &s.inventory {
            if let Some(dev) = routing::resolve(inv, Codec::H264, &perf.encoders[0]) {
                let mut device = name(dev);
                if let Some(extra) = (!perf.extra_h264.is_empty())
                    .then(|| routing::resolve(inv, Codec::H264, &perf.extra_h264))
                    .flatten()
                {
                    device.push_str(&format!("  +  {}", name(extra)));
                }
                hint(ui, &format!("H.264   ·   {device}"));
            }
        }
        if s.waiting && !self.cfg.drain {
            idle_status(ui, cs, s, perf.limits.idle_seconds);
        }
    }

    pub(super) fn preferences(&mut self, ui: &mut Ui, s: &Status) {
        let cs = self.cs();
        ui.horizontal_wrapped(|ui| {
            for (section, words) in [
                (Section::Hardware, ("Hardware", "Hardware")),
                (Section::Limits, ("Performance & idle", "Výkon a nečinnost")),
                (Section::General, ("General", "Obecné")),
            ] {
                let active = self.section == section;
                let label = RichText::new(tr(cs, words)).size(15.);
                if ui
                    .selectable_label(
                        active,
                        if active {
                            label.strong().color(ACC)
                        } else {
                            label.color(DIM)
                        },
                    )
                    .clicked()
                {
                    self.section = section;
                    self.feedback.clear();
                }
            }
        });
        ui.add_space(3.);
        let mut perf = self.cfg.performance.clone();
        match self.section {
            Section::General => self.general(ui),
            Section::Hardware => self.hardware(ui, s, &mut perf),
            Section::Limits => self.limits(ui, s, &mut perf),
        }
        if perf != self.cfg.performance {
            let mut cfg = self.cfg.clone();
            cfg.performance = perf;
            if self.save(cfg) {
                self.feedback.clear();
                self.gpu = None;
            }
        }
    }

    fn hardware(&mut self, ui: &mut Ui, s: &Status, perf: &mut Performance) {
        let cs = self.cs();
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                metric_icon(ui, MetricIcon::Encoder, ACC);
                title(ui, tr(cs, ("Available encoders", "Dostupné kodéry")));
                if s.scanning {
                    ui.spinner();
                    hint(ui, tr(cs, ("Testing codecs…", "Ověřuji kodeky…")));
                } else if ui
                    .add_enabled(
                        !self.gpu_busy,
                        egui::Button::new(tr(cs, ("Scan again", "Znovu vyhledat"))),
                    )
                    .clicked()
                {
                    self.gpu = None;
                    let _ = self.worker.tx.send(Command::Scan);
                }
            });
            if let Some(error) = &s.scan_error {
                ui.colored_label(WARN, error);
            }
            let Some(inv) = s.inventory.as_deref() else {
                return;
            };
            for cpu in &inv.cpus {
                hint(
                    ui,
                    &format!(
                        "{}  ·  {} {}  /  {} {}",
                        cpu.name,
                        cpu.cores,
                        tr(cs, ("cores", "jader")),
                        cpu.threads,
                        tr(cs, ("threads", "vláken"))
                    ),
                );
            }
            ui.separator();
            for device in &inv.devices {
                ui.horizontal_wrapped(|ui| {
                    let width = (ui.available_width() - 224.).max(145.);
                    ui.add_sized(
                        [width, 25.],
                        egui::Label::new(RichText::new(name(device)).strong())
                            .wrap()
                            .halign(egui::Align::Min),
                    );
                    for codec in Codec::ALL {
                        let ok = codec.supports(device);
                        let color = if ok { GOOD } else { DIM };
                        let (rect, res) =
                            ui.allocate_exact_size(egui::vec2(61., 24.), egui::Sense::hover());
                        ui.painter().rect_filled(
                            rect,
                            4.,
                            color.gamma_multiply(if ok { 0.14 } else { 0.06 }),
                        );
                        let text = if ok { codec.label() } else { "—" };
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            text,
                            egui::FontId::proportional(13.),
                            color,
                        );
                        res.on_hover_text(format!(
                            "{} · {}",
                            codec.label(),
                            tr(
                                cs,
                                if ok {
                                    ("Test encode passed", "Zkušební převod prošel")
                                } else {
                                    ("Unavailable", "Nedostupný")
                                }
                            )
                        ));
                    }
                });
            }
        });
        let Some(inv) = &s.inventory else {
            return;
        };
        card(ui, |ui| {
            title(
                ui,
                tr(
                    cs,
                    ("Encoder by output format", "Kodér podle výstupního formátu"),
                ),
            );
            hint(ui,tr(cs,("The Immich tunnel requests H.264. Changes are saved for the next video.","Tunel z Immichu přijímá H.264. Změny se automaticky uloží pro další video.")));
            ui.add_enabled_ui(!self.gpu_busy,|ui|{
                choose(ui,cs,inv,Codec::H264,&mut perf.encoders[0],false);
                choose(ui,cs,inv,Codec::H264,&mut perf.extra_h264,true);
                hint(ui,tr(cs,("Parallel H.264 handles additional videos while the first encoder is busy.","Další H.264 se použije pro souběžná videa, když první kodér pracuje.")));
                ui.separator();
                hint(ui,tr(cs,("Other output formats · local tests only with the current tunnel","Další výstupní formáty · se současným tunelem jen pro místní testy")));
                choose(ui,cs,inv,Codec::Hevc,&mut perf.encoders[1],false);
                choose(ui,cs,inv,Codec::Av1,&mut perf.encoders[2],false);
            });
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        !self.gpu_busy && !s.scanning,
                        egui::Button::new(tr(
                            cs,
                            ("Test selected encoders", "Otestovat vybrané kodéry"),
                        )),
                    )
                    .clicked()
                {
                    self.gpu_busy = true;
                    self.gpu = None;
                    let (inv, perf, dir, tx, window, ctx) = (
                        inv.clone(),
                        perf.clone(),
                        self.dir.clone(),
                        self.tx.clone(),
                        self.window,
                        ui.ctx().clone(),
                    );
                    thread::spawn(move || {
                        let result =
                            routing::check_selection(&dir, &inv, &perf).map_err(|e| e.to_string());
                        send_ui(&tx, &ctx, window, Event::Gpu(result));
                    });
                }
                if self.gpu_busy {
                    ui.spinner();
                }
                match &self.gpu {
                    Some(Ok(())) => {
                        ui.colored_label(GOOD, tr(cs, ("Tests passed", "Testy proběhly úspěšně")));
                    }
                    Some(Err(e)) => {
                        ui.colored_label(
                            WARN,
                            format!("{} · {e}", tr(cs, ("Test failed", "Test selhal"))),
                        );
                    }
                    None => {}
                }
            });
        });
    }

    fn limits(&mut self, ui: &mut Ui, s: &Status, perf: &mut Performance) {
        let cs = self.cs();
        let limits = &mut perf.limits;
        if let Some(error) = &s.error {
            ui.colored_label(WARN, error);
        }
        let total = s.inventory.as_ref().map_or(0, |i| i.cores());
        card(ui, |ui| {
            title(ui, tr(cs, ("CPU budget", "Využití procesoru")));
            if let Some(inv) = &s.inventory {
                hint(
                    ui,
                    &format!(
                        "{}  ·  {} {}  /  {} {}",
                        inv.cpus
                            .iter()
                            .map(|c| c.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", "),
                        total,
                        tr(cs, ("physical cores", "fyzických jader")),
                        inv.threads(),
                        tr(cs, ("threads", "vláken"))
                    ),
                );
            }
            slider(
                ui,
                tr(cs, ("Maximum CPU", "Limit CPU")),
                &mut limits.cpu_percent,
            );
            if total > 0 {
                ui.horizontal_wrapped(|ui| {
                    ui.add_sized(
                        [150., 28.],
                        egui::Label::new(tr(cs, ("Physical cores", "Fyzická jádra"))),
                    );
                    let mut cores = if limits.max_cores == 0 {
                        total
                    } else {
                        limits.max_cores.min(total)
                    };
                    ui.spacing_mut().slider_width = (ui.available_width() - 70.).clamp(110., 330.);
                    if ui.add(egui::Slider::new(&mut cores, 1..=total)).changed() {
                        limits.max_cores = if cores == total { 0 } else { cores };
                    }
                    if ui
                        .selectable_label(limits.max_cores == 0, tr(cs, ("All", "Všechna")))
                        .clicked()
                    {
                        limits.max_cores = 0;
                    }
                });
            }
            hint(ui,tr(cs,("Windows enforces these limits across all conversions on this PC. Changes apply immediately.","Windows omezuje všechny převody tohoto klienta dohromady. Změny platí ihned.")));
        });
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                title(ui, tr(cs, ("GPU video engine", "Grafický kodér")));
                if let Some(p) = s.report.gpu_percent {
                    ui.colored_label(GOOD, format!("{} {p} %", tr(cs, ("Now", "Nyní"))));
                }
            });
            slider(
                ui,
                tr(cs, ("Target GPU load", "Cíl vytížení GPU")),
                &mut limits.gpu_percent,
            );
            hint(ui,tr(cs,("Averages video encoding load. Short peaks are possible. Other apps and 3D rendering are unaffected.","Řídí průměrné vytížení videokodéru. Krátké špičky jsou možné. Ostatní aplikace a 3D grafiku neomezuje.")));
            if s.report.gpu_fallback {
                ui.colored_label(
                    WARN,
                    tr(
                        cs,
                        (
                            "No hardware counter available. Using a time budget.",
                            "Ovladač nehlásí vytížení. Používám časové omezení.",
                        ),
                    ),
                );
            }
        });
        card(ui, |ui| {
            title(ui, tr(cs, ("When to encode", "Kdy kódovat")));
            let mut enabled = limits.idle_seconds > 0;
            if ui
                .checkbox(
                    &mut enabled,
                    tr(
                        cs,
                        (
                            "Encode only when the PC is idle",
                            "Kódovat jen při nečinnosti počítače",
                        ),
                    ),
                )
                .changed()
            {
                limits.idle_seconds = if enabled { 60 } else { 0 };
            }
            if enabled {
                ui.horizontal_wrapped(|ui| {
                    ui.label(tr(cs, ("Start after", "Začít po")));
                    ui.add(
                        egui::DragValue::new(&mut limits.idle_seconds)
                            .range(1..=86400)
                            .suffix(" s")
                            .update_while_editing(false),
                    );
                    ui.label(tr(
                        cs,
                        (
                            "without keyboard or mouse input",
                            "bez pohybu myši nebo stisku klávesy",
                        ),
                    ));
                    idle_status(ui, cs, s, limits.idle_seconds);
                });
                hint(
                    ui,
                    tr(cs, ("When you return to the PC", "Při návratu k počítači")),
                );
                ui.radio_value(
                    &mut perf.finish_on_input,
                    false,
                    tr(
                        cs,
                        (
                            "Pause running conversions and resume after inactivity",
                            "Pozastavit převody a pokračovat po další nečinnosti",
                        ),
                    ),
                );
                ui.radio_value(
                    &mut perf.finish_on_input,
                    true,
                    tr(
                        cs,
                        (
                            "Finish running conversions and hold new ones",
                            "Dokončit běžící převody a nové nepřijímat",
                        ),
                    ),
                );
                if !perf.finish_on_input {
                    hint(ui,tr(cs,("Paused videos still occupy queue slots. For long breaks, let them finish.","Pozastavená videa dál zabírají místa ve frontě. Při delší práci je můžeš nechat dokončit.")));
                }
            } else {
                hint(
                    ui,
                    tr(
                        cs,
                        (
                            "Videos can run while you work.",
                            "Převody mohou běžet i při práci na počítači.",
                        ),
                    ),
                );
            }
        });
    }
}
fn slider(ui: &mut Ui, label: &str, value: &mut u8) {
    ui.horizontal_wrapped(|ui| {
        ui.add_sized([150., 28.], egui::Label::new(label));
        ui.spacing_mut().slider_width = (ui.available_width() - 95.).clamp(110., 330.);
        ui.add(egui::Slider::new(value, 1..=100).suffix(" %"));
    });
}
