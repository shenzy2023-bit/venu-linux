//! Edge Marquee settings page (General, Message, Style, Motion tabs).

use eframe::egui::{self, RichText};

use venu_core::config::AppConfig;

use super::{color_picker, theme, PageCtx, SettingsApp, ToggleExt};

impl SettingsApp {
    pub(super) fn tab_edge_general(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::sec_edge_master(ui, cx.cfg, cx.changed);
        Self::divider(ui);
        Self::sec_edge_edges(ui, cx.cfg, cx.changed);
        Self::divider(ui);
        Self::sec_edge_margins(ui, cx.cfg, cx.changed);
    }

    pub(super) fn tab_edge_message(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::sec_marquee_message(ui, cx.temp_text, cx.cfg, cx.changed);
    }

    pub(super) fn tab_edge_style(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::sec_edge_type(ui, cx.cfg, cx.changed);
        Self::divider(ui);
        Self::sec_edge_color(ui, cx.cfg, cx.changed);
    }

    pub(super) fn tab_edge_motion(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::sec_edge_motion(ui, cx.cfg, cx.changed);
        Self::divider(ui);
        Self::sec_edge_window(ui, cx.cfg, cx.changed);
    }

    fn sec_marquee_message(
        ui: &mut egui::Ui,
        temp_text: &mut String,
        cfg: &mut AppConfig,
        changed: &mut bool,
    ) {
        let lang = cfg.language;
        Self::section_title(ui, lang.pick("MARQUEE TEXT", "KAYAN MET\u{0130}N"));

        Self::row_stacked(
            ui,
            lang.pick("Message", "Mesaj"),
            Some(lang.pick(
                "Unicode, Devanagari/Hindi, CJK and emoji are supported.",
                "T\u{00fc}rk\u{00e7}e karakterler, Unicode, CJK ve emojiler desteklenir.",
            )),
            |ui| {
                if ui
                    .add(
                        egui::TextEdit::multiline(temp_text)
                            .desired_rows(4)
                            .desired_width(f32::INFINITY),
                    )
                    .changed()
                {
                    cfg.text = temp_text.clone();
                    *changed = true;
                }
            },
        );

        ui.label(
            RichText::new(lang.pick("Presets", "Haz\u{0131}r \u{015e}ablonlar"))
                .size(12.0)
                .color(theme::text_secondary()),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui
                .button(lang.pick("Hydration Reminder", "Su Hat\u{0131}rlat\u{0131}c\u{0131}"))
                .clicked()
            {
                *temp_text =
                    "💧 REMINDER: Drink water & stay hydrated! • Take a 5-min break 🌿".to_string();
                cfg.text = temp_text.clone();
                *changed = true;
            }
            if ui.button(lang.pick("Focus Mode", "Odak Modu")).clicked() {
                *temp_text = "🚀 STAY FOCUSED • Deep Work Active • Finish Tasks 🏆".to_string();
                cfg.text = temp_text.clone();
                *changed = true;
            }
            if ui
                .button(lang.pick("Hindi / CJK Sample", "Hint\u{00e7}e / CJK \u{00d6}rne\u{011f}i"))
                .clicked()
            {
                *temp_text = "हरि प\u{941}र\u{941}ष जगद\u{94d}बन\u{94d}ध\u{941} महाउद\u{94d}धरण • 欢迎光临 • 双手合十 🌸"
                    .to_string();
                cfg.text = temp_text.clone();
                *changed = true;
            }
        });

        ui.add_space(18.0);
        Self::divider(ui);

        Self::section_title(ui, lang.pick("SPACING", "BO\u{015e}LUK"));
        Self::row_stacked(
            ui,
            lang.pick("Repetition Spacing", "Tekrar Bo\u{015f}lu\u{011f}u"),
            Some(lang.pick(
                "Space between repeated copies of the phrase.",
                "Metnin tekrar eden kopyalar\u{0131} aras\u{0131}ndaki bo\u{015f}luk.",
            )),
            |ui| {
                if ui
                    .add_enabled(
                        cfg.marquee.scroll,
                        egui::Slider::new(&mut cfg.phrase_spacing, 1..=50)
                            .text(lang.pick("spaces", "bo\u{015f}luk")),
                    )
                    .changed()
                {
                    *changed = true;
                }
            },
        );

        ui.add_space(18.0);
    }

    fn sec_edge_master(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        Self::section_title(ui, lang.pick("MASTER SWITCH", "ANA ANAHTAR"));
        if ui
            .toggle(
                &mut cfg.overlay_enabled,
                lang.pick(
                    "Show the edge marquee",
                    "Kenar kayan yaz\u{0131}s\u{0131}n\u{0131} g\u{00f6}ster",
                ),
            )
            .changed()
        {
            *changed = true;
        }
    }

    fn sec_edge_edges(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        Self::section_title(ui, lang.pick("ACTIVE EDGES", "AKT\u{0130}F KENARLAR"));
        ui.add_enabled_ui(cfg.overlay_enabled, |ui| {
            egui::Grid::new("edge_grid")
                .num_columns(2)
                .spacing([24.0, 10.0])
                .show(ui, |ui| {
                    if ui
                        .toggle(&mut cfg.edges.top, lang.pick("Top", "\u{00dc}st"))
                        .changed()
                    {
                        *changed = true;
                    }
                    if ui
                        .toggle(&mut cfg.edges.right, lang.pick("Right", "Sa\u{011f}"))
                        .changed()
                    {
                        *changed = true;
                    }
                    ui.end_row();

                    if ui
                        .toggle(&mut cfg.edges.bottom, lang.pick("Bottom", "Alt"))
                        .changed()
                    {
                        *changed = true;
                    }
                    if ui
                        .toggle(&mut cfg.edges.left, lang.pick("Left", "Sol"))
                        .changed()
                    {
                        *changed = true;
                    }
                    ui.end_row();
                });
        });

        ui.add_space(16.0);
        Self::row_stacked(
            ui,
            lang.pick(
                "Strip Thickness",
                "\u{015e}erit Kal\u{0131}nl\u{0131}\u{011f}\u{0131}",
            ),
            None,
            |ui| {
                if ui
                    .add(egui::Slider::new(&mut cfg.thickness, 16..=100).text("px"))
                    .changed()
                {
                    *changed = true;
                }
            },
        );
    }

    fn sec_edge_margins(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        Self::section_title(
            ui,
            lang.pick("CLEARANCE MARGINS", "KENAR BO\u{015e}LUKLARI"),
        );
        ui.label(
            RichText::new(lang.pick(
                "Padding to avoid overlapping window controls or the taskbar.",
                "Panel veya pencere denetimleriyle \u{00e7}ak\u{0131}\u{015f}may\u{0131} \u{00f6}nlemek i\u{00e7}in kenar bo\u{015f}lu\u{011f}u.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );
        ui.add_space(10.0);

        let pad = &mut cfg.padding;
        for (label, value) in [
            (lang.pick("Top", "\u{00dc}st"), &mut pad.top),
            (lang.pick("Right", "Sa\u{011f}"), &mut pad.right),
            (lang.pick("Bottom", "Alt"), &mut pad.bottom),
            (lang.pick("Left", "Sol"), &mut pad.left),
        ] {
            *changed |=
                Self::slider_line(ui, label, egui::Slider::new(value, 0..=800).suffix(" px"));
        }
    }

    fn sec_edge_type(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        Self::section_title(ui, lang.pick("TYPOGRAPHY", "YAZI T\u{0130}P\u{0130}"));

        Self::row_inline(ui, lang.pick("Font Family", "Yaz\u{0131} Tipi"), |ui| {
            let fonts = [
                "Geist",
                "Geist Mono",
                "Segoe UI",
                "Plus Jakarta Sans",
                "Arial",
                "Consolas",
                "Impact",
                "Microsoft YaHei",
                "Yu Gothic",
            ];
            egui::ComboBox::from_id_salt("font_family_combo")
                .selected_text(cfg.font.family.as_str())
                .show_ui(ui, |ui| {
                    for f in fonts {
                        if ui
                            .selectable_value(&mut cfg.font.family, f.to_string(), f)
                            .clicked()
                        {
                            *changed = true;
                        }
                    }
                });
        });

        Self::row_stacked(
            ui,
            lang.pick("Font Size", "Yaz\u{0131} Boyutu"),
            None,
            |ui| {
                if ui
                    .add(egui::Slider::new(&mut cfg.font.size, 10.0..=70.0).text("pt"))
                    .changed()
                {
                    *changed = true;
                }
            },
        );

        ui.horizontal(|ui| {
            if ui
                .toggle(&mut cfg.font.bold, lang.pick("Bold", "Kal\u{0131}n"))
                .changed()
            {
                *changed = true;
            }
            ui.add_space(16.0);
            if ui
                .toggle(&mut cfg.font.italic, lang.pick("Italic", "\u{0130}talik"))
                .changed()
            {
                *changed = true;
            }
        });

        ui.add_space(6.0);
    }

    fn sec_edge_color(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        Self::section_title(ui, lang.pick("COLOR", "RENK"));

        Self::row_inline(ui, lang.pick("Text Color", "Metin Rengi"), |ui| {
            if color_picker::color_picker_button(ui, "edge_text_color", &mut cfg.colors.text_color)
                .changed()
            {
                *changed = true;
            }
        });

        Self::row_inline(ui, lang.pick("Background Color", "Arka Plan Rengi"), |ui| {
            if color_picker::color_picker_button(ui, "edge_bg_color", &mut cfg.colors.bg_color)
                .changed()
            {
                *changed = true;
            }
        });
    }

    fn sec_edge_motion(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        Self::section_title(ui, lang.pick("MOTION", "HAREKET"));

        Self::row_stacked(
            ui,
            lang.pick("Scroll Speed", "Kayd\u{0131}rma H\u{0131}z\u{0131}"),
            None,
            |ui| {
                if ui
                    .add(egui::Slider::new(&mut cfg.animation.speed, 5.0..=500.0).text("px/s"))
                    .changed()
                {
                    *changed = true;
                }
            },
        );

        Self::row_inline(
            ui,
            lang.pick("Reverse Direction", "Ters Y\u{00f6}n"),
            |ui| {
                if ui.toggle(&mut cfg.animation.reverse, "").changed() {
                    *changed = true;
                }
            },
        );
    }

    fn sec_edge_window(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        Self::section_title(ui, lang.pick("OVERLAY BEHAVIOR", "KATMAN DAVRANI\u{015e}I"));

        Self::row_inline(
            ui,
            lang.pick("Always On Top", "Her Zaman \u{00dc}stte"),
            |ui| {
                if ui
                    .toggle(&mut cfg.always_on_top, "")
                    .on_hover_text(lang.pick(
                        "Keep the text border above all open windows",
                        "Metin \u{015f}eridini t\u{00fc}m pencerelerin \u{00fc}st\u{00fc}nde tut",
                    ))
                    .changed()
                {
                    *changed = true;
                }
            },
        );

        Self::row_inline(
            ui,
            lang.pick(
                "Click-Through Mode",
                "T\u{0131}klama Ge\u{00e7}i\u{015f} Modu",
            ),
            |ui| {
                if ui
                .toggle(&mut cfg.click_through, "")
                .on_hover_text(lang.pick(
                    "Allow mouse clicks to pass through the text border",
                    "Fare t\u{0131}klamalar\u{0131}n\u{0131}n alttaki pencereye ge\u{00e7}mesine izin ver",
                ))
                .changed()
            {
                *changed = true;
            }
            },
        );
    }
}
