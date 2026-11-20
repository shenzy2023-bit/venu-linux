//! Appearance settings page (Style, Shape, Border effects tabs).

use eframe::egui;

use venu_core::config::{
    AppConfig, BorderEffect, BorderEffectConfig, EffectScope, NotchTheme, ShapeConfig, ShapePreset,
};

use super::{effect_preview, notch_preview, PageCtx, SettingsApp, ToggleExt};

impl SettingsApp {
    pub(super) fn tab_notch_style(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::sec_notch_look(ui, cx.cfg, cx.changed);
    }

    pub(super) fn tab_notch_shape(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::sec_notch_shape(ui, cx.cfg, cx.changed);
    }

    pub(super) fn tab_notch_effects(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::sec_notch_effects(ui, cx.cfg, cx.changed);
    }

    fn sec_notch_look(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        Self::section_title(ui, "LOOK & FEEL");

        Self::row_stacked(
            ui,
            "Theme & Surface Style",
            Some("Sets the notch panel finish — solid bezels or live glass treatments (Frosted, Transparent, Blurred, Acrylic)."),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    for theme in NotchTheme::ALL {
                        let selected = cfg.notch.theme == theme;
                        if ui.selectable_label(selected, theme.label()).clicked() && !selected {
                            cfg.notch.theme = theme;
                            // The panel colour is the one theme value the user
                            // can also set by hand, so switching theme resets
                            // it to that theme's own surface rather than
                            // leaving a dark slab wearing light type.
                            cfg.notch.surface = theme.default_surface();
                            *changed = true;
                        }
                    }
                });
            },
        );

        Self::color_row(ui, "Accent", &mut cfg.notch.accent, changed);
        Self::color_row(ui, "Panel", &mut cfg.notch.surface, changed);

        Self::row_inline(ui, "Font", |ui| {
            let fonts = [
                "Geist",
                "Geist Mono",
                "Plus Jakarta Sans",
                "Segoe UI",
                "Consolas",
                "Arial",
                "Microsoft YaHei",
            ];
            egui::ComboBox::from_id_salt("notch_font_combo")
                .selected_text(cfg.notch.font_family.as_str())
                .show_ui(ui, |ui| {
                    for f in fonts {
                        if ui
                            .selectable_value(&mut cfg.notch.font_family, f.to_string(), f)
                            .clicked()
                        {
                            *changed = true;
                        }
                    }
                });
        });

        if ui
            .toggle(&mut cfg.notch.clock_24h, "24-hour clock")
            .changed()
        {
            *changed = true;
        }
        ui.add_space(14.0);

        Self::row_stacked(
            ui,
            "Collapse Delay",
            Some("Grace period after the cursor leaves, so brushing past does not slam it shut."),
            |ui| {
                if ui
                    .add(egui::Slider::new(&mut cfg.notch.collapse_delay_ms, 0..=1500).text("ms"))
                    .changed()
                {
                    *changed = true;
                }
            },
        );
    }

    /// Pill / Open panel switch for a live preview, remembered per tab.
    fn preview_mode(ui: &mut egui::Ui, key: &str) -> notch_preview::Mode {
        let id = egui::Id::new(key);
        let mut open = ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
        ui.horizontal(|ui| {
            for (value, label) in [(false, "Pill"), (true, "Open panel")] {
                if Self::segment(ui, label, open == value).clicked() {
                    open = value;
                }
            }
        });
        ui.data_mut(|d| d.insert_temp(id, open));
        ui.add_space(8.0);
        if open {
            notch_preview::Mode::Panel
        } else {
            notch_preview::Mode::Pill
        }
    }

    /// A 0–200% strength slider over a 0.0–2.0 multiplier.
    fn strength_line(ui: &mut egui::Ui, label: &str, value: &mut f32) -> bool {
        Self::slider_line(
            ui,
            label,
            egui::Slider::new(value, 0.0..=ShapeConfig::MAX_STRENGTH)
                .step_by(0.05)
                .custom_formatter(|v, _| format!("{:.0}%", v * 100.0))
                .custom_parser(|s| {
                    s.trim()
                        .trim_end_matches('%')
                        .trim()
                        .parse::<f64>()
                        .ok()
                        .map(|v| v / 100.0)
                }),
        )
    }

    fn sec_notch_shape(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        Self::section_title(ui, "LIVE PREVIEW");
        let mode = Self::preview_mode(ui, "shape_preview_open");
        notch_preview::show(ui, cfg, mode, notch_preview::Content::Plain);
        ui.add_space(18.0);

        Self::section_title(ui, "STYLE");
        let look = &mut cfg.notch.shape;
        Self::row_stacked(
            ui,
            "Starting point",
            Some(if look.preset == ShapePreset::Custom {
                "Custom — your own numbers. Pick a style to start again from one."
            } else {
                "Pick a style, then fine-tune it below."
            }),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    for preset in ShapePreset::PICKS {
                        if Self::segment(ui, preset.label(), look.preset == preset).clicked()
                            && look.preset != preset
                        {
                            look.apply_preset(preset);
                            *changed = true;
                        }
                    }
                });
            },
        );

        // Any hand-tuning turns the preset into Custom.
        let mut tuned = false;
        Self::row_stacked(
            ui,
            "Corner roundness",
            Some("Bottom corners. The pill never rounds past half its height, so the top of the scale is fully round."),
            |ui| {
                tuned |= Self::slider_line(
                    ui,
                    "Pill",
                    egui::Slider::new(&mut look.corner_radius, 0.0..=ShapeConfig::MAX_RADIUS)
                        .step_by(1.0)
                        .suffix(" px"),
                );
                tuned |= Self::slider_line(
                    ui,
                    "Panel",
                    egui::Slider::new(&mut look.corner_radius_open, 0.0..=ShapeConfig::MAX_RADIUS)
                        .step_by(1.0)
                        .suffix(" px"),
                );
            },
        );
        Self::row_stacked(
            ui,
            "Shoulders",
            Some(if cfg.notch.offset_y > 0 {
                "The curves that melt the notch into the top edge. Yours floats (General > Position), so it has none right now."
            } else {
                "The curves that melt the notch into the top edge. 0 gives square shoulders."
            }),
            |ui| {
                tuned |= Self::slider_line(
                    ui,
                    "Pill",
                    egui::Slider::new(&mut look.shoulder, 0.0..=ShapeConfig::MAX_SHOULDER)
                        .step_by(1.0)
                        .suffix(" px"),
                );
                tuned |= Self::slider_line(
                    ui,
                    "Panel",
                    egui::Slider::new(&mut look.shoulder_open, 0.0..=ShapeConfig::MAX_SHOULDER)
                        .step_by(1.0)
                        .suffix(" px"),
                );
            },
        );
        if tuned {
            look.preset = ShapePreset::Custom;
            *changed = true;
        }

        Self::section_title(ui, "FINISH");
        Self::row_stacked(
            ui,
            "Glass details",
            Some("Relative to the theme: 100% is the theme exactly as designed."),
            |ui| {
                *changed |= Self::strength_line(ui, "Outline", &mut look.outline);
                *changed |= Self::strength_line(ui, "Sheen", &mut look.sheen);
                *changed |= Self::strength_line(ui, "Shadow", &mut look.shadow);
            },
        );

        if *look != ShapeConfig::default() && ui.button("Reset to Classic").clicked() {
            *look = ShapeConfig::default();
            *changed = true;
        }
    }

    fn sec_notch_effects(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        Self::section_title(ui, "LIVE PREVIEW");
        let open_id = egui::Id::new("effect_preview_open");
        let mut open = ui.data(|d| d.get_temp::<bool>(open_id).unwrap_or(false));
        ui.horizontal(|ui| {
            for (value, label) in [(false, "Pill"), (true, "Open panel")] {
                if Self::segment(ui, label, open == value).clicked() {
                    open = value;
                }
            }
        });
        ui.data_mut(|d| d.insert_temp(open_id, open));
        ui.add_space(8.0);
        effect_preview::show(
            ui,
            &cfg.notch.border_effect,
            open,
            cfg.notch.accent,
            &cfg.notch.shape,
        );
        ui.add_space(18.0);

        Self::section_title(ui, "BORDER EFFECTS");

        let fx = &mut cfg.notch.border_effect;
        Self::row_inline(ui, "Effect", |ui| {
            egui::ComboBox::from_id_salt("notch_border_effect")
                .selected_text(fx.effect.label())
                .show_ui(ui, |ui| {
                    for effect in BorderEffect::ALL {
                        if ui
                            .selectable_value(&mut fx.effect, effect, effect.label())
                            .clicked()
                        {
                            *changed = true;
                        }
                    }
                });
            if fx.effect != BorderEffect::Off && ui.button("Preview").clicked() {
                fx.preview = fx.preview.wrapping_add(1);
                *changed = true;
            }
        });

        if fx.effect != BorderEffect::Off {
            Self::row_stacked(
                ui,
                "Plays on",
                Some("Keep the open panel calm, or let the resting pill do the showing off."),
                |ui| {
                    ui.horizontal(|ui| {
                        for scope in EffectScope::ALL {
                            if Self::segment(ui, scope.label(), fx.scope == scope).clicked()
                                && fx.scope != scope
                            {
                                fx.scope = scope;
                                *changed = true;
                            }
                        }
                    });
                },
            );
        }

        if fx.effect != BorderEffect::Off {
            Self::row_stacked(
                ui,
                "Plays",
                Some(if fx.continuous {
                    "Loops without a break, drawn at 30 frames a second to keep it light."
                } else {
                    "Once per interval. The notch does no drawing at all in between."
                }),
                |ui| {
                    ui.horizontal(|ui| {
                        for (continuous, label) in
                            [(false, "On an interval"), (true, "Continuously")]
                        {
                            if Self::segment(ui, label, fx.continuous == continuous).clicked()
                                && fx.continuous != continuous
                            {
                                fx.continuous = continuous;
                                *changed = true;
                            }
                        }
                    });
                },
            );
        }

        if fx.effect != BorderEffect::Off && !fx.continuous {
            Self::row_stacked(
                ui,
                "Play every",
                Some("Seconds from the end of one run to the start of the next."),
                |ui| {
                    if ui
                        .add(
                            egui::Slider::new(
                                &mut fx.interval_secs,
                                BorderEffectConfig::MIN_INTERVAL_SECS
                                    ..=BorderEffectConfig::MAX_INTERVAL_SECS,
                            )
                            .logarithmic(true)
                            .suffix(" s"),
                        )
                        .changed()
                    {
                        *changed = true;
                    }
                },
            );
        }

        if fx.effect != BorderEffect::Off {
            let (label, help) = if fx.continuous {
                ("Loop length", "Seconds per lap. Longer is calmer.")
            } else {
                ("Duration", "How long one run lasts.")
            };
            Self::row_stacked(ui, label, Some(help), |ui| {
                if ui
                    .add(
                        egui::Slider::new(&mut fx.duration_secs, 0.8..=8.0)
                            .step_by(0.1)
                            .suffix(" s"),
                    )
                    .changed()
                {
                    *changed = true;
                }
            });
            if fx.effect.uses_color() {
                Self::color_row(ui, "Effect colour", &mut fx.color, changed);
            }
        }
    }
}
