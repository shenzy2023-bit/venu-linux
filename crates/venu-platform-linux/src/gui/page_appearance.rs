//! Appearance settings page (Style, Shape, Border effects tabs).

use eframe::egui;

use venu_core::config::{
    AppConfig, BorderEffect, BorderEffectConfig, EffectScope, NotchTheme, ShapeConfig, ShapePreset,
};
use venu_core::Language;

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
        let lang = cfg.language;
        Self::section_title(ui, lang.pick("LOOK & FEEL", "G\u{00d6}R\u{00dc}N\u{00dc}M"));

        Self::row_stacked(
            ui,
            lang.pick("Theme & Surface Style", "Tema ve Y\u{00fc}zey Stili"),
            Some(lang.pick(
                "Sets the notch panel finish — solid bezels or live glass treatments (Frosted, Transparent, Blurred, Acrylic).",
                "\u{00c7}entik y\u{00fc}zeyini belirler — mat koyu, buzlu veya cam g\u{00f6}r\u{00fc}n\u{00fc}mler.",
            )),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    for theme in NotchTheme::ALL {
                        let selected = cfg.notch.theme == theme;
                        let label = match (lang, theme) {
                            (Language::Tr, NotchTheme::Dark) => "Koyu",
                            (Language::Tr, NotchTheme::Light) => "A\u{00e7}\u{0131}k",
                            (Language::Tr, NotchTheme::Frosted) => "Buzlu",
                            (Language::Tr, NotchTheme::Transparent) => "\u{015e}effaf",
                            (Language::Tr, NotchTheme::Blurred) => "Bulan\u{0131}k",
                            (Language::Tr, NotchTheme::Acrylic) => "Akrilik",
                            (Language::En, _) => theme.label(),
                        };
                        if ui.selectable_label(selected, label).clicked() && !selected {
                            cfg.notch.theme = theme;
                            cfg.notch.surface = theme.default_surface();
                            *changed = true;
                        }
                    }
                });
            },
        );

        Self::color_row(
            ui,
            lang.pick("Accent", "Vurgu rengi"),
            &mut cfg.notch.accent,
            changed,
        );
        Self::color_row(
            ui,
            lang.pick("Panel", "Panel rengi"),
            &mut cfg.notch.surface,
            changed,
        );

        Self::row_inline(ui, lang.pick("Font", "Yaz\u{0131} tipi"), |ui| {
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
            .toggle(
                &mut cfg.notch.clock_24h,
                lang.pick("24-hour clock", "24 saat bi\u{00e7}imi"),
            )
            .changed()
        {
            *changed = true;
        }
        ui.add_space(14.0);

        Self::row_stacked(
            ui,
            lang.pick("Collapse Delay", "Kapanma Gecikmesi"),
            Some(lang.pick(
                "Grace period after the cursor leaves, so brushing past does not slam it shut.",
                "\u{0130}mle\u{00e7} ayr\u{0131}ld\u{0131}ktan sonraki bekleme s\u{00fc}resi.",
            )),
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
    fn preview_mode(ui: &mut egui::Ui, key: &str, lang: Language) -> notch_preview::Mode {
        let id = egui::Id::new(key);
        let mut open = ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
        ui.horizontal(|ui| {
            for (value, label) in [
                (false, lang.pick("Pill", "Kaps\u{00fc}l")),
                (true, lang.pick("Open panel", "A\u{00e7}\u{0131}k panel")),
            ] {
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
        let lang = cfg.language;
        Self::section_title(
            ui,
            lang.pick("LIVE PREVIEW", "CANLI \u{00d6}N\u{0130}ZLEME"),
        );
        let mode = Self::preview_mode(ui, "shape_preview_open", lang);
        notch_preview::show(ui, cfg, mode, notch_preview::Content::Plain);
        ui.add_space(18.0);

        Self::section_title(ui, lang.pick("STYLE", "ST\u{0130}L"));
        let look = &mut cfg.notch.shape;
        Self::row_stacked(
            ui,
            lang.pick(
                "Starting point",
                "Ba\u{015f}lang\u{0131}\u{00e7} tarz\u{0131}",
            ),
            Some(if look.preset == ShapePreset::Custom {
                lang.pick(
                    "Custom — your own numbers. Pick a style to start again from one.",
                    "\u{00d6}zel — kendi \u{00f6}l\u{00e7}\u{00fc}lerin. Haz\u{0131}r bir stil se\u{00e7}erek ba\u{015f}tan ba\u{015f}layabilirsin.",
                )
            } else {
                lang.pick(
                    "Pick a style, then fine-tune it below.",
                    "Bir stil se\u{00e7} ve a\u{015f}a\u{011f}\u{0131}dan ince ayar yap.",
                )
            }),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    for preset in ShapePreset::PICKS {
                        let label = match (lang, preset) {
                            (Language::Tr, ShapePreset::Classic) => "Klasik",
                            (Language::Tr, ShapePreset::Pill) => "Kaps\u{00fc}l",
                            (Language::Tr, ShapePreset::Soft) => "Yumu\u{015f}ak",
                            (Language::Tr, ShapePreset::Sharp) => "Keskin",
                            _ => preset.label(),
                        };
                        if Self::segment(ui, label, look.preset == preset).clicked()
                            && look.preset != preset
                        {
                            look.apply_preset(preset);
                            *changed = true;
                        }
                    }
                });
            },
        );

        let mut tuned = false;
        Self::row_stacked(
            ui,
            lang.pick("Corner roundness", "K\u{00f6}\u{015f}e yuvarlakl\u{0131}\u{011f}\u{0131}"),
            Some(lang.pick(
                "Bottom corners. The pill never rounds past half its height, so the top of the scale is fully round.",
                "Alt k\u{00f6}\u{015f}eler. Kaps\u{00fc}l y\u{00fc}ksekli\u{011f}inin yar\u{0131}s\u{0131}n\u{0131} ge\u{00e7}emez.",
            )),
            |ui| {
                tuned |= Self::slider_line(
                    ui,
                    lang.pick("Pill", "Kaps\u{00fc}l"),
                    egui::Slider::new(&mut look.corner_radius, 0.0..=ShapeConfig::MAX_RADIUS)
                        .step_by(1.0)
                        .suffix(" px"),
                );
                tuned |= Self::slider_line(
                    ui,
                    lang.pick("Panel", "Panel"),
                    egui::Slider::new(&mut look.corner_radius_open, 0.0..=ShapeConfig::MAX_RADIUS)
                        .step_by(1.0)
                        .suffix(" px"),
                );
            },
        );
        Self::row_stacked(
            ui,
            lang.pick("Shoulders", "Omuzlar"),
            Some(if cfg.notch.offset_y > 0 {
                lang.pick(
                    "The curves that melt the notch into the top edge. Yours floats (General > Position), so it has none right now.",
                    "\u{00c7}enti\u{011f}i \u{00fc}st kenarla birle\u{015f}tiren k\u{0131}vr\u{0131}mlar. \u{015e}u an serbest modda oldu\u{011f}u i\u{00e7}in devre d\u{0131}\u{015f}\u{0131}.",
                )
            } else {
                lang.pick(
                    "The curves that melt the notch into the top edge. 0 gives square shoulders.",
                    "\u{00c7}enti\u{011f}i \u{00fc}st kenarla birle\u{015f}tiren k\u{0131}vr\u{0131}mlar. 0 de\u{011f}eri k\u{00f6}\u{015f}eli yapar.",
                )
            }),
            |ui| {
                tuned |= Self::slider_line(
                    ui,
                    lang.pick("Pill", "Kaps\u{00fc}l"),
                    egui::Slider::new(&mut look.shoulder, 0.0..=ShapeConfig::MAX_SHOULDER)
                        .step_by(1.0)
                        .suffix(" px"),
                );
                tuned |= Self::slider_line(
                    ui,
                    lang.pick("Panel", "Panel"),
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

        Self::section_title(ui, lang.pick("FINISH", "Y\u{00dc}ZEY DETAYLARI"));
        Self::row_stacked(
            ui,
            lang.pick("Glass details", "Cam detaylar\u{0131}"),
            Some(lang.pick(
                "Relative to the theme: 100% is the theme exactly as designed.",
                "Temaya g\u{00f6}re oran: %100 varsay\u{0131}lan tema de\u{011f}eridir.",
            )),
            |ui| {
                *changed |= Self::strength_line(
                    ui,
                    lang.pick("Outline", "\u{00c7}er\u{00e7}eve"),
                    &mut look.outline,
                );
                *changed |= Self::strength_line(
                    ui,
                    lang.pick("Sheen", "Par\u{0131}lt\u{0131}"),
                    &mut look.sheen,
                );
                *changed |=
                    Self::strength_line(ui, lang.pick("Shadow", "G\u{00f6}lge"), &mut look.shadow);
            },
        );

        if *look != ShapeConfig::default()
            && ui
                .button(lang.pick("Reset to Classic", "Klasik varsay\u{0131}lana d\u{00f6}n"))
                .clicked()
        {
            *look = ShapeConfig::default();
            *changed = true;
        }
    }

    fn sec_notch_effects(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        Self::section_title(
            ui,
            lang.pick("LIVE PREVIEW", "CANLI \u{00d6}N\u{0130}ZLEME"),
        );
        let open_id = egui::Id::new("effect_preview_open");
        let mut open = ui.data(|d| d.get_temp::<bool>(open_id).unwrap_or(false));
        ui.horizontal(|ui| {
            for (value, label) in [
                (false, lang.pick("Pill", "Kaps\u{00fc}l")),
                (true, lang.pick("Open panel", "A\u{00e7}\u{0131}k panel")),
            ] {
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

        Self::section_title(ui, lang.pick("BORDER EFFECTS", "KENAR EFEKTLER\u{0130}"));

        let fx = &mut cfg.notch.border_effect;
        Self::row_inline(ui, lang.pick("Effect", "Efekt"), |ui| {
            egui::ComboBox::from_id_salt("notch_border_effect")
                .selected_text(border_effect_label(fx.effect, lang))
                .show_ui(ui, |ui| {
                    for effect in BorderEffect::ALL {
                        if ui
                            .selectable_value(
                                &mut fx.effect,
                                effect,
                                border_effect_label(effect, lang),
                            )
                            .clicked()
                        {
                            *changed = true;
                        }
                    }
                });
            if fx.effect != BorderEffect::Off
                && ui.button(lang.pick("Preview", "\u{00d6}nizle")).clicked()
            {
                fx.preview = fx.preview.wrapping_add(1);
                *changed = true;
            }
        });

        if fx.effect != BorderEffect::Off {
            Self::row_stacked(
                ui,
                lang.pick("Plays on", "Oynatma alan\u{0131}"),
                Some(lang.pick(
                    "Keep the open panel calm, or let the resting pill do the showing off.",
                    "A\u{00e7}\u{0131}k paneli sade tut veya kapal\u{0131} kaps\u{00fc}lde g\u{00f6}ster.",
                )),
                |ui| {
                    ui.horizontal(|ui| {
                        for scope in EffectScope::ALL {
                            let label = match (lang, scope) {
                                (Language::Tr, EffectScope::Always) => "Her zaman",
                                (Language::Tr, EffectScope::CollapsedOnly) => "Yaln\u{0131}z kaps\u{00fc}l",
                                (Language::Tr, EffectScope::ExpandedOnly) => "Yaln\u{0131}z a\u{00e7}\u{0131}k panel",
                                _ => scope.label(),
                            };
                            if Self::segment(ui, label, fx.scope == scope).clicked()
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
                lang.pick("Plays", "S\u{0131}kl\u{0131}k"),
                Some(if fx.continuous {
                    lang.pick(
                        "Loops without a break, drawn at 30 frames a second to keep it light.",
                        "Kesintisiz d\u{00f6}ng\u{00fc}yle oynar.",
                    )
                } else {
                    lang.pick(
                        "Once per interval. The notch does no drawing at all in between.",
                        "Belirli aral\u{0131}klarla oynar; arada ekstra \u{00e7}izim yapmaz.",
                    )
                }),
                |ui| {
                    ui.horizontal(|ui| {
                        for (continuous, label) in [
                            (false, lang.pick("On an interval", "Aral\u{0131}kl\u{0131}")),
                            (true, lang.pick("Continuously", "S\u{00fc}rekli")),
                        ] {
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
                lang.pick("Play every", "Oynatma aral\u{0131}\u{011f}\u{0131}"),
                Some(lang.pick(
                    "Seconds from the end of one run to the start of the next.",
                    "Bir oynatman\u{0131}n biti\u{015f}inden sonrakine kadar ge\u{00e7}en saniye.",
                )),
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
                (
                    lang.pick("Loop length", "D\u{00f6}ng\u{00fc} s\u{00fc}resi"),
                    lang.pick(
                        "Seconds per lap. Longer is calmer.",
                        "Tur ba\u{015f}\u{0131}na saniye.",
                    ),
                )
            } else {
                (
                    lang.pick("Duration", "S\u{00fc}re"),
                    lang.pick(
                        "How long one run lasts.",
                        "Bir oynatman\u{0131}n s\u{00fc}resi.",
                    ),
                )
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
                Self::color_row(
                    ui,
                    lang.pick("Effect colour", "Efekt rengi"),
                    &mut fx.color,
                    changed,
                );
            }
        }
    }
}

fn border_effect_label(effect: BorderEffect, lang: Language) -> &'static str {
    if lang == Language::En {
        return effect.label();
    }
    match effect {
        BorderEffect::Off => "Kapal\u{0131}",
        _ => effect.label(),
    }
}
