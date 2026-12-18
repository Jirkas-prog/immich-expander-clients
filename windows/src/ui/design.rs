//! Shared controls for the native desktop client.
use super::*;
use egui::{vec2, Align, Align2, FontId, Rect, Sense, Stroke};

const FIELD: C = C::from_rgb(23, 31, 43);
const SELECTED: C = C::from_rgb(32, 43, 57);
const RAIL: C = C::from_rgb(11, 15, 22);
const MUTED_BLUE: C = C::from_rgb(30, 42, 59);
pub(super) const WARN: C = C::from_rgb(255, 202, 132);

pub(super) fn configure(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = PANEL;
    v.override_text_color = Some(TEXT);
    v.faint_bg_color = SELECTED;
    v.extreme_bg_color = FIELD;
    v.hyperlink_color = ACC;
    v.selection.bg_fill = C::from_rgb(47, 69, 97);
    v.selection.stroke = Stroke::new(1.5_f32, ACC);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1_f32, EDGE);
    v.widgets.noninteractive.fg_stroke.color = DIM;
    for (widget, surface) in [
        (&mut v.widgets.inactive, FIELD),
        (&mut v.widgets.hovered, C::from_rgb(43, 53, 65)),
        (&mut v.widgets.active, C::from_rgb(51, 70, 91)),
        (&mut v.widgets.open, MUTED_BLUE),
    ] {
        widget.bg_fill = surface;
        widget.weak_bg_fill = surface;
        widget.corner_radius = egui::CornerRadius::same(16);
        widget.fg_stroke.color = TEXT;
        widget.expansion = 0.;
    }
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    v.widgets.hovered.bg_stroke = Stroke::new(1_f32, EDGE);
    v.widgets.active.bg_stroke = Stroke::new(1_f32, ACC);
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.spacing.item_spacing = vec2(10., 9.);
        s.spacing.button_padding = vec2(14., 7.);
        s.spacing.interact_size.y = 32.;
        s.spacing.text_edit_width = 250.;
        for style in [egui::TextStyle::Button, egui::TextStyle::Body] {
            s.text_styles.insert(style, FontId::proportional(14.5));
        }
    });
}

#[derive(Clone, Copy)]
pub(super) enum Glyph {
    Video,
    Pair,
    Network,
    Gear,
    Guide,
    Help,
    Search,
    Close,
    Chip,
    Sliders,
    Screen,
    Clock,
    Globe,
    Chevron,
    ArrowUp,
}

fn draw(ui: &Ui, center: egui::Pos2, glyph: Glyph, color: C) {
    let p = ui.painter();
    let at = |x: f32, y: f32| center + vec2(x, y);
    let st = Stroke::new(1.8_f32, color);
    let path = |points: &[(f32, f32)]| {
        p.add(egui::Shape::line(
            points.iter().map(|&(x, y)| at(x, y)).collect(),
            st,
        ));
    };
    let ring = |x, y, r| {
        p.circle_stroke(at(x, y), r, st);
    };
    let frame = |x, y, w, h| {
        p.rect_stroke(
            Rect::from_center_size(at(x, y), vec2(w, h)),
            2.,
            st,
            egui::StrokeKind::Middle,
        );
    };
    match glyph {
        Glyph::Video => {
            frame(0., 0., 18., 14.);
            p.add(egui::Shape::convex_polygon(
                vec![at(-2., -3.5), at(4., 0.), at(-2., 3.5)],
                color,
                Stroke::NONE,
            ));
        }
        Glyph::Pair => {
            path(&[(-3., 3.), (3., -3.)]);
            path(&[
                (-1., -4.),
                (3., -8.),
                (6., -8.),
                (8., -6.),
                (8., -3.),
                (4., 1.),
            ]);
            path(&[
                (1., 4.),
                (-3., 8.),
                (-6., 8.),
                (-8., 6.),
                (-8., 3.),
                (-4., -1.),
            ]);
        }
        Glyph::Network => {
            for y in [0., 4., 8.] {
                let w = 9. - y * 0.8;
                path(&[
                    (-w, y - 2.),
                    (-w * 0.55, y - 4.),
                    (0., y - 4.8),
                    (w * 0.55, y - 4.),
                    (w, y - 2.),
                ]);
            }
            p.circle_filled(at(0., 7.), 1.4, color);
        }
        Glyph::Gear => {
            ring(0., 0., 3.);
            ring(0., 0., 7.);
            for n in 0..8 {
                let v = egui::Vec2::angled(n as f32 * std::f32::consts::FRAC_PI_4);
                p.line_segment(
                    [center + v * 6., center + v * 9.5],
                    Stroke::new(3_f32, color),
                );
            }
        }
        Glyph::Guide => {
            ring(0., 0., 9.);
            p.circle_filled(at(0., -4.), 1.2, color);
            path(&[(-2., -0.5), (0., -0.5), (0., 4.), (2., 4.)]);
        }
        Glyph::Help => {
            ring(0., 0., 9.);
            path(&[
                (-3., -3.),
                (-2., -5.),
                (1., -5.),
                (3., -3.),
                (3., -1.),
                (0., 1.),
                (0., 2.),
            ]);
            p.circle_filled(at(0., 5.), 1.1, color);
        }
        Glyph::Search => {
            ring(-1.5, -1.5, 5.8);
            path(&[(3., 3.), (8., 8.)]);
        }
        Glyph::Close => {
            path(&[(-5., -5.), (5., 5.)]);
            path(&[(-5., 5.), (5., -5.)]);
        }
        Glyph::Chip => {
            frame(0., 0., 13., 13.);
            frame(0., 0., 6., 6.);
            for t in [-3., 3.] {
                for edge in [-1., 1.] {
                    path(&[(t, 6.5 * edge), (t, 9. * edge)]);
                    path(&[(6.5 * edge, t), (9. * edge, t)]);
                }
            }
        }
        Glyph::Sliders => {
            for (x, y) in [(-3., -6.), (4., 0.), (-1., 6.)] {
                path(&[(-9., y), (x - 2., y)]);
                ring(x, y, 2.);
                path(&[(x + 2., y), (9., y)]);
            }
        }
        Glyph::Screen => {
            frame(0., -1.5, 18., 13.);
            path(&[(0., 5.), (0., 8.)]);
            path(&[(-5., 8.), (5., 8.)]);
        }
        Glyph::Clock => {
            ring(0., 0., 8.5);
            path(&[(0., -5.), (0., 0.), (4., 2.)]);
        }
        Glyph::Globe => {
            ring(0., 0., 9.);
            path(&[(-9., 0.), (9., 0.)]);
            for sign in [-1., 1.] {
                path(&[
                    (0., -9.),
                    (sign * 3., -5.),
                    (sign * 4., 0.),
                    (sign * 3., 5.),
                    (0., 9.),
                ]);
            }
        }
        Glyph::Chevron => path(&[(-5., -2.), (0., 3.), (5., -2.)]),
        Glyph::ArrowUp => path(&[(-5., 2.), (0., -3.), (5., 2.)]),
    }
}

fn brand(ui: &Ui, center: egui::Pos2) {
    let colors = [C::from_rgb(242, 132, 174), GOOD, ACC];
    for (i, color) in colors.into_iter().enumerate() {
        let start = center + vec2(-13. + i as f32 * 2., 9. - i as f32 * 8.);
        ui.painter().add(egui::Shape::convex_polygon(
            vec![
                start,
                start + vec2(21., -7.),
                start + vec2(21., -1.),
                start + vec2(0., 6.),
            ],
            color,
            Stroke::NONE,
        ));
    }
}

fn search(ui: &mut Ui, query: &mut String, cs: bool) -> bool {
    let width = ui.available_width().max(110.);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 42.), Sense::hover());
    let id = ui.make_persistent_id("settings-search");
    let focused = ui.memory(|m| m.has_focus(id));
    ui.painter()
        .rect_filled(rect, 21., if focused { MUTED_BLUE } else { FIELD });
    draw(ui, rect.left_center() + vec2(22., 0.), Glyph::Search, DIM);
    let text_area = Rect::from_min_max(rect.min + vec2(42., 2.), rect.max - vec2(37., 2.));
    let response = ui.put(
        text_area,
        egui::TextEdit::singleline(query)
            .id(id)
            .frame(false)
            .desired_width(text_area.width())
            .min_size(text_area.size())
            .vertical_align(Align::Center)
            .hint_text(tr(cs, ("Search settings", "Hledat nastavení"))),
    );
    let key = ui.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::K));
    let mut changed = response.gained_focus() || response.clicked() || response.changed() || key;
    if key {
        response.request_focus();
    }
    if !query.is_empty() {
        let clear = Rect::from_center_size(rect.right_center() - vec2(19., 0.), vec2(28., 28.));
        let button = ui
            .interact(clear, id.with("reset"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let label = tr(cs, ("Clear search", "Vymazat hledání"));
        button.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
        draw(
            ui,
            clear.center(),
            Glyph::Close,
            if button.hovered() { ACC } else { TEXT },
        );
        if button.clicked() || focused && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            query.clear();
            changed = true;
        }
    }
    changed
}

pub(super) fn chrome(
    ctx: &egui::Context,
    page: &mut Page,
    query: &mut String,
    cs: bool,
    first: bool,
    s: &Status,
    max: usize,
) -> bool {
    let wide = ctx.screen_rect().width() >= 760.;
    let rail = if wide { 198. } else { 60. };
    let mut searching = false;
    egui::TopBottomPanel::top("mast")
        .exact_height(64.)
        .frame(egui::Frame::new().fill(RAIL))
        .show(ctx, |ui| {
            let rect = ui.max_rect();
            let p = ui.painter();
            p.hline(
                rect.x_range(),
                rect.bottom() - 1.,
                Stroke::new(1_f32, FIELD),
            );
            brand(ui, rect.left_center() + vec2(28., 0.));
            if wide || first {
                p.text(
                    rect.left_center() + vec2(49., 0.),
                    Align2::LEFT_CENTER,
                    "Immich Expander",
                    FontId::proportional(18.),
                    ACC,
                );
            }
            if first {
                return;
            }
            let area =
                Rect::from_min_max(rect.min + vec2(rail + 12., 11.), rect.max - vec2(20., 11.));
            searching = ui
                .scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
                    search(ui, query, cs)
                })
                .inner;
            if searching {
                *page = Page::Settings;
            }
        });
    if first {
        return false;
    }
    egui::SidePanel::left("desktop-rail")
        .exact_width(rail)
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::new().fill(RAIL))
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 4.;
            ui.add_space(10.);
            let tall = ui.available_height() >= 420.;
            if wide && tall {
                ui.add_space(6.);
                ui.horizontal(|ui| {
                    ui.add_space(18.);
                    ui.label(
                        RichText::new(tr(cs, ("WORKSPACE", "PRACOVNÍ PROSTOR")))
                            .color(DIM)
                            .size(11.)
                            .strong(),
                    );
                });
            }
            for (target, glyph, words) in [
                (Page::Encoder, Glyph::Video, ("Encoder", "Kodér")),
                (Page::Ai, Glyph::Chip, ("AI offloading", "Offloading AI")),
                (Page::Pairing, Glyph::Pair, ("Pairing", "Párování")),
                (Page::Network, Glyph::Network, ("Network", "Síť")),
                (Page::Settings, Glyph::Gear, ("Settings", "Nastavení")),
                (Page::Setup, Glyph::Guide, ("Setup guide", "Průvodce")),
                (Page::Help, Glyph::Help, ("Help", "Nápověda")),
            ] {
                let label = tr(cs, words);
                let active = *page == target;
                if target == Page::Settings && tall {
                    ui.add_space(5.);
                    ui.separator();
                    ui.add_space(5.);
                }
                let height = if tall { 44. } else { 38. };
                let (outer, response) = ui.allocate_exact_size(vec2(rail, height), Sense::click());
                let rect = outer.shrink2(vec2(if wide { 9. } else { 5. }, 0.));
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::WidgetType::SelectableLabel,
                        true,
                        active,
                        label,
                    )
                });
                if active || response.hovered() || response.has_focus() {
                    ui.painter()
                        .rect_filled(rect, 22., if active { SELECTED } else { FIELD });
                }
                let color = if active {
                    ACC
                } else if response.hovered() {
                    TEXT
                } else {
                    DIM
                };
                draw(ui, rect.left_center() + vec2(25., 0.), glyph, color);
                if wide {
                    ui.painter().text(
                        rect.left_center() + vec2(47., 0.),
                        Align2::LEFT_CENTER,
                        label,
                        FontId::proportional(15.),
                        color,
                    );
                }
                if response.clicked() {
                    *page = target;
                }
                let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                if !wide {
                    response.on_hover_text(label);
                }
            }
            if wide && ui.available_height() > 137. {
                ui.with_layout(egui::Layout::bottom_up(Align::Min), |ui| {
                    ui.add_space(16.);
                    let (r, _) = ui.allocate_exact_size(vec2(rail, 112.), Sense::hover());
                    let p = ui.painter();
                    let top = r.min + vec2(14., 0.);
                    let w = rail - 20.;
                    p.rect_filled(Rect::from_min_size(top, vec2(w, 72.)), 10., PANEL);
                    p.text(
                        top + vec2(12., 11.),
                        Align2::LEFT_TOP,
                        tr(cs, ("Active videos", "Aktivní videa")),
                        FontId::proportional(14.),
                        TEXT,
                    );
                    p.text(
                        top + vec2(w - 12., 11.),
                        Align2::RIGHT_TOP,
                        format!("{} / {}", s.traffic.jobs, max),
                        FontId::proportional(14.),
                        ACC,
                    );
                    let mut bar = Rect::from_min_size(top + vec2(12., 40.), vec2(w - 24., 6.));
                    p.rect_filled(bar, 3., EDGE);
                    bar.set_width(
                        bar.width() * (s.traffic.jobs as f32 / max.max(1) as f32).min(1.),
                    );
                    if bar.width() > 0. {
                        p.rect_filled(bar, 3., ACC);
                    }
                    let state = if s.traffic.connected {
                        GOOD
                    } else if s.traffic.jobs > 0 {
                        WARN
                    } else {
                        DIM
                    };
                    p.circle_filled(top + vec2(7., 94.), 4., state);
                    p.text(
                        top + vec2(19., 94.),
                        Align2::LEFT_CENTER,
                        if s.traffic.connected {
                            tr(cs, ("Connected", "Připojeno"))
                        } else {
                            tr(cs, ("Waiting", "Čeká na spojení"))
                        },
                        FontId::proportional(13.),
                        TEXT,
                    );
                    p.text(
                        top + vec2(w - 3., 94.),
                        Align2::RIGHT_CENTER,
                        concat!("v", env!("CARGO_PKG_VERSION")),
                        FontId::proportional(12.),
                        DIM,
                    );
                });
            }
        });
    searching
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Group {
    Discovery,
    Profiles,
    Cpu,
    Gpu,
    Idle,
    General,
}
impl Group {
    pub(super) fn section(self) -> Section {
        self.description().0
    }

    pub const ALL: [Group; 6] = [
        Self::Discovery,
        Self::Profiles,
        Self::Cpu,
        Self::Gpu,
        Self::Idle,
        Self::General,
    ];

    fn description(self) -> (Section, Glyph, Pair, Pair, &'static str) {
        match self {
            Self::Discovery=>(Section::Hardware,Glyph::Chip,("Hardware","Hardware"),
                ("Detect processors, graphics cards and supported codecs.","Vyhledání procesorů, grafických karet a podporovaných kodeků."),
                "detection scan detekce ovladac nvenc quick sync intel qsv amd amf nvidia gpu cpu"),
            Self::Profiles=>(Section::Hardware,Glyph::Video,("Video encoders","Kodéry videa"),
                ("Choose the device for each format and test parallel encoding.","Výběr zařízení podle formátu a test souběžného kódování."),
                "h264 h.264 hevc av1 encoder test kodovani format profil primary parallel soubeh"),
            Self::Cpu=>(Section::Limits,Glyph::Sliders,("Processor limits","Omezení procesoru"),
                ("Set the CPU budget and number of physical cores.","Limit vytížení CPU a počet fyzických jader."),
                "performance vykon cpu cores threads jadra procesor vlakna limit maximum"),
            Self::Gpu=>(Section::Limits,Glyph::Screen,("Graphics card","Grafická karta"),
                ("Adjust the target load of the GPU video encoder.","Cílové vytížení grafického kodéru GPU."),
                "performance vykon video engine gpu limit maximum zatizeni"),
            Self::Idle=>(Section::Limits,Glyph::Clock,("Activity and idle time","Aktivita a nečinnost"),
                ("Choose when to start, pause or finish a conversion.","Začátek, pozastavení a dokončení převodů při práci na PC."),
                "performance vykon idle necinny pause mys klavesnice cas sekundy doba timer"),
            Self::General=>(Section::General,Glyph::Globe,("General","Obecné"),
                ("Interface language and startup at Windows sign-in.","Jazyk rozhraní a spouštění po přihlášení do Windows."),
                "language cestina english czech jazyk startup autostart tray start automaticky prihlaseni"),
        }
    }

    fn matches(self, section: Section, query: &str) -> bool {
        let (scope, _, title, desc, words) = self.description();
        if section != Section::All && scope != section {
            return false;
        }
        if query.is_empty() {
            return true;
        }
        let text = normalized(&[title.0, title.1, desc.0, desc.1, words].join(" "));
        normalized(query)
            .split_whitespace()
            .all(|term| text.contains(term))
    }
}
fn normalized(query: &str) -> String {
    query
        .to_lowercase()
        .chars()
        .map(|ch| match ch {
            'á' => 'a',
            'č' => 'c',
            'ď' => 'd',
            'é' | 'ě' => 'e',
            'í' => 'i',
            'ň' => 'n',
            'ó' => 'o',
            'ř' => 'r',
            'š' => 's',
            'ť' => 't',
            'ú' | 'ů' => 'u',
            'ý' => 'y',
            'ž' => 'z',
            other => other,
        })
        .collect()
}

pub(super) fn groups(
    ui: &mut Ui,
    cs: bool,
    section: &mut Section,
    query: &mut String,
    opened: &mut [bool; 6],
) -> Vec<Group> {
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(tr(cs, ("Settings", "Nastavení")))
                .size(21.)
                .strong(),
        );
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            let all_open = Group::ALL
                .iter()
                .filter(|g| g.matches(*section, query))
                .all(|g| opened[*g as usize]);
            if Group::ALL.iter().any(|g| g.matches(*section, query))
                && ui
                    .link(tr(
                        cs,
                        if all_open {
                            ("Collapse all", "Sbalit vše")
                        } else {
                            ("Expand all", "Rozbalit vše")
                        },
                    ))
                    .clicked()
            {
                for group in Group::ALL {
                    if group.matches(*section, query) {
                        opened[group as usize] = !all_open;
                    }
                }
            }
        });
    });
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(5., 6.);
        for (target, name) in [
            (Section::All, ("All", "Vše")),
            (Section::Hardware, ("Hardware", "Hardware")),
            (Section::Limits, ("Performance & idle", "Výkon a nečinnost")),
            (Section::General, ("General", "Obecné")),
        ] {
            let active = *section == target;
            if ui
                .add(
                    egui::Button::new(RichText::new(tr(cs, name)).color(if active {
                        ACC
                    } else {
                        TEXT
                    }))
                    .fill(if active {
                        C::from_rgb(44, 59, 80)
                    } else {
                        FIELD
                    })
                    .corner_radius(18)
                    .selected(active),
                )
                .clicked()
            {
                *section = target;
            }
        }
    });
    ui.add_space(3.);
    let visible: Vec<_> = Group::ALL
        .into_iter()
        .filter(|g| g.matches(*section, query))
        .collect();
    if visible.is_empty() {
        ui.colored_label(
            DIM,
            tr(
                cs,
                (
                    "No settings match this search.",
                    "Žádné nastavení neodpovídá hledání.",
                ),
            ),
        );
        if ui
            .button(tr(cs, ("Clear filters", "Zrušit filtry")))
            .clicked()
        {
            query.clear();
            *section = Section::All;
        }
    }
    visible
}

pub(super) fn group(
    ui: &mut Ui,
    cs: bool,
    group: Group,
    open: bool,
    body: impl FnOnce(&mut Ui),
) -> bool {
    let (_, glyph, title, description, _) = group.description();
    panel(ui, glyph, tr(cs, title), tr(cs, description), open, |ui| {
        ui.push_id(group as usize, body);
    })
}

pub(super) fn panel(
    ui: &mut Ui,
    glyph: Glyph,
    title: &str,
    desc: &str,
    mut open: bool,
    body: impl FnOnce(&mut Ui),
) -> bool {
    egui::Frame::new()
        .fill(BG)
        .stroke(Stroke::new(
            1_f32,
            if open { C::from_rgb(65, 88, 116) } else { EDGE },
        ))
        .corner_radius(16)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let w = ui.available_width();
            let sub = ui.painter().layout(
                desc.to_owned(),
                FontId::proportional(14.),
                TEXT,
                (w - 69.).max(120.),
            );
            let height = 55. + sub.size().y;
            let (rect, response) = ui.allocate_exact_size(vec2(w, height), Sense::click());
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::WidgetType::CollapsingHeader, true, open, title)
            });
            if response.clicked() {
                open = !open;
            }
            if response.hovered() || response.has_focus() {
                ui.painter().rect_filled(rect.shrink(1.), 15., SELECTED);
            }
            response.on_hover_cursor(egui::CursorIcon::PointingHand);
            draw(ui, rect.min + vec2(29., 24.), glyph, ACC);
            ui.painter().text(
                rect.min + vec2(48., 24.),
                Align2::LEFT_CENTER,
                title,
                FontId::proportional(17.),
                ACC,
            );
            ui.painter().galley(rect.min + vec2(19., 40.), sub, TEXT);
            draw(
                ui,
                rect.right_center() - vec2(25., 0.),
                if open { Glyph::ArrowUp } else { Glyph::Chevron },
                TEXT,
            );
            if open {
                egui::Frame::new()
                    .inner_margin(egui::Margin {
                        left: 18,
                        right: 18,
                        top: 0,
                        bottom: 17,
                    })
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.separator();
                        body(ui);
                    });
            }
        });
    ui.add_space(3.);
    open
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_progress_hides_skip_and_eta_even_if_present_in_snapshot() {
        let mut sample = Sample {
            connected: true,
            jobs: 1,
            activity_age_secs: Some(23),
            activity: Some(
                serde_json::from_value(serde_json::json!({
                    "skipProtocol": 1, "coverage": 10, "averages": [],
                    "videos": [{"name": "sample.mp4", "id": "test", "canSkip": true,
                                "duration": 30, "position": 10, "elapsed": 20, "eta": 40}]
                }))
                .unwrap(),
            ),
            ..Sample::default()
        };
        let ctx = egui::Context::default();
        configure(&ctx);
        let (tx, _) = mpsc::channel();
        for stale in [false, true] {
            sample.activity_stale = stale;
            let result = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    super::super::video_activity(ui, false, &sample, &tx)
                });
            });
            let text: Vec<_> = result
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(label) => Some(label.galley.text()),
                    _ => None,
                })
                .collect();
            assert!(text.contains(&"sample.mp4"));
            assert_eq!(text.contains(&"Skip video"), !stale);
            assert_eq!(text.iter().any(|s| s.contains("Est. remaining")), !stale);
            assert_eq!(
                text.iter().any(|s| s.contains("Last recorded progress")),
                stale
            );
        }
    }

    #[test]
    fn full_and_stale_are_distinct_from_unavailable() {
        let mut s = Status {
            admission: Some((false, false, 2)),
            ..Status::default()
        };
        assert!(super::super::full(&s, 2));
        s.error = Some("driver".into());
        assert!(!super::super::full(&s, 2));
        s.traffic.jobs = 2;
        s.traffic.activity_stale = true;
        assert!(super::super::delayed(&s.traffic));
        s.traffic.jobs = 0;
        assert!(!super::super::delayed(&s.traffic));
    }

    #[test]
    fn settings_fit_compact_and_full_width() {
        for (width, cs) in [(450., true), (450., false), (900., true), (900., false)] {
            let ctx = egui::Context::default();
            configure(&ctx);
            let mut query = String::new();
            let mut page = Page::Settings;
            let mut scope = Section::All;
            let mut open = [false; 6];
            let mut last = None;
            for _ in 0..2 {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 745.))),
                    ..Default::default()
                };
                last =
                    Some(ctx.run(input, |ctx| {
                        chrome(ctx, &mut page, &mut query, cs, false, &Status::default(), 4);
                        egui::CentralPanel::default()
                            .frame(egui::Frame::new().fill(BG).inner_margin(
                                egui::Margin::symmetric(if width < 760. { 12 } else { 22 }, 18),
                            ))
                            .show(ctx, |ui| {
                                let limit = ui.max_rect().right();
                                egui::ScrollArea::vertical()
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        let visible =
                                            groups(ui, cs, &mut scope, &mut query, &mut open);
                                        assert_eq!(visible.len(), 6);
                                        for g in visible {
                                            group(ui, cs, g, false, |_| {});
                                        }
                                        assert!(
                                            ui.min_rect().right() <= limit + 1.,
                                            "right edge {:?} > {limit}",
                                            ui.min_rect()
                                        );
                                    });
                            });
                    }));
            }
            assert!(!last.as_ref().unwrap().shapes.is_empty());
        }
    }

    #[test]
    fn search_accepts_both_languages_and_ignores_diacritics() {
        assert!(Group::Idle.matches(Section::All, "nečinnost"));
        assert!(Group::Idle.matches(Section::Limits, "NECINNOST"));
        assert!(Group::Cpu.matches(Section::Limits, "cpu jádra"));
        assert!(Group::Profiles.matches(Section::Hardware, "H.264"));
        assert!(!Group::Profiles.matches(Section::General, "H.264"));
    }
}
