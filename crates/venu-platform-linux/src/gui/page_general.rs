//! General settings page (Behaviour, Size, Position, Layout tabs).

use eframe::egui::{self, RichText};

use venu_core::config::{AppConfig, NotchAlign, SlideKind};
use venu_core::Language;

use super::{notch_preview, theme, PageCtx, SettingsApp, ToggleExt};

impl SettingsApp {
    pub(super) fn tab_notch_behaviour(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::section_title(ui, cx.cfg.language.pick("BEHAVIOUR", "DAVRANI\u{015e}"));
        Self::sec_notch_basics(ui, cx.cfg, cx.changed);
    }

    pub(super) fn tab_notch_size(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::sec_notch_size(ui, cx.cfg, cx.changed);
    }

    pub(super) fn tab_notch_position(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::sec_notch_place(ui, cx.cfg, cx.changed);
    }

    pub(super) fn tab_notch_layout(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::sec_notch_layout(ui, cx.cfg, cx.changed);
    }

    fn sec_notch_basics(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        if ui
            .toggle(
                &mut cfg.notch.enabled,
                lang.pick("Show the notch", "\u{00c7}enti\u{011f}i g\u{00f6}ster"),
            )
            .changed()
        {
            *changed = true;
        }
        ui.add_space(6.0);
        if ui
            .toggle(
                &mut cfg.notch.always_on_top,
                lang.pick(
                    "Keep above other windows",
                    "Di\u{011f}er pencerelerin \u{00fc}st\u{00fc}nde tut",
                ),
            )
            .changed()
        {
            *changed = true;
        }
        ui.add_space(4.0);
        ui.label(
            RichText::new(lang.pick(
                "Opening, closing, clicks passing through, the right-click menu, the \
                 wheel and keyboard shortcuts are all on the Controls tab.",
                "A\u{00e7}ma, kapama, t\u{0131}klama ge\u{00e7}i\u{015f}i, sa\u{011f} t\u{0131}k men\u{00fc}s\u{00fc}, tekerlek ve klavye k\u{0131}sayollar\u{0131} Kontroller sekmesindedir.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );

        ui.add_space(8.0);
        Self::row_inline(
            ui,
            lang.pick(
                "Default Collapsed Face",
                "Varsay\u{0131}lan Kapal\u{0131} Y\u{00fc}z",
            ),
            |ui| {
                let current = cfg.notch.default_collapsed;
                egui::ComboBox::from_id_salt("default_collapsed_face")
                    .selected_text(collapsed_mode_label(current, lang))
                    .show_ui(ui, |ui| {
                        for mode in venu_core::config::CollapsedMode::ALL {
                            if ui
                                .selectable_value(
                                    &mut cfg.notch.default_collapsed,
                                    mode,
                                    collapsed_mode_label(mode, lang),
                                )
                                .clicked()
                            {
                                *changed = true;
                            }
                        }
                    });
            },
        );
        ui.add_space(2.0);
        ui.label(
            RichText::new(lang.pick(
                "When you move your cursor away and the notch collapses, it returns to this face.",
                "\u{0130}mleci uzakla\u{015f}t\u{0131}rd\u{0131}\u{011f}\u{0131}nda \u{00e7}entik bu y\u{00fc}ze geri d\u{00f6}ner.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );
    }

    fn sec_notch_size(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        Self::section_title(ui, lang.pick("SIZE", "BOYUT"));

        let n = &mut cfg.notch;
        Self::row_stacked(
            ui,
            lang.pick("Collapsed", "Daralt\u{0131}lm\u{0131}\u{015f}"),
            Some(lang.pick("The resting pill.", "Bekleme kaps\u{00fc}l\u{00fc}.")),
            |ui| {
                *changed |= Self::slider_line(
                    ui,
                    lang.pick("Width", "Geni\u{015f}lik"),
                    egui::Slider::new(&mut n.collapsed_width, 60..=900).suffix(" px"),
                );
                *changed |= Self::slider_line(
                    ui,
                    lang.pick("Height", "Y\u{00fc}kseklik"),
                    egui::Slider::new(&mut n.collapsed_height, 18..=120).suffix(" px"),
                );
            },
        );

        Self::row_stacked(
            ui,
            lang.pick("Expanded", "Geni\u{015f}letilmi\u{015f}"),
            Some(lang.pick(
                "The panel it opens into.",
                "A\u{00e7}\u{0131}ld\u{0131}\u{011f}\u{0131}nda ald\u{0131}\u{011f}\u{0131} panel.",
            )),
            |ui| {
                *changed |= Self::slider_line(
                    ui,
                    lang.pick("Width", "Geni\u{015f}lik"),
                    egui::Slider::new(&mut n.expanded_width, 320..=2200).suffix(" px"),
                );
                *changed |= Self::slider_line(
                    ui,
                    lang.pick("Height", "Y\u{00fc}kseklik"),
                    egui::Slider::new(&mut n.expanded_height, 120..=900).suffix(" px"),
                );
            },
        );
    }

    fn sec_notch_place(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        Self::section_title(ui, lang.pick("PLACEMENT", "YERLE\u{015e}\u{0130}M"));

        Self::row_inline(ui, lang.pick("Monitor", "Monit\u{00f6}r"), |ui| {
            let monitors = Vec::<venu_core::notch::layout::Rect>::new();
            let current = cfg
                .notch
                .monitor_index
                .min(monitors.len().saturating_sub(1));
            let disp = lang.pick("Display", "Ekran");
            let label = monitors
                .get(current)
                .map(|m| {
                    format!(
                        "{disp} {} \u{2014} {}x{}",
                        current + 1,
                        m.right - m.left,
                        m.bottom - m.top
                    )
                })
                .unwrap_or_else(|| format!("{disp} 1"));

            egui::ComboBox::from_id_salt("notch_monitor_combo")
                .selected_text(label)
                .show_ui(ui, |ui| {
                    for (i, m) in monitors.iter().enumerate() {
                        let text = format!(
                            "{disp} {} \u{2014} {}x{}",
                            i + 1,
                            m.right - m.left,
                            m.bottom - m.top
                        );
                        if ui
                            .selectable_value(&mut cfg.notch.monitor_index, i, text)
                            .clicked()
                        {
                            *changed = true;
                        }
                    }
                });
        });

        Self::row_inline(ui, lang.pick("Align", "Hizalama"), |ui| {
            for (align, label) in [
                (NotchAlign::Right, lang.pick("Right", "Sa\u{011f}")),
                (NotchAlign::Center, lang.pick("Center", "Orta")),
                (NotchAlign::Left, lang.pick("Left", "Sol")),
            ] {
                if ui
                    .selectable_value(&mut cfg.notch.align, align, label)
                    .clicked()
                {
                    *changed = true;
                }
            }
        });

        Self::row_stacked(
            ui,
            lang.pick("Offset", "Konum Kayd\u{0131}rma"),
            Some(lang.pick(
                "Y of 0 fuses the notch to the bezel; anything higher lets it float.",
                "Y de\u{011f}eri 0 iken \u{00e7}entik \u{00fc}st kenara yap\u{0131}\u{015f}\u{0131}r; daha b\u{00fc}y\u{00fc}k de\u{011f}erler serbest y\u{00fc}zer.",
            )),
            |ui| {
                *changed |= Self::slider_line(
                    ui,
                    lang.pick("Sideways", "Yatay"),
                    egui::Slider::new(&mut cfg.notch.offset_x, -2000..=2000).suffix(" px"),
                );
                *changed |= Self::slider_line(
                    ui,
                    lang.pick("Down", "Dikey"),
                    egui::Slider::new(&mut cfg.notch.offset_y, 0..=1200).suffix(" px"),
                );
            },
        );
    }

    /// A "None or a slide" picker for one side of the split pill.
    fn side_picker(
        ui: &mut egui::Ui,
        id: &str,
        value: &mut Option<SlideKind>,
        changed: &mut bool,
        lang: Language,
    ) {
        let nothing = lang.pick("Nothing", "Bo\u{015f}");
        let text = value.map(|k| k.label_for(lang)).unwrap_or(nothing);
        egui::ComboBox::from_id_salt(id)
            .selected_text(text)
            .show_ui(ui, |ui| {
                *changed |= ui.selectable_value(value, None, nothing).clicked();
                for kind in SlideKind::ALL {
                    *changed |= ui
                        .selectable_value(value, Some(kind), kind.label_for(lang))
                        .clicked();
                }
            });
    }

    fn sec_notch_layout(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        Self::section_title(
            ui,
            lang.pick("LIVE PREVIEW", "CANLI \u{00d6}N\u{0130}ZLEME"),
        );
        notch_preview::show(
            ui,
            cfg,
            notch_preview::Mode::Pill,
            notch_preview::Content::Layout,
        );
        ui.add_space(18.0);

        Self::section_title(
            ui,
            lang.pick(
                "SPLIT PILL",
                "B\u{00d6}L\u{00dc}NM\u{00dc}\u{015e} KAPS\u{00dc}L",
            ),
        );
        let split = &mut cfg.notch.split;
        *changed |= ui
            .toggle(
                &mut split.enabled,
                lang.pick(
                    "Show more than one thing on the pill",
                    "Kaps\u{00fc}lde birden fazla y\u{00fc}z g\u{00f6}ster",
                ),
            )
            .changed();
        ui.add_space(4.0);
        ui.label(
            RichText::new(lang.pick(
                "The face the notch is resting on stays in the middle; pick a face for either \
                 side. A side that matches the middle hides itself.",
                "Bekleme y\u{00fc}z\u{00fc} ortada kal\u{0131}r; her iki yan i\u{00e7}in bir y\u{00fc}z se\u{00e7}. Orta y\u{00fc}zle e\u{015f}le\u{015f}en yan gizlenir.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );
        ui.add_space(12.0);

        if split.enabled {
            Self::row_inline(ui, lang.pick("Left", "Sol"), |ui| {
                Self::side_picker(ui, "split_left", &mut split.left, changed, lang);
            });
            Self::row_inline(ui, lang.pick("Right", "Sa\u{011f}"), |ui| {
                Self::side_picker(ui, "split_right", &mut split.right, changed, lang);
            });
            *changed |= ui
                .toggle(
                    &mut split.open_hovered,
                    lang.pick(
                        "Hovering a side opens onto that slide",
                        "Yan tarafa gelmek o slayt\u{0131} a\u{00e7}ar",
                    ),
                )
                .changed();
            ui.add_space(6.0);

            // Opening onto a side needs its slide in the carousel; say so.
            let missing: Vec<SlideKind> = [split.left, split.right]
                .into_iter()
                .flatten()
                .filter(|k| !cfg.notch.slides.contains(k))
                .collect();
            for kind in missing {
                ui.horizontal(|ui| {
                    let msg = match lang {
                        Language::En => format!(
                            "{} is not in the carousel, so hovering it opens the main face.",
                            kind.label_for(lang)
                        ),
                        Language::Tr => format!(
                            "{} d\u{00f6}ng\u{00fc}de de\u{011f}il; \u{00fc}zerine gelindi\u{011f}inde ana y\u{00fc}z a\u{00e7}\u{0131}l\u{0131}r.",
                            kind.label_for(lang)
                        ),
                    };
                    ui.label(
                        RichText::new(msg)
                            .size(11.0)
                            .color(theme::text_secondary()),
                    );
                    if ui.small_button(lang.pick("Add it", "Ekle")).clicked() {
                        cfg.notch.slides.push(kind);
                        *changed = true;
                    }
                });
            }
            ui.add_space(12.0);
        }

        Self::divider(ui);
        Self::section_title(ui, lang.pick("SATELLITE PODS", "UYDU KAPS\u{00dc}LLER"));
        let pods = &mut cfg.notch.pods;
        *changed |= ui
            .toggle(
                &mut pods.enabled,
                lang.pick(
                    "Show live activities beside the notch",
                    "\u{00c7}entik yan\u{0131}nda canl\u{0131} etkinlikleri g\u{00f6}ster",
                ),
            )
            .changed();
        ui.add_space(4.0);
        ui.label(
            RichText::new(lang.pick(
                "Small pills bud out of the notch while something is happening and merge back \
                 into it when you open the panel. They redraw at most once a second.",
                "Bir etkinlik s\u{00fc}rerken \u{00e7}entik yan\u{0131}nda k\u{00fc}\u{00e7}\u{00fc}k kaps\u{00fc}ller belirir ve panel a\u{00e7}\u{0131}l\u{0131}nca birle\u{015f}ir.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );
        ui.add_space(12.0);

        if pods.enabled {
            Self::row_inline(ui, lang.pick("At most", "En fazla"), |ui| {
                for (n, label) in [
                    (2u32, lang.pick("Two", "\u{0130}ki")),
                    (1u32, lang.pick("One", "Bir")),
                ] {
                    if Self::segment(ui, label, pods.max == n).clicked() && pods.max != n {
                        pods.max = n;
                        *changed = true;
                    }
                }
            });

            Self::row_stacked(
                ui,
                lang.pick("Show a pod for", "Kaps\u{00fc}l g\u{00f6}ster"),
                Some(lang.pick(
                    "In priority order: when more is live than fits, the first ones win. A pod never repeats a face already on the pill.",
                    "\u{00d6}ncelik s\u{0131}ras\u{0131}na g\u{00f6}re: s\u{0131}\u{011f}andan fazlas\u{0131} aktifse ilkler g\u{00f6}sterilir.",
                )),
                |ui| {
                    *changed |= ui
                        .toggle(
                            &mut pods.agents,
                            lang.pick("Coding agents at work", "\u{00c7}al\u{0131}\u{015f}an kodlama ajanlar\u{0131}"),
                        )
                        .changed();
                    *changed |= ui
                        .toggle(
                            &mut pods.timer,
                            lang.pick("A running focus timer", "\u{00c7}al\u{0131}\u{015f}an odak zamanlay\u{0131}c\u{0131}s\u{0131}"),
                        )
                        .changed();
                    *changed |= ui
                        .toggle(
                            &mut pods.calendar,
                            lang.pick("A meeting now or coming up", "Devam eden veya yakla\u{015f}an toplant\u{0131}"),
                        )
                        .changed();
                    *changed |= ui
                        .toggle(
                            &mut pods.media,
                            lang.pick("Music that is playing", "\u{00c7}almakta olan medya"),
                        )
                        .changed();
                },
            );

            if pods.calendar {
                Self::row_stacked(
                    ui,
                    lang.pick("Meeting lead time", "Toplant\u{0131} \u{00f6}n s\u{00fc}resi"),
                    Some(lang.pick(
                        "How early an upcoming event gets its pod.",
                        "Yakla\u{015f}an etkinli\u{011f}in ne kadar \u{00f6}nceden g\u{00f6}sterilece\u{011f}i.",
                    )),
                    |ui| {
                        *changed |= ui
                            .add(
                                egui::Slider::new(&mut pods.calendar_lead_mins, 1..=60)
                                    .suffix(lang.pick(" min", " dk")),
                            )
                            .changed();
                    },
                );
            }

            if pods.agents {
                Self::row_stacked(
                    ui,
                    lang.pick("Agents", "Ajanlar"),
                    Some(lang.pick(
                        "Anything can report work in progress to the local webhook (use `venu --setup-hooks` for Claude Code, Codex, or Antigravity).",
                        "Yerel webhook\u{2019}a \u{00e7}al\u{0131}\u{015f}ma durumu bildirebilir (Claude Code, Codex veya Antigravity i\u{00e7}in `venu --setup-hooks` kullan).",
                    )),
                    |ui| {
                        let port = cfg.notch.notifications.webhook_port;
                        let example = format!(
                            "curl -X POST http://127.0.0.1:{port}/activity \
                             -H \"Content-Type: application/json\" \
                             -d '{{\"app\":\"Claude\",\"state\":\"start\"}}'"
                        );
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(&example)
                                    .font(egui::FontId::monospace(10.5))
                                    .color(theme::text_secondary()),
                            );
                            if ui.small_button(lang.pick("Copy", "Kopyala")).clicked() {
                                ui.ctx().copy_text(example.clone());
                            }
                        });
                    },
                );
            }
        }
    }
}

fn collapsed_mode_label(mode: venu_core::config::CollapsedMode, lang: Language) -> &'static str {
    use venu_core::config::CollapsedMode;
    match (lang, mode) {
        (Language::Tr, CollapsedMode::LastActive) => "Son aktif slayt",
        (Language::Tr, CollapsedMode::Status) => "Durum",
        (Language::Tr, CollapsedMode::Clock) => "Saat",
        (Language::Tr, CollapsedMode::Marquee) => "Kayan Yaz\u{0131}",
        (Language::Tr, CollapsedMode::Wallpaper) => "Duvar Ka\u{011f}\u{0131}d\u{0131}",
        (Language::Tr, CollapsedMode::Media) => "\u{015e}imdi \u{00c7}al\u{0131}yor",
        (Language::Tr, CollapsedMode::Notifications) => "Bildirimler",
        (Language::Tr, CollapsedMode::Usage) => "AI Kullan\u{0131}m\u{0131}",
        (Language::Tr, CollapsedMode::Stats) => "\u{0130}statistikler",
        (Language::Tr, CollapsedMode::Timer) => "Odak Zamanlay\u{0131}c\u{0131}",
        (Language::Tr, CollapsedMode::Calendar) => "Takvim",
        (Language::Tr, CollapsedMode::Auto) => "Ak\u{0131}ll\u{0131} / Otomatik",
        (Language::En, _) => mode.label(),
    }
}
