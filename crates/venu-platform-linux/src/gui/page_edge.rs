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
        Self::section_title(ui, "MARQUEE TEXT");

        Self::row_stacked(
            ui,
            "Message",
            Some("Unicode, Devanagari/Hindi, CJK and emoji are supported."),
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
            RichText::new("Presets")
                .size(12.0)
                .color(theme::text_secondary()),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button("Hydration Reminder").clicked() {
                *temp_text =
                    "💧 REMINDER: Drink water & stay hydrated! • Take a 5-min break 🌿".to_string();
                cfg.text = temp_text.clone();
                *changed = true;
            }
            if ui.button("Focus Mode").clicked() {
                *temp_text = "🚀 STAY FOCUSED • Deep Work Active • Finish Tasks 🏆".to_string();
                cfg.text = temp_text.clone();
                *changed = true;
            }
            if ui.button("Hindi / CJK Sample").clicked() {
                *temp_text = "हरि प\u{941}र\u{941}ष जगद\u{94d}बन\u{94d}ध\u{941} महाउद\u{94d}धरण • 欢迎光临 • 双手合十 🌸"
                    .to_string();
                cfg.text = temp_text.clone();
                *changed = true;
            }
        });

        ui.add_space(18.0);
        Self::divider(ui);

        Self::section_title(ui, "SPACING");
        Self::row_stacked(
            ui,
            "Repetition Spacing",
            Some("Space between repeated copies of the phrase."),
            |ui| {
                // Padding *between* repeated copies, so it does nothing at
                // all while the line is held still.
                if ui
                    .add_enabled(
                        cfg.marquee.scroll,
                        egui::Slider::new(&mut cfg.phrase_spacing, 1..=50).text("spaces"),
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
        Self::section_title(ui, "MASTER SWITCH");
        if ui
            .toggle(&mut cfg.overlay_enabled, "Show the edge marquee")
            .changed()
        {
            *changed = true;
        }
    }

    fn sec_edge_edges(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        Self::section_title(ui, "ACTIVE EDGES");
        // Greyed out rather than left looking live but inert: it should be
        // obvious which control is in charge.
        ui.add_enabled_ui(cfg.overlay_enabled, |ui| {
            egui::Grid::new("edge_grid")
                .num_columns(2)
                .spacing([24.0, 10.0])
                .show(ui, |ui| {
                    if ui.toggle(&mut cfg.edges.top, "Top").changed() {
                        *changed = true;
                    }
                    if ui.toggle(&mut cfg.edges.right, "Right").changed() {
                        *changed = true;
                    }
                    ui.end_row();

                    if ui.toggle(&mut cfg.edges.bottom, "Bottom").changed() {
                        *changed = true;
                    }
                    if ui.toggle(&mut cfg.edges.left, "Left").changed() {
                        *changed = true;
                    }
                    ui.end_row();
                });
        });

        ui.add_space(16.0);
        Self::row_stacked(ui, "Strip Thickness", None, |ui| {
            if ui
                .add(egui::Slider::new(&mut cfg.thickness, 16..=100).text("px"))
                .changed()
            {
                *changed = true;
            }
        });
    }

    fn sec_edge_margins(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        Self::section_title(ui, "CLEARANCE MARGINS");
        ui.label(
            RichText::new("Padding to avoid overlapping window controls or the taskbar.")
                .size(11.0)
                .color(theme::text_secondary()),
        );
        ui.add_space(10.0);

        let pad = &mut cfg.padding;
        for (label, value) in [
            ("Top", &mut pad.top),
            ("Right", &mut pad.right),
            ("Bottom", &mut pad.bottom),
            ("Left", &mut pad.left),
        ] {
            *changed |=
                Self::slider_line(ui, label, egui::Slider::new(value, 0..=800).suffix(" px"));
        }
    }

    fn sec_edge_type(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        Self::section_title(ui, "TYPOGRAPHY");

        Self::row_inline(ui, "Font Family", |ui| {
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

        Self::row_stacked(ui, "Font Size", None, |ui| {
            if ui
                .add(egui::Slider::new(&mut cfg.font.size, 10.0..=70.0).text("pt"))
                .changed()
            {
                *changed = true;
            }
        });

        ui.horizontal(|ui| {
            if ui.toggle(&mut cfg.font.bold, "Bold").changed() {
                *changed = true;
            }
            ui.add_space(16.0);
            if ui.toggle(&mut cfg.font.italic, "Italic").changed() {
                *changed = true;
            }
        });

        ui.add_space(6.0);
    }

    fn sec_edge_color(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        Self::section_title(ui, "COLOR");

        Self::row_inline(ui, "Text Color", |ui| {
            if color_picker::color_picker_button(ui, "edge_text_color", &mut cfg.colors.text_color)
                .changed()
            {
                *changed = true;
            }
        });

        Self::row_inline(ui, "Background Color", |ui| {
            if color_picker::color_picker_button(ui, "edge_bg_color", &mut cfg.colors.bg_color)
                .changed()
            {
                *changed = true;
            }
        });
    }

    fn sec_edge_motion(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        Self::section_title(ui, "MOTION");

        Self::row_stacked(ui, "Scroll Speed", None, |ui| {
            if ui
                .add(egui::Slider::new(&mut cfg.animation.speed, 5.0..=500.0).text("px/s"))
                .changed()
            {
                *changed = true;
            }
        });

        Self::row_inline(ui, "Reverse Direction", |ui| {
            if ui.toggle(&mut cfg.animation.reverse, "").changed() {
                *changed = true;
            }
        });
    }

    fn sec_edge_window(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        Self::section_title(ui, "OVERLAY BEHAVIOR");

        Self::row_inline(ui, "Always On Top", |ui| {
            if ui
                .toggle(&mut cfg.always_on_top, "")
                .on_hover_text("Keep the text border above all open windows")
                .changed()
            {
                *changed = true;
            }
        });

        Self::row_inline(ui, "Click-Through Mode", |ui| {
            if ui
                .toggle(&mut cfg.click_through, "")
                .on_hover_text("Allow mouse clicks to pass through the text border")
                .changed()
            {
                *changed = true;
            }
        });
    }
}
