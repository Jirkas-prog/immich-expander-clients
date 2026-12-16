use super::*;
use design::{Glyph, Group};

#[derive(Clone, Copy, PartialEq)]
enum Target {
    Guide,
    Network,
    Pairing,
    Encoder,
    Settings(Group),
}

struct Topic {
    glyph: Glyph,
    title: Pair,
    description: Pair,
    advice: Pair,
    link: Pair,
    target: Target,
}

const TOPICS: &[Topic] = &[
    Topic {
        glyph: Glyph::Guide,
        title: ("First setup", "První nastavení"),
        description: ("Connect this PC and verify the first conversion.", "Připojení počítače a ověření prvního převodu."),
        advice: (
            "1. In the guide, start with H.264 on Auto and one video. The client tests the encoders on this PC.\n\n2. Enter the private IPv4 address of Home Assistant without a port. Select your trusted network or use the host’s Tailscale address.\n\n3. Copy the pairing code. In Home Assistant, open Immich Expander → Offloading → Devices and pairing → Pair computer. Name this PC and paste the code there.\n\n4. After the guide verifies contact, finish setup. Assign this PC in Offloading → Encoding rules, save and test one video from Devices and pairing.",
            "1. V průvodci začni s automatickým výběrem H.264 a jedním videem. Aplikace sama otestuje kodéry v počítači.\n\n2. Zadej privátní IPv4 adresu Home Assistantu bez portu. Vyber důvěryhodnou síť nebo použij jeho adresu Tailscale.\n\n3. Zkopíruj párovací údaj. V Home Assistantu otevři Immich Expander → Offloading → Zařízení a párování → Spárovat počítač. Počítač pojmenuj a vlož údaj.\n\n4. Až průvodce ověří spojení, dokonči nastavení. V části Offloading → Pravidla kódování přiřaď počítač, ulož změny a v části Zařízení a párování vyzkoušej převod jednoho videa."
        ),
        link: ("Open setup guide", "Otevřít průvodce"),
        target: Target::Guide,
    },
    Topic {
        glyph: Glyph::Network,
        title: ("No connection", "Spojení nefunguje"),
        description: ("Home network, Tailscale and Windows Firewall.", "Domácí síť, Tailscale a Windows Firewall."),
        advice: (
            "Check that Home Assistant and this PC can use the same network. For Tailscale, both devices must be online. Home-only mode still requires your home network.\n\nUnder Network, verify the Home Assistant address and the encoder port (TCP 5050 by default). In Windows Firewall allow only that host. Approve the Windows prompt if needed. Keep this port closed on your internet router.",
            "Ověř, že Home Assistant i počítač používají stejnou síť. U Tailscale musejí být oba online. Režim pouze doma dál vyžaduje připojení k domácí síti.\n\nV sekci Síť ověř adresu Home Assistantu a port kodéru (výchozí TCP 5050). Ve Windows Firewall povol přístup jen tomuto zařízení. Pokud tě Windows vyzvou, potvrď změnu. Port na internetovém routeru nech zavřený."
        ),
        link: ("Check network and firewall", "Zkontrolovat síť a firewall"),
        target: Target::Network,
    },
    Topic {
        glyph: Glyph::Pair,
        title: ("Pairing fails", "Párování selhalo"),
        description: ("The computer moved or its port changed.", "Počítač změnil síť, adresu nebo port."),
        advice: (
            "Check the address shown under Pairing. After a change, copy the full code again and update the computer in the add-on. Copying it again does not rotate the secret. Never post the code in chat or screenshots. Remove it from clipboard history after use.",
            "V Párování ověř adresu počítače. Po změně znovu zkopíruj celý údaj a aktualizuj počítač v doplňku. Novým kopírováním se tajný klíč nezmění. Údaj neposílej v chatu ani na snímcích obrazovky. Po použití ho odstraň z historie schránky."
        ),
        link: ("Open pairing", "Otevřít párování"),
        target: Target::Pairing,
    },
    Topic {
        glyph: Glyph::Clock,
        title: ("No jobs", "Nepřichází úlohy"),
        description: ("The PC is connected but idle or paused.", "Počítač je připojený, ale čeká nebo je pozastavený."),
        advice: (
            "Resume encoding where it was paused, either here in Encoder or on the device in the add-on. Check the idle timer below. In Offloading → Encoding rules, verify that this PC is assigned and has free capacity. Check the Immich video queue for waiting jobs.",
            "Obnov kódování tam, kde jsi ho pozastavil, v Kodéru nebo u počítače v doplňku. Zkontroluj dobu nečinnosti. V části Offloading → Pravidla kódování ověř přiřazení počítače a dostupnou kapacitu. Podívej se, jestli ve frontě videí v Immichu čekají úlohy."
        ),
        link: ("Check activity and idle time", "Ověřit aktivitu a nečinnost"),
        target: Target::Settings(Group::Idle),
    },
    Topic {
        glyph: Glyph::Chip,
        title: ("Encoder missing", "Chybí kodér"),
        description: ("Hardware detection, drivers and CPU fallback.", "Detekce hardwaru, ovladače a převod přes CPU."),
        advice: (
            "Finish current jobs. Check the graphics driver and scan again under Hardware. A listed card must pass a test for the requested codec. Under Video encoders, try Auto or a tested CPU encoder. Start with one video before increasing the limit.",
            "Nech doběhnout úlohy. Zkontroluj ovladač grafické karty a v sekci Hardware spusť detekci znovu. Karta musí projít testem pro požadovaný kodek. V části Kodéry videa zkus automatický výběr nebo ověřený kodér CPU. Před zvýšením limitu otestuj jedno video."
        ),
        link: ("Open hardware", "Otevřít hardware"),
        target: Target::Settings(Group::Discovery),
    },
    Topic {
        glyph: Glyph::Video,
        title: ("Delayed progress", "Zpožděný průběh"),
        description: ("The time estimate or Skip button disappeared.", "Chybí odhad času nebo tlačítko Přeskočit."),
        advice: (
            "After 18 seconds without an update the last position can still be shown. Skip and the time estimate return with fresh progress. Check traffic and active sessions here and in the add-on. To update or shut down, choose Finish jobs and pause and wait until the client says it is safe to close.",
            "Po 18 sekundách bez aktualizace můžeš stále vidět poslední známou pozici. Odhad času a možnost přeskočení se vrátí s novými údaji. Ověř přenosy a aktivní úlohy na PC i v doplňku. Před aktualizací nebo vypnutím zvol Dokončit převody a pozastavit a počkej, až klient potvrdí bezpečné ukončení."
        ),
        link: ("View active jobs", "Zobrazit aktivní úlohy"),
        target: Target::Encoder,
    },
];

fn topics(ui: &mut Ui, cs: bool, expand_all: bool) -> Option<Target> {
    let mut destination = None;
    for (index, topic) in TOPICS.iter().enumerate() {
        let id = ui.make_persistent_id(("help", index));
        let open = ui
            .data(|data| data.get_temp::<bool>(id))
            .unwrap_or(expand_all);
        let open = design::panel(
            ui,
            topic.glyph,
            tr(cs, topic.title),
            tr(cs, topic.description),
            open,
            |ui| {
                ui.label(tr(cs, topic.advice));
                if ui.button(tr(cs, topic.link)).clicked() {
                    destination = Some(topic.target);
                }
            },
        );
        ui.data_mut(|data| data.insert_temp(id, open));
    }
    destination
}

impl Desktop {
    pub(super) fn help(&mut self, ui: &mut Ui, s: &Status) {
        let cs = self.cs();
        heading(
            ui,
            tr(cs, ("Help", "Nápověda")),
            tr(
                cs,
                (
                    "Setup and troubleshooting for this computer.",
                    "První spuštění a řešení potíží na tomto počítači.",
                ),
            ),
        );
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong(self.status_text(s));
                ui.colored_label(
                    DIM,
                    format!("Immich Expander {}", env!("CARGO_PKG_VERSION")),
                );
            });
            let label = if self.cfg.setup_pending {
                ("Resume setup guide", "Pokračovat v průvodci")
            } else {
                ("Open setup guide", "Otevřít průvodce")
            };
            if action(ui, tr(cs, label)) {
                self.page = Page::Setup;
                self.feedback.clear();
            }
        });
        if let Some(target) = topics(ui, cs, false) {
            self.search.clear();
            self.feedback.clear();
            self.page = match target {
                Target::Guide => Page::Setup,
                Target::Network => Page::Network,
                Target::Pairing => Page::Pairing,
                Target::Encoder => Page::Encoder,
                Target::Settings(group) => {
                    self.section = group.section();
                    self.expanded[group as usize] = true;
                    Page::Settings
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_actions_open_the_expected_destination_in_each_language() {
        for cs in [true, false] {
            let ctx = egui::Context::default();
            design::configure(&ctx);
            let mut selected = None;
            let render = |events, selected: &mut Option<Target>| {
                ctx.run(
                    egui::RawInput {
                        events,
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(850., 4000.),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            *selected = topics(ui, cs, true);
                        });
                    },
                )
            };
            let frame = render(Vec::new(), &mut selected);
            for topic in TOPICS {
                let pos = frame
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.text() == tr(cs, topic.link) => {
                            Some(t.visual_bounding_rect().center())
                        }
                        _ => None,
                    })
                    .expect("visible help action");
                let mouse = |pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                let _ = render(
                    vec![egui::Event::PointerMoved(pos), mouse(true)],
                    &mut selected,
                );
                let _ = render(vec![mouse(false)], &mut selected);
                assert!(selected == Some(topic.target), "{}", tr(cs, topic.link));
            }
        }
    }

    #[test]
    fn help_fits_compact_and_full_width_in_both_languages() {
        for cs in [true, false] {
            for width in [450., 900.] {
                let context = egui::Context::default();
                design::configure(&context);
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 745.));
                for _ in 0..2 {
                    let _ = context.run(
                        egui::RawInput {
                            screen_rect: Some(screen),
                            ..Default::default()
                        },
                        |ctx| {
                            let mut page = Page::Help;
                            design::chrome(
                                ctx,
                                &mut page,
                                &mut String::new(),
                                cs,
                                false,
                                &Status::default(),
                                1,
                            );
                            assert!(page == Page::Help);
                            egui::CentralPanel::default().show(ctx, |ui| {
                                let limit = ui.max_rect().right();
                                egui::ScrollArea::vertical()
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        assert!(topics(ui, cs, true).is_none());
                                        assert!(ui.min_rect().right() <= limit + 1.);
                                    });
                            });
                        },
                    );
                }
            }
        }
    }
}
