//! Slides settings page (Status, Wallpaper, Moving text, Stats, Timer, Calendar tabs).

use eframe::egui::{
    self, Align, Color32, Frame, Layout, Margin, RichText, Rounding, Sense, Stroke, Vec2,
};

use venu_core::config::{AppConfig, SlideKind, StatusItem};
use venu_core::Language;

use super::{
    filedlg, linux_stats, theme, wallpaper, PageCtx, SettingsApp, ToggleExt, SLIDER_LABEL_WIDTH,
};

impl SettingsApp {
    pub(super) fn tab_slides_status(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::sec_status_now(ui, cx.cfg, cx.changed);
        Self::sec_status_deck(ui, cx.cfg, cx.changed);
    }

    pub(super) fn tab_slides_wallpaper(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::sec_wallpaper(ui, cx.preview, cx.cfg, cx.changed);
    }

    pub(super) fn tab_slides_timer(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::sec_timer(ui, cx.cfg, cx.changed);
    }

    pub(super) fn tab_slides_calendar(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::sec_calendar(ui, cx.cfg, cx.changed);
    }

    /// "This slide is not in the deck. Add it" — shown on a slide's own tab
    /// when it is switched off, so setting it up never dead-ends.
    pub(super) fn deck_hint(
        ui: &mut egui::Ui,
        cfg: &mut AppConfig,
        kind: SlideKind,
        changed: &mut bool,
    ) {
        if cfg.notch.slides.contains(&kind) {
            return;
        }
        let lang = cfg.language;
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(lang.pick(
                    "This one is switched off in General \u{203A} Features.",
                    "Bu slayt Genel \u{203A} \u{00d6}zellikler alt\u{0131}nda kapal\u{0131}.",
                ))
                .size(11.0)
                .color(theme::text_secondary()),
            );
            if ui
                .small_button(lang.pick("Switch it on", "Etkinle\u{015f}tir"))
                .clicked()
            {
                cfg.notch.show_feature(kind);
                *changed = true;
            }
        });
        ui.add_space(10.0);
    }

    fn sec_timer(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        Self::deck_hint(ui, cfg, SlideKind::Timer, changed);
        let lang = cfg.language;

        Self::section_title(ui, lang.pick("RIGHT NOW", "\u{015e}\u{0130}MD\u{0130}"));
        let view = venu_core::notch::timer::view(&cfg.notch.timer);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(view.clock())
                    .font(egui::FontId::monospace(26.0))
                    .color(theme::text_primary()),
            );
            ui.add_space(8.0);
            ui.label(
                RichText::new(format!(
                    "{}{}",
                    view.phase.label_for(lang),
                    if view.running {
                        ""
                    } else {
                        lang.pick("  \u{00B7}  PAUSED", "  \u{00B7}  DURAKLATILDI")
                    }
                ))
                .font(egui::FontId::monospace(10.5))
                .color(theme::text_tertiary()),
            );
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let start = egui::Button::new(
                RichText::new(if view.running {
                    lang.pick("Pause", "Duraklat")
                } else {
                    lang.pick("Start", "Ba\u{015f}lat")
                })
                .color(theme::on_accent()),
            )
            .fill(theme::accent());
            if ui.add(start).clicked() {
                venu_core::notch::timer::toggle(&cfg.notch.timer);
            }
            if ui.button(lang.pick("Skip", "Atla")).clicked() {
                venu_core::notch::timer::skip(&cfg.notch.timer);
            }
            if ui
                .button(lang.pick("Reset", "S\u{0131}f\u{0131}rla"))
                .clicked()
            {
                venu_core::notch::timer::reset();
            }
        });
        // The readout counts down while this tab is open.
        if view.running {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(500));
        }

        Self::divider(ui);
        Self::section_title(ui, lang.pick("LENGTHS", "S\u{00dc}RELER"));
        let t = &mut cfg.notch.timer;
        let min_sfx = lang.pick(" min", " dk");
        Self::row_stacked(
            ui,
            lang.pick("Rounds", "Turlar"),
            Some(lang.pick(
                "Each round is focus then a break. After the last round comes a long break.",
                "Her tur odak ve sonras\u{0131}nda mola i\u{00e7}erir. Son turdan sonra uzun mola gelir.",
            )),
            |ui| {
                *changed |= Self::slider_line(
                    ui,
                    lang.pick("Focus", "Odak"),
                    egui::Slider::new(&mut t.focus_mins, 1..=120).suffix(min_sfx),
                );
                *changed |= Self::slider_line(
                    ui,
                    lang.pick("Break", "K\u{0131}sa mola"),
                    egui::Slider::new(&mut t.short_break_mins, 1..=30).suffix(min_sfx),
                );
                *changed |= Self::slider_line(
                    ui,
                    lang.pick("Long break", "Uzun mola"),
                    egui::Slider::new(&mut t.long_break_mins, 1..=60).suffix(min_sfx),
                );
                *changed |= Self::slider_line(
                    ui,
                    lang.pick("Rounds", "Tur say\u{0131}s\u{0131}"),
                    egui::Slider::new(&mut t.rounds, 1..=8),
                );
            },
        );
        if ui
            .toggle(
                &mut t.auto_start_breaks,
                lang.pick(
                    "Start breaks on their own",
                    "Molalar\u{0131} otomatik ba\u{015f}lat",
                ),
            )
            .changed()
        {
            *changed = true;
        }
        ui.add_space(4.0);
        ui.label(
            RichText::new(lang.pick(
                "The notch says when each round ends. Start, pause and skip from the Timer \
                 slide itself, or from here.",
                "Her turun bitiminde \u{00e7}entik bildirim verir. Zamanlay\u{0131}c\u{0131} slayt\u{0131}ndan veya buradan y\u{00f6}netebilirsin.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );
    }

    fn sec_calendar(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        use venu_core::notch::calendar::{self, Status};
        Self::deck_hint(ui, cfg, SlideKind::Calendar, changed);
        let lang = cfg.language;

        Self::section_title(ui, lang.pick("YOUR CALENDAR", "TAKV\u{0130}M\u{0130}N"));
        let cal = &mut cfg.notch.calendar;
        Self::row_stacked(
            ui,
            lang.pick("iCal link", "iCal ba\u{011f}lant\u{0131}s\u{0131}"),
            Some(lang.pick(
                "Google Calendar: Settings \u{2192} your calendar \u{2192} \u{201C}Secret address \
                 in iCal format\u{201D}. Outlook: Settings \u{2192} Calendar \u{2192} Shared \
                 calendars \u{2192} Publish, then copy the ICS link. A path to an .ics file \
                 works too.",
                "Google Takvim \u{201C}iCal bi\u{00e7}iminde gizli adres\u{201D} veya yerel bir .ics dosya yolu girebilirsin.",
            )),
            |ui| {
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut cal.source)
                            .hint_text(
                                RichText::new(
                                    "https://calendar.google.com/calendar/ical/.../basic.ics",
                                )
                                .color(theme::text_tertiary()),
                            )
                            .desired_width(f32::INFINITY),
                    )
                    .changed()
                {
                    *changed = true;
                }
            },
        );

        let status = calendar::status();
        ui.horizontal(|ui| {
            let (text, tone) = match &status {
                Status::Unset => (
                    lang.pick("Not connected", "Ba\u{011f}l\u{0131} de\u{011f}il")
                        .to_owned(),
                    theme::text_tertiary(),
                ),
                Status::Loading => (
                    lang.pick("Loading\u{2026}", "Y\u{00fc}kleniyor\u{2026}")
                        .to_owned(),
                    theme::text_secondary(),
                ),
                Status::Ready => (
                    lang.pick("Connected", "Ba\u{011f}land\u{0131}").to_owned(),
                    Color32::from_rgb(77, 219, 140),
                ),
                Status::Failed(e) => (e.clone(), Color32::from_rgb(244, 114, 114)),
            };
            let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 3.5, tone);
            ui.label(RichText::new(text).size(11.5).color(tone));
            if !cal.source.trim().is_empty()
                && ui
                    .small_button(lang.pick("Refresh now", "\u{015e}imdi yenile"))
                    .clicked()
            {
                calendar::refresh_now();
            }
        });
        if matches!(status, Status::Loading) {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(500));
        }
        ui.add_space(14.0);

        Self::row_stacked(
            ui,
            lang.pick(
                "Check for changes every",
                "Yenileme aral\u{0131}\u{011f}\u{0131}",
            ),
            None,
            |ui| {
                *changed |= ui
                    .add(
                        egui::Slider::new(&mut cal.refresh_mins, 5..=120)
                            .suffix(lang.pick(" min", " dk")),
                    )
                    .changed();
            },
        );

        let events = calendar::upcoming(calendar::now_local(), 3);
        if !events.is_empty() {
            Self::divider(ui);
            Self::section_title(ui, lang.pick("COMING UP", "YAKLA\u{015e}ANLAR"));
            for ev in events {
                let (y, m, d) = calendar::civil_from_days(ev.start.div_euclid(1440));
                let when = if ev.all_day {
                    format!(
                        "{y}-{m:02}-{d:02}  {}",
                        lang.pick("all day", "t\u{00fc}m g\u{00fc}n")
                    )
                } else {
                    let mins = ev.start.rem_euclid(1440);
                    format!("{y}-{m:02}-{d:02}  {:02}:{:02}", mins / 60, mins % 60)
                };
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(when)
                            .font(egui::FontId::monospace(11.0))
                            .color(theme::text_tertiary()),
                    );
                    ui.label(
                        RichText::new(&ev.title)
                            .size(12.5)
                            .color(theme::text_primary()),
                    );
                });
            }
        }
    }

    pub(super) fn tab_slides_marquee(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::sec_notch_marquee(ui, cx.cfg, cx.changed);
    }

    pub(super) fn page_app_stats(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        let lang = cx.cfg.language;
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs(1));

        let stats = linux_stats::snapshot();
        let ram_pct = if stats.ram_total_gb > 0.0 {
            Some((stats.ram_used_gb / stats.ram_total_gb * 100.0).clamp(0.0, 100.0))
        } else {
            None
        };
        let metrics = [
            (
                "CPU",
                Some(stats.cpu_percent),
                lang.pick("All processors", "T\u{00fc}m i\u{015f}lemciler"),
            ),
            (
                "RAM",
                ram_pct,
                lang.pick("Physical memory", "Fiziksel bellek"),
            ),
            (
                "GPU",
                stats.gpu_percent,
                lang.pick("Busiest engine across the PC", "En yo\u{011f}un GPU birimi"),
            ),
        ];

        Frame::none()
            .fill(theme::surface())
            .stroke(Stroke::new(1.0_f32, theme::divider()))
            .rounding(Rounding::same(14.0))
            .inner_margin(Margin::same(20.0))
            .show(ui, |ui| {
                ui.set_min_height(206.0);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(lang.pick("YOUR PC", "S\u{0130}STEM\u{0130}N\u{0130}Z"))
                                .size(10.0)
                                .strong()
                                .color(theme::text_tertiary()),
                        );
                        ui.label(
                            RichText::new(
                                lang.pick(
                                    "Whole-system overview",
                                    "Sistem genel bak\u{0131}\u{015f}",
                                ),
                            )
                            .size(15.0)
                            .strong()
                            .color(theme::text_primary()),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(
                                lang.pick(
                                    "UPDATES EVERY SECOND",
                                    "HER SAN\u{0130}YE G\u{00dc}NCEL",
                                ),
                            )
                            .size(9.0)
                            .strong()
                            .color(theme::text_tertiary()),
                        );
                        ui.add_space(7.0);
                        let (dot_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(7.0), Sense::hover());
                        ui.painter()
                            .circle_filled(dot_rect.center(), 3.5, theme::accent());
                    });
                });

                ui.add_space(16.0);
                ui.columns(3, |columns| {
                    for (column, (label, value, hint)) in columns.iter_mut().zip(metrics) {
                        column.label(
                            RichText::new(label)
                                .size(10.0)
                                .strong()
                                .color(theme::text_tertiary()),
                        );
                        let sample = value;
                        let rendered_value = sample
                            .map(|pct| format!("{pct:.0}%"))
                            .unwrap_or_else(|| "—".to_string());
                        column.label(
                            RichText::new(rendered_value)
                                .font(egui::FontId::new(29.0, egui::FontFamily::Monospace))
                                .strong()
                                .color(theme::text_primary()),
                        );
                        column.add_space(2.0);
                        column.label(
                            RichText::new(hint)
                                .size(10.5)
                                .color(theme::text_secondary()),
                        );
                        if let Some(pct) = sample {
                            column.add_space(8.0);
                            column.add(
                                egui::ProgressBar::new(pct / 100.0)
                                    .desired_width(column.available_width()),
                            );
                        } else {
                            column.add_space(11.0);
                            column.label(
                                RichText::new(
                                    lang.pick("Waiting for sample", "\u{00d6}rnek bekleniyor"),
                                )
                                .size(9.5)
                                .color(theme::text_tertiary()),
                            );
                        }
                    }
                });

                ui.add_space(13.0);
                ui.separator();
                ui.add_space(5.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(lang.pick("MEMORY", "BELLEK"))
                            .size(9.0)
                            .strong()
                            .color(theme::text_tertiary()),
                    );
                    let memory = if stats.ram_total_gb > 0.0 {
                        match lang {
                            Language::En => format!(
                                "{:.1} GB of {:.1} GB",
                                stats.ram_used_gb, stats.ram_total_gb
                            ),
                            Language::Tr => {
                                format!("{:.1} / {:.1} GB", stats.ram_used_gb, stats.ram_total_gb)
                            }
                        }
                    } else {
                        "—".to_string()
                    };
                    ui.label(
                        RichText::new(memory)
                            .font(egui::FontId::new(11.0, egui::FontFamily::Monospace))
                            .color(theme::text_primary()),
                    );
                    ui.add_space(18.0);
                    ui.label(
                        RichText::new(lang.pick("POWER", "G\u{00dc}\u{00c7}"))
                            .size(9.0)
                            .strong()
                            .color(theme::text_tertiary()),
                    );
                    let (power_val, power_hint) = linux_stats::power_summary(lang);
                    ui.label(
                        RichText::new(power_val)
                            .font(egui::FontId::new(11.0, egui::FontFamily::Monospace))
                            .color(theme::text_primary()),
                    );
                    ui.label(
                        RichText::new(format!("· {power_hint}"))
                            .size(10.0)
                            .color(theme::text_secondary()),
                    );
                });
            });

        ui.add_space(20.0);
        Self::section_title(
            ui,
            lang.pick("SHOW IN THE NOTCH", "\u{00c7}ENT\u{0130}KTE G\u{00d6}STER"),
        );
        let mut include_stats = cx.cfg.notch.slides.contains(&SlideKind::Stats);
        if ui
            .toggle(
                &mut include_stats,
                lang.pick(
                    "Include Stats in the notch carousel",
                    "\u{0130}statistikleri \u{00e7}entik slaytlar\u{0131}na ekle",
                ),
            )
            .changed()
        {
            cx.cfg.notch.set_stats_enabled(include_stats);
            *cx.changed = true;
        }
        let mut default_stats =
            cx.cfg.notch.default_collapsed == venu_core::config::CollapsedMode::Stats;
        if ui
            .toggle(
                &mut default_stats,
                lang.pick("Rest on Stats when the notch closes", "\u{00c7}entik kapan\u{0131}nca \u{0130}statistikler y\u{00fc}z\u{00fc}nde bekle"),
            )
            .changed()
        {
            cx.cfg.notch.set_stats_default(default_stats);
            *cx.changed = true;
        }
        ui.label(
            RichText::new(lang.pick(
                "CPU and memory cover the entire PC. GPU is the busiest physical engine after combining its process readings.",
                "CPU ve bellek t\u{00fc}m sistemi kapsar. GPU de\u{011f}eri en yo\u{011f}un GPU birimini yans\u{0131}t\u{0131}r.",
            ))
            .size(10.5)
            .color(theme::text_secondary()),
        );
    }

    fn sec_notch_marquee(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        Self::row_stacked(
            ui,
            lang.pick("Motion", "Hareket"),
            Some(lang.pick(
                "Off, the message is held still and centred instead of scrolling.",
                "Sabit se\u{00e7}ilirse mesaj kaymak yerine ortalanarak g\u{00f6}sterilir.",
            )),
            |ui| {
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(
                            cfg.marquee.scroll,
                            lang.pick("Scrolling", "Kayd\u{0131}rma"),
                        )
                        .clicked()
                        && !cfg.marquee.scroll
                    {
                        cfg.marquee.scroll = true;
                        *changed = true;
                    }
                    if ui
                        .selectable_label(!cfg.marquee.scroll, lang.pick("Hold still", "Sabit tut"))
                        .clicked()
                        && cfg.marquee.scroll
                    {
                        cfg.marquee.scroll = false;
                        *changed = true;
                    }
                });
            },
        );

        Self::row_stacked(
            ui,
            lang.pick(
                "Collapsed Pill",
                "Daralt\u{0131}lm\u{0131}\u{015f} Kaps\u{00fc}l",
            ),
            Some(lang.pick(
                "The resting notch, when this is the slide it came to rest on.",
                "Bekleme kaps\u{00fc}l\u{00fc} bu slayttayken kullan\u{0131}lan boyut.",
            )),
            |ui| {
                Self::size_pair(
                    ui,
                    &mut cfg.marquee.collapsed_width,
                    &mut cfg.marquee.collapsed_height,
                    900,
                    300,
                    changed,
                    lang,
                );
            },
        );

        Self::row_stacked(
            ui,
            lang.pick("Open Panel", "A\u{00e7}\u{0131}k Panel"),
            Some(lang.pick(
                "A long line usually wants more width and less height than a clock does.",
                "Uzun sat\u{0131}rlar genelde saatten daha geni\u{015f} ve daha al\u{00e7}ak bir panel ister.",
            )),
            |ui| {
                Self::size_pair(
                    ui,
                    &mut cfg.marquee.panel_width,
                    &mut cfg.marquee.panel_height,
                    2200,
                    900,
                    changed,
                    lang,
                );
            },
        );

        Self::row_stacked(
            ui,
            lang.pick("Type Size", "Yaz\u{0131} Boyutu"),
            Some(lang.pick(
                "Zero follows the built-in size for each state.",
                "S\u{0131}f\u{0131}r her durum i\u{00e7}in yerle\u{015f}ik boyutu kullan\u{0131}r.",
            )),
            |ui| {
                *changed |= Self::slider_line(
                    ui,
                    lang.pick("Panel", "Panel"),
                    egui::Slider::new(&mut cfg.marquee.font_size, 0.0..=120.0)
                        .step_by(0.5)
                        .custom_formatter(|v, _| Self::size_text(v, lang)),
                );
                *changed |= Self::slider_line(
                    ui,
                    lang.pick("Pill", "Kaps\u{00fc}l"),
                    egui::Slider::new(&mut cfg.marquee.pill_font_size, 0.0..=64.0)
                        .step_by(0.5)
                        .custom_formatter(|v, _| Self::size_text(v, lang)),
                );
                ui.horizontal(|ui| {
                    ui.add_space(SLIDER_LABEL_WIDTH);
                    if ui
                        .small_button(lang.pick(
                            "Reset all",
                            "T\u{00fc}m\u{00fc}n\u{00fc} s\u{0131}f\u{0131}rla",
                        ))
                        .clicked()
                    {
                        cfg.marquee = Default::default();
                        *changed = true;
                    }
                });
            },
        );

        if !cfg.notch.slides.contains(&SlideKind::Marquee) {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(lang.pick(
                        "This slide is not in the deck.",
                        "Bu slayt destede de\u{011f}il.",
                    ))
                    .size(11.0)
                    .color(theme::text_secondary()),
                );
                if ui.small_button(lang.pick("Add it", "Ekle")).clicked() {
                    cfg.notch.slides.push(SlideKind::Marquee);
                    *changed = true;
                }
            });
        }
    }

    fn sec_status_now(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        Self::section_title(ui, lang.pick("THE ONE LINE", "TEK SATIR"));
        ui.label(
            RichText::new(lang.pick(
                "One line for what you are actually doing. Not a notes app, not a backlog \u{2014} \
                 click the line inside the open notch to change it without coming here.",
                "\u{015e}u an ne yapt\u{0131}\u{011f}\u{0131}n\u{0131} belirten tek sat\u{0131}r. A\u{00e7}\u{0131}k \u{00e7}entik i\u{00e7}indeki sat\u{0131}ra t\u{0131}klayarak do\u{011f}rudan d\u{00fc}zenleyebilirsin.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );
        ui.add_space(14.0);

        Self::row_stacked(
            ui,
            lang.pick("Heading", "Ba\u{015f}l\u{0131}k"),
            Some(lang.pick(
                "Small label above the line.",
                "Sat\u{0131}r\u{0131}n \u{00fc}st\u{00fc}ndeki k\u{00fc}\u{00e7}\u{00fc}k etiket.",
            )),
            |ui| {
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut cfg.status.heading)
                            .desired_width(f32::INFINITY)
                            .hint_text(
                                RichText::new(lang.pick("TODAY", "BUG\u{00dc}N"))
                                    .color(theme::text_tertiary()),
                            ),
                    )
                    .changed()
                {
                    *changed = true;
                }
            },
        );

        Self::row_stacked(ui, lang.pick("Focus", "Odak"), None, |ui| {
            if ui
                .add(
                    egui::TextEdit::multiline(&mut cfg.status.focus)
                        .desired_width(f32::INFINITY)
                        .desired_rows(2)
                        .hint_text(
                            RichText::new(lang.pick(
                                "What are you working on?",
                                "\u{015e}u an ne \u{00fc}zerinde \u{00e7}al\u{0131}\u{015f}\u{0131}yorsun?",
                            ))
                            .color(theme::text_tertiary()),
                        ),
                )
                .changed()
            {
                *changed = true;
            }
        });
    }

    fn sec_status_deck(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        Self::section_title(ui, lang.pick("ON DECK", "SIRADA"));
        ui.label(
            RichText::new(lang.pick(
                "The short list beside it. Keep it to today.",
                "Yan\u{0131}ndaki k\u{0131}sa g\u{00f6}rev listesi.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );
        ui.add_space(10.0);

        let mut remove: Option<usize> = None;
        for (i, item) in cfg.status.items.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                if ui.toggle(&mut item.done, "").changed() {
                    *changed = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(lang.pick("Remove", "Kald\u{0131}r")).clicked() {
                        remove = Some(i);
                    }
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut item.text)
                                .desired_width(ui.available_width())
                                .hint_text(
                                    RichText::new(lang.pick(
                                        "Something else today",
                                        "Bug\u{00fc}n yap\u{0131}lacak \u{015f}ey",
                                    ))
                                    .color(theme::text_tertiary()),
                                ),
                        )
                        .changed()
                    {
                        *changed = true;
                    }
                });
            });
            ui.add_space(4.0);
        }

        if let Some(i) = remove {
            cfg.status.items.remove(i);
            *changed = true;
        }

        ui.add_space(6.0);
        if ui
            .add_enabled(
                cfg.status.items.len() < 8,
                egui::Button::new(lang.pick("Add item", "\u{00d6}\u{011f}e ekle")),
            )
            .clicked()
        {
            cfg.status.items.push(StatusItem::new(""));
            *changed = true;
        }
    }

    fn sec_wallpaper(
        ui: &mut egui::Ui,
        cache: &mut wallpaper::PreviewCache,
        cfg: &mut AppConfig,
        changed: &mut bool,
    ) {
        let lang = cfg.language;
        let panel_w = if cfg.wallpaper.panel_width > 0 {
            cfg.wallpaper.panel_width
        } else {
            cfg.notch.expanded_width
        } as f32;
        let panel_h = if cfg.wallpaper.panel_height > 0 {
            cfg.wallpaper.panel_height
        } else {
            cfg.notch.expanded_height
        } as f32;

        Self::row_stacked(
            ui,
            lang.pick("Image", "G\u{00f6}rsel"),
            Some(lang.pick(
                "PNG, JPG, BMP, GIF or WebP. Drag the preview to choose which part the open \
                 notch shows.",
                "PNG, JPG, BMP, GIF veya WebP. A\u{00e7}\u{0131}k \u{00e7}entikte g\u{00f6}r\u{00fc}necek b\u{00f6}lgeyi se\u{00e7}mek i\u{00e7}in \u{00f6}nizlemeyi s\u{00fc}r\u{00fc}kle.",
            )),
            |ui| {
                let wp = &mut cfg.wallpaper;
                let has_image = wp.has_image();
                ui.horizontal(|ui| {
                    let label = if has_image {
                        lang.pick("Change image...", "G\u{00f6}rseli de\u{011f}i\u{015f}tir...")
                    } else {
                        lang.pick("Browse for an image...", "G\u{00f6}rsel se\u{00e7}...")
                    };
                    let browse = egui::Button::new(RichText::new(label).color(theme::on_accent()))
                        .fill(theme::accent());
                    if ui.add(browse).clicked() {
                        if let Some(picked) = filedlg::pick_image(
                            &wp.path,
                            lang.pick("Choose a wallpaper", "Duvar Ka\u{011f}\u{0131}d\u{0131} Se\u{00e7}"),
                        ) {
                            wp.path = picked;
                            // A new picture invalidates the old framing.
                            wp.focus_x = 0.5;
                            wp.focus_y = 0.5;
                            wp.zoom = 1.0;
                            *changed = true;
                        }
                    }
                    if has_image {
                        if ui.button(lang.pick("Remove", "Kald\u{0131}r")).clicked() {
                            wp.path.clear();
                            *changed = true;
                        }
                        let name = std::path::Path::new(&wp.path)
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| wp.path.clone());
                        ui.add_space(4.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(name)
                                    .font(egui::FontId::monospace(11.0))
                                    .color(theme::text_tertiary()),
                            )
                            .truncate(),
                        )
                        .on_hover_text(wp.path.as_str());
                    }
                });

                ui.add_space(12.0);
                if wallpaper::preview(
                    ui,
                    cache,
                    wp,
                    panel_w / panel_h.max(1.0),
                    lang.pick(
                        "No image yet. Browse for one to see it framed here.",
                        "Hen\u{00fc}z g\u{00f6}rsel yok. Burada \u{00f6}nizlemek i\u{00e7}in bir dosya se\u{00e7}.",
                    ),
                ) {
                    *changed = true;
                }

                if has_image {
                    ui.add_space(10.0);
                    *changed |= Self::slider_line(
                        ui,
                        lang.pick("Zoom", "Yak\u{0131}nla\u{015f}t\u{0131}r"),
                        egui::Slider::new(&mut wp.zoom, 1.0..=4.0)
                            .fixed_decimals(2)
                            .suffix("x"),
                    );
                    ui.horizontal(|ui| {
                        ui.add_space(SLIDER_LABEL_WIDTH);
                        if ui
                            .small_button(lang.pick("Reset framing", "Kadraj\u{0131} s\u{0131}f\u{0131}rla"))
                            .clicked()
                        {
                            wp.focus_x = 0.5;
                            wp.focus_y = 0.5;
                            wp.zoom = 1.0;
                            *changed = true;
                        }
                    });
                }
            },
        );

        Self::row_stacked(
            ui,
            lang.pick("Panel Size", "Panel Boyutu"),
            Some(lang.pick(
                "How big the notch opens on this slide. \"auto\" follows the panel default.",
                "Bu slaytta \u{00e7}enti\u{011f}in a\u{00e7}\u{0131}lma boyutu. \"otomatik\" varsay\u{0131}lan boyutu izler.",
            )),
            |ui| {
                Self::size_pair(
                    ui,
                    &mut cfg.wallpaper.panel_width,
                    &mut cfg.wallpaper.panel_height,
                    2200,
                    900,
                    changed,
                    lang,
                );
            },
        );

        Self::row_stacked(
            ui,
            lang.pick("Caption", "Ba\u{015f}l\u{0131}k / Not"),
            Some(lang.pick(
                "Drawn over the photo, in the open panel and in the collapsed pill.",
                "A\u{00e7}\u{0131}k panel ve kapal\u{0131} kaps\u{00fc}lde foto\u{011f}raf \u{00fc}zerinde g\u{00f6}sterilir.",
            )),
            |ui| {
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut cfg.wallpaper.caption)
                            .desired_width(f32::INFINITY)
                            .hint_text(
                                RichText::new(lang.pick(
                                    "Why this is on your screen",
                                    "Neden ekran\u{0131}nda oldu\u{011f}una dair k\u{0131}sa not",
                                ))
                                .color(theme::text_tertiary()),
                            ),
                    )
                    .changed()
                {
                    *changed = true;
                }
            },
        );

        if !cfg.notch.slides.contains(&SlideKind::Wallpaper) {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(lang.pick(
                        "This slide is not in the deck.",
                        "Bu slayt destede de\u{011f}il.",
                    ))
                    .size(11.0)
                    .color(theme::text_secondary()),
                );
                if ui.small_button(lang.pick("Add it", "Ekle")).clicked() {
                    cfg.notch.slides.push(SlideKind::Wallpaper);
                    *changed = true;
                }
            });
        }
    }
}
