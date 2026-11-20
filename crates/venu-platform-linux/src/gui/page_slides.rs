//! Slides settings page (Status, Wallpaper, Moving text, Stats, Timer, Calendar tabs).

use eframe::egui::{
    self, Align, Color32, Frame, Layout, Margin, RichText, Rounding, Sense, Stroke, Vec2,
};

use venu_core::config::{AppConfig, SlideKind, StatusItem};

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
    fn deck_hint(ui: &mut egui::Ui, cfg: &mut AppConfig, kind: SlideKind, changed: &mut bool) {
        if cfg.notch.slides.contains(&kind) {
            return;
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("This one is switched off in General › Features.")
                    .size(11.0)
                    .color(theme::text_secondary()),
            );
            if ui.small_button("Switch it on").clicked() {
                cfg.notch.show_feature(kind);
                *changed = true;
            }
        });
        ui.add_space(10.0);
    }

    fn sec_timer(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        Self::deck_hint(ui, cfg, SlideKind::Timer, changed);

        Self::section_title(ui, "RIGHT NOW");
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
                    view.phase.label(),
                    if view.running {
                        ""
                    } else {
                        "  \u{00B7}  PAUSED"
                    }
                ))
                .font(egui::FontId::monospace(10.5))
                .color(theme::text_tertiary()),
            );
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let start = egui::Button::new(
                RichText::new(if view.running { "Pause" } else { "Start" })
                    .color(theme::on_accent()),
            )
            .fill(theme::accent());
            if ui.add(start).clicked() {
                venu_core::notch::timer::toggle(&cfg.notch.timer);
            }
            if ui.button("Skip").clicked() {
                venu_core::notch::timer::skip(&cfg.notch.timer);
            }
            if ui.button("Reset").clicked() {
                venu_core::notch::timer::reset();
            }
        });
        // The readout counts down while this tab is open.
        if view.running {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(500));
        }

        Self::divider(ui);
        Self::section_title(ui, "LENGTHS");
        let t = &mut cfg.notch.timer;
        Self::row_stacked(
            ui,
            "Rounds",
            Some("Each round is focus then a break. After the last round comes a long break."),
            |ui| {
                *changed |= Self::slider_line(
                    ui,
                    "Focus",
                    egui::Slider::new(&mut t.focus_mins, 1..=120).suffix(" min"),
                );
                *changed |= Self::slider_line(
                    ui,
                    "Break",
                    egui::Slider::new(&mut t.short_break_mins, 1..=30).suffix(" min"),
                );
                *changed |= Self::slider_line(
                    ui,
                    "Long break",
                    egui::Slider::new(&mut t.long_break_mins, 1..=60).suffix(" min"),
                );
                *changed |=
                    Self::slider_line(ui, "Rounds", egui::Slider::new(&mut t.rounds, 1..=8));
            },
        );
        if ui
            .toggle(&mut t.auto_start_breaks, "Start breaks on their own")
            .changed()
        {
            *changed = true;
        }
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "The notch says when each round ends. Start, pause and skip from the Timer \
                 slide itself, or from here.",
            )
            .size(11.0)
            .color(theme::text_secondary()),
        );
    }

    fn sec_calendar(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        use venu_core::notch::calendar::{self, Status};
        Self::deck_hint(ui, cfg, SlideKind::Calendar, changed);

        Self::section_title(ui, "YOUR CALENDAR");
        let cal = &mut cfg.notch.calendar;
        Self::row_stacked(
            ui,
            "iCal link",
            Some(
                "Google Calendar: Settings \u{2192} your calendar \u{2192} \u{201C}Secret address \
                 in iCal format\u{201D}. Outlook: Settings \u{2192} Calendar \u{2192} Shared \
                 calendars \u{2192} Publish, then copy the ICS link. A path to an .ics file \
                 works too.",
            ),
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
                Status::Unset => ("Not connected".to_owned(), theme::text_tertiary()),
                Status::Loading => ("Loading\u{2026}".to_owned(), theme::text_secondary()),
                Status::Ready => ("Connected".to_owned(), Color32::from_rgb(77, 219, 140)),
                Status::Failed(e) => (e.clone(), Color32::from_rgb(244, 114, 114)),
            };
            let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 3.5, tone);
            ui.label(RichText::new(text).size(11.5).color(tone));
            if !cal.source.trim().is_empty() && ui.small_button("Refresh now").clicked() {
                calendar::refresh_now();
            }
        });
        if matches!(status, Status::Loading) {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(500));
        }
        ui.add_space(14.0);

        Self::row_stacked(ui, "Check for changes every", None, |ui| {
            *changed |= ui
                .add(egui::Slider::new(&mut cal.refresh_mins, 5..=120).suffix(" min"))
                .changed();
        });

        let events = calendar::upcoming(calendar::now_local(), 3);
        if !events.is_empty() {
            Self::divider(ui);
            Self::section_title(ui, "COMING UP");
            for ev in events {
                let (y, m, d) = calendar::civil_from_days(ev.start.div_euclid(1440));
                let when = if ev.all_day {
                    format!("{y}-{m:02}-{d:02}  all day")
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
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs(1));

        let stats = linux_stats::snapshot();
        let ram_pct = if stats.ram_total_gb > 0.0 {
            Some((stats.ram_used_gb / stats.ram_total_gb * 100.0).clamp(0.0, 100.0))
        } else {
            None
        };
        let metrics = [
            ("CPU", Some(stats.cpu_percent), "All processors"),
            ("RAM", ram_pct, "Physical memory"),
            ("GPU", stats.gpu_percent, "Busiest engine across the PC"),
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
                            RichText::new("YOUR PC")
                                .size(10.0)
                                .strong()
                                .color(theme::text_tertiary()),
                        );
                        ui.label(
                            RichText::new("Whole-system overview")
                                .size(15.0)
                                .strong()
                                .color(theme::text_primary()),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new("UPDATES EVERY SECOND")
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
                                RichText::new("Waiting for sample")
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
                        RichText::new("MEMORY")
                            .size(9.0)
                            .strong()
                            .color(theme::text_tertiary()),
                    );
                    let memory = if stats.ram_total_gb > 0.0 {
                        format!(
                            "{:.1} GB of {:.1} GB",
                            stats.ram_used_gb, stats.ram_total_gb
                        )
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
                        RichText::new("POWER")
                            .size(9.0)
                            .strong()
                            .color(theme::text_tertiary()),
                    );
                    let (power_val, power_hint) = linux_stats::power_summary();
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
        Self::section_title(ui, "SHOW IN THE NOTCH");
        let mut include_stats = cx.cfg.notch.slides.contains(&SlideKind::Stats);
        if ui
            .toggle(&mut include_stats, "Include Stats in the notch carousel")
            .changed()
        {
            cx.cfg.notch.set_stats_enabled(include_stats);
            *cx.changed = true;
        }
        let mut default_stats =
            cx.cfg.notch.default_collapsed == venu_core::config::CollapsedMode::Stats;
        if ui
            .toggle(&mut default_stats, "Rest on Stats when the notch closes")
            .changed()
        {
            cx.cfg.notch.set_stats_default(default_stats);
            *cx.changed = true;
        }
        ui.label(
            RichText::new(
                "CPU and memory cover the entire PC. GPU is the busiest physical engine after combining its process readings.",
            )
            .size(10.5)
            .color(theme::text_secondary()),
        );
    }

    fn sec_notch_marquee(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        Self::row_stacked(
            ui,
            "Motion",
            Some("Off, the message is held still and centred instead of scrolling."),
            |ui| {
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(cfg.marquee.scroll, "Scrolling")
                        .clicked()
                        && !cfg.marquee.scroll
                    {
                        cfg.marquee.scroll = true;
                        *changed = true;
                    }
                    if ui
                        .selectable_label(!cfg.marquee.scroll, "Hold still")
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
            "Collapsed Pill",
            Some("The resting notch, when this is the slide it came to rest on."),
            |ui| {
                Self::size_pair(
                    ui,
                    &mut cfg.marquee.collapsed_width,
                    &mut cfg.marquee.collapsed_height,
                    900,
                    300,
                    changed,
                );
            },
        );

        Self::row_stacked(
            ui,
            "Open Panel",
            Some("A long line usually wants more width and less height than a clock does."),
            |ui| {
                Self::size_pair(
                    ui,
                    &mut cfg.marquee.panel_width,
                    &mut cfg.marquee.panel_height,
                    2200,
                    900,
                    changed,
                );
            },
        );

        Self::row_stacked(
            ui,
            "Type Size",
            Some("Zero follows the built-in size for each state."),
            |ui| {
                *changed |= Self::slider_line(
                    ui,
                    "Panel",
                    egui::Slider::new(&mut cfg.marquee.font_size, 0.0..=120.0)
                        .step_by(0.5)
                        .custom_formatter(|v, _| Self::size_text(v)),
                );
                *changed |= Self::slider_line(
                    ui,
                    "Pill",
                    egui::Slider::new(&mut cfg.marquee.pill_font_size, 0.0..=64.0)
                        .step_by(0.5)
                        .custom_formatter(|v, _| Self::size_text(v)),
                );
                ui.horizontal(|ui| {
                    ui.add_space(SLIDER_LABEL_WIDTH);
                    if ui.small_button("Reset all").clicked() {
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
                    RichText::new("This slide is not in the deck.")
                        .size(11.0)
                        .color(theme::text_secondary()),
                );
                if ui.small_button("Add it").clicked() {
                    cfg.notch.slides.push(SlideKind::Marquee);
                    *changed = true;
                }
            });
        }
    }

    fn sec_status_now(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        Self::section_title(ui, "THE ONE LINE");
        ui.label(
            RichText::new(
                "One line for what you are actually doing. Not a notes app, not a backlog — \
                 click the line inside the open notch to change it without coming here.",
            )
            .size(11.0)
            .color(theme::text_secondary()),
        );
        ui.add_space(14.0);

        Self::row_stacked(ui, "Heading", Some("Small label above the line."), |ui| {
            if ui
                .add(
                    egui::TextEdit::singleline(&mut cfg.status.heading)
                        .desired_width(f32::INFINITY)
                        .hint_text(RichText::new("TODAY").color(theme::text_tertiary())),
                )
                .changed()
            {
                *changed = true;
            }
        });

        Self::row_stacked(ui, "Focus", None, |ui| {
            if ui
                .add(
                    egui::TextEdit::multiline(&mut cfg.status.focus)
                        .desired_width(f32::INFINITY)
                        .desired_rows(2)
                        .hint_text(
                            RichText::new("What are you working on?").color(theme::text_tertiary()),
                        ),
                )
                .changed()
            {
                *changed = true;
            }
        });
    }

    fn sec_status_deck(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        Self::section_title(ui, "ON DECK");
        ui.label(
            RichText::new("The short list beside it. Keep it to today.")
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
                // Right-to-left so the button claims its own width first and
                // the field takes exactly what is left. Subtracting a guessed
                // button width instead is what pushed it off the panel.
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Remove").clicked() {
                        remove = Some(i);
                    }
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut item.text)
                                .desired_width(ui.available_width())
                                .hint_text(
                                    RichText::new("Something else today")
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
        // Past about six the list stops fitting the panel and starts spilling
        // into a "+N more" line, which is a worse read than a shorter list.
        if ui
            .add_enabled(cfg.status.items.len() < 8, egui::Button::new("Add item"))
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
            "Image",
            Some(
                "PNG, JPG, BMP, GIF or WebP. Drag the preview to choose which part the open \
                 notch shows.",
            ),
            |ui| {
                let wp = &mut cfg.wallpaper;
                let has_image = wp.has_image();
                ui.horizontal(|ui| {
                    let label = if has_image {
                        "Change image..."
                    } else {
                        "Browse for an image..."
                    };
                    let browse = egui::Button::new(RichText::new(label).color(theme::on_accent()))
                        .fill(theme::accent());
                    if ui.add(browse).clicked() {
                        if let Some(picked) = filedlg::pick_image(&wp.path, "Choose a wallpaper") {
                            wp.path = picked;
                            // A new picture invalidates the old framing.
                            wp.focus_x = 0.5;
                            wp.focus_y = 0.5;
                            wp.zoom = 1.0;
                            *changed = true;
                        }
                    }
                    if has_image {
                        if ui.button("Remove").clicked() {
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
                    "No image yet. Browse for one to see it framed here.",
                ) {
                    *changed = true;
                }

                if has_image {
                    ui.add_space(10.0);
                    *changed |= Self::slider_line(
                        ui,
                        "Zoom",
                        egui::Slider::new(&mut wp.zoom, 1.0..=4.0)
                            .fixed_decimals(2)
                            .suffix("x"),
                    );
                    ui.horizontal(|ui| {
                        ui.add_space(SLIDER_LABEL_WIDTH);
                        if ui.small_button("Reset framing").clicked() {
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
            "Panel Size",
            Some("How big the notch opens on this slide. \"auto\" follows the panel default."),
            |ui| {
                Self::size_pair(
                    ui,
                    &mut cfg.wallpaper.panel_width,
                    &mut cfg.wallpaper.panel_height,
                    2200,
                    900,
                    changed,
                );
            },
        );

        Self::row_stacked(
            ui,
            "Caption",
            Some("Drawn over the photo, in the open panel and in the collapsed pill."),
            |ui| {
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut cfg.wallpaper.caption)
                            .desired_width(f32::INFINITY)
                            .hint_text(
                                RichText::new("Why this is on your screen")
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
                    RichText::new("This slide is not in the deck.")
                        .size(11.0)
                        .color(theme::text_secondary()),
                );
                if ui.small_button("Add it").clicked() {
                    cfg.notch.slides.push(SlideKind::Wallpaper);
                    *changed = true;
                }
            });
        }
    }
}
