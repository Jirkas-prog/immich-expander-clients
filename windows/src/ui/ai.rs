//! Live local AI controls. Rendering never contacts a network service.
use super::*;
use crate::ai::{Policy, Snapshot};
use egui::{vec2, Align, Layout, Sense, Stroke};

const TASKS: [Pair; 3] = [
    ("Smart search", "Chytré vyhledávání"),
    ("Face detection", "Detekce obličejů"),
    ("OCR", "OCR"),
];
const COLORS: [C; 3] = [
    C::from_rgb(145, 191, 255),
    C::from_rgb(196, 164, 255),
    C::from_rgb(92, 222, 198),
];

fn toggle(ui: &mut Ui, name: &str, on: &mut bool) {
    let (r, mut response) = ui.allocate_exact_size(vec2(40., 27.), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *on, name));
    let rect = r.shrink2(vec2(0., 2.));
    let color = if *on { ACC } else { C::from_rgb(65, 75, 89) };
    ui.painter().rect_filled(rect, 12., color);
    if response.has_focus() || response.hovered() {
        ui.painter().rect_stroke(
            rect.expand(2.),
            14.,
            Stroke::new(1_f32, ACC),
            egui::StrokeKind::Outside,
        );
    }
    ui.painter().circle_filled(
        r.center() + vec2(if *on { 8.5 } else { -8.5 }, 0.),
        7.5,
        if *on { C::from_rgb(19, 45, 80) } else { TEXT },
    );
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(name);
}

fn trend(ui: &mut Ui, counts: &[u32; 10], color: C, cs: bool) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 42.), Sense::hover());
    let p = ui.painter();
    let y_max = (*counts.iter().max().unwrap()).max(1) as f32;
    for y in [rect.bottom() - 3., rect.center().y, rect.top() + 3.] {
        p.hline(rect.x_range(), y, Stroke::new(1_f32, EDGE));
    }
    let pts: Vec<_> = counts
        .iter()
        .enumerate()
        .map(|(i, n)| {
            egui::pos2(
                rect.left() + 3. + (rect.width() - 6.) * i as f32 / 9.,
                rect.bottom() - 3. - (rect.height() - 6.) * (*n as f32) / y_max,
            )
        })
        .collect();
    p.circle_filled(pts[9], 3., color);
    p.add(egui::Shape::line(pts, Stroke::new(1.8_f32, color)));
    response.on_hover_text(tr(
        cs,
        (
            "Completed requests per minute, including the current partial minute.",
            "Dokončené požadavky po minutách včetně právě probíhající minuty.",
        ),
    ));
}

fn task_card(ui: &mut Ui, i: usize, enabled: &mut bool, cs: bool, stats: &Snapshot) {
    let title = tr(cs, TASKS[i]);
    let color = if *enabled { COLORS[i] } else { DIM };
    egui::Frame::new()
        .fill(PANEL)
        .stroke(Stroke::new(1_f32, EDGE))
        .corner_radius(17)
        .inner_margin(15)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.colored_label(color, RichText::new(title).size(15.).strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    toggle(ui, title, enabled)
                });
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(stats.minutes[i].iter().sum::<u32>().to_string())
                        .size(27.)
                        .strong(),
                );
                ui.colored_label(DIM, tr(cs, ("in 10 min", "za 10 min")));
            });
            trend(ui, &stats.minutes[i], color, cs);
            ui.horizontal_wrapped(|ui| {
                ui.label(format!(
                    "{} {}",
                    tr(cs, ("Active", "Aktivní")),
                    stats.active[i]
                ));
                ui.colored_label(
                    DIM,
                    format!("{} {}", tr(cs, ("Done", "Hotovo")), stats.completed[i]),
                );
                if stats.errors[i] > 0 {
                    ui.colored_label(
                        design::WARN,
                        format!("{} {}", tr(cs, ("Errors", "Chyby")), stats.errors[i]),
                    );
                }
            });
        });
}

fn panel(ui: &mut Ui, cs: bool, policy: &mut Policy, stats: &Snapshot) {
    heading(ui,tr(cs,("AI offloading","Offloading AI")),tr(cs,(
        "Choose which requests this PC can process. Charts show the last ten minutes.",
        "Vyber, které úlohy smí tento počítač převzít. Grafy ukazují posledních deset minut."
    )));
    if ui.available_width() >= 715. {
        ui.columns(3, |columns| {
            for (i, col) in columns.iter_mut().enumerate() {
                task_card(col, i, &mut policy.tasks[i], cs, stats);
            }
        });
    } else {
        for i in 0..3 {
            task_card(ui, i, &mut policy.tasks[i], cs, stats);
        }
    }
    ui.add_space(6.);
    card(ui, |ui| {
        ui.label(
            RichText::new(tr(cs, ("Shared AI limit", "Společný limit AI")))
                .size(17.)
                .strong(),
        );
        ui.horizontal_wrapped(|ui| {
            ui.label(tr(cs, ("Concurrent requests", "Souběžné požadavky")));
            if ui
                .add_enabled(policy.limit > 1, egui::Button::new("−"))
                .on_hover_text(tr(cs, ("Decrease limit", "Snížit limit")))
                .clicked()
            {
                policy.limit -= 1
            }
            ui.label(RichText::new(policy.limit.to_string()).strong());
            if ui
                .add_enabled(policy.limit < 8, egui::Button::new("+"))
                .on_hover_text(tr(cs, ("Increase limit", "Zvýšit limit")))
                .clicked()
            {
                policy.limit += 1
            }
        });
        let (color, state) = if !policy.tasks.contains(&true) {
            (
                DIM,
                (
                    "Off. Enable a task above to get started.",
                    "Vypnuto. Začni zapnutím některé úlohy výše.",
                ),
            )
        } else if !stats.allowed {
            (
                design::WARN,
                (
                    "Waiting for the permitted network, app availability or PC idle time.",
                    "Čeká na povolenou síť, spuštění příjmu nebo nečinnost počítače.",
                ),
            )
        } else {
            match stats.online {
                Some(true) => (
                    GOOD,
                    ("Local AI service ready", "Místní AI služba je připravená"),
                ),
                Some(false) => (
                    design::WARN,
                    (
                        "Local AI service unavailable. Check the container and port below.",
                        "Místní AI služba není dostupná. Zkontroluj kontejner a port níže.",
                    ),
                ),
                None => (
                    DIM,
                    (
                        "Checking the local AI service…",
                        "Ověřuji místní AI službu…",
                    ),
                ),
            }
        };
        ui.colored_label(color, tr(cs, state));
        ui.colored_label(DIM,tr(cs,(
            "Only the paired add-on can submit requests. Run Immich Machine Learning of the same version as the server on 127.0.0.1:13003.",
            "Požadavky může odesílat jen spárovaný doplněk. Na 127.0.0.1:13003 spusť Immich Machine Learning ve stejné verzi jako server."
        )));
        ui.colored_label(DIM,tr(cs,(
            "Changes apply to new requests. Video slots are independent. GPU and CPU limits for FFmpeg do not control the AI container.",
            "Změny platí pro nové požadavky. Videa mají vlastní kapacitu. Limity GPU a CPU pro FFmpeg neřídí kontejner AI."
        )));
    });
}

impl Desktop {
    pub(super) fn ai(&mut self, ui: &mut Ui, s: &Status) {
        let mut cfg = self.cfg.clone();
        panel(ui, self.cs(), &mut cfg.ai, &s.ai);
        if cfg.ai != self.cfg.ai {
            self.save(cfg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_locales_fit_wide_and_compact_client() {
        for width in [340., 643., 715., 1040.] {
            for cs in [true, false] {
                let ctx = egui::Context::default();
                design::configure(&ctx);
                let mut policy = Policy {
                    tasks: [true, false, true],
                    limit: 3,
                };
                let stats = Snapshot {
                    online: Some(false),
                    allowed: true,
                    errors: [1; 3],
                    ..Default::default()
                };
                for _ in 0..2 {
                    let input = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(width, 1200.),
                        )),
                        ..Default::default()
                    };
                    let frame = ctx.run(input, |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            let limit = ui.max_rect().right();
                            panel(ui, cs, &mut policy, &stats);
                            assert!(
                                ui.min_rect().right() <= limit + 1.,
                                "width {width}, cs {cs}: {:?} > {limit}",
                                ui.min_rect()
                            );
                        });
                    });
                    assert!(!frame.shapes.is_empty());
                }
            }
        }
    }
}
