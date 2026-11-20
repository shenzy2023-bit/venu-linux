//! General settings page (Behaviour, Size, Position, Layout tabs).

use eframe::egui::{self, RichText};

use venu_core::config::{AppConfig, NotchAlign, SlideKind};

use super::{notch_preview, theme, PageCtx, SettingsApp, ToggleExt};

impl SettingsApp {
    pub(super) fn tab_notch_behaviour(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::section_title(ui, "BEHAVIOUR");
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
        if ui
            .toggle(&mut cfg.notch.enabled, "Show the notch")
            .changed()
        {
            *changed = true;
        }
        ui.add_space(6.0);
        if ui
            .toggle(&mut cfg.notch.always_on_top, "Keep above other windows")
            .changed()
        {
            *changed = true;
        }
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Opening, closing, clicks passing through, the right-click menu, the \
                 wheel and keyboard shortcuts are all on the Controls tab.",
            )
            .size(11.0)
            .color(theme::text_secondary()),
        );

        ui.add_space(8.0);
        Self::row_inline(ui, "Default Collapsed Face", |ui| {
            let current = cfg.notch.default_collapsed;
            egui::ComboBox::from_id_salt("default_collapsed_face")
                .selected_text(current.label())
                .show_ui(ui, |ui| {
                    for mode in venu_core::config::CollapsedMode::ALL {
                        if ui
                            .selectable_value(&mut cfg.notch.default_collapsed, mode, mode.label())
                            .clicked()
                        {
                            *changed = true;
                        }
                    }
                });
        });
        ui.add_space(2.0);
        ui.label(
            RichText::new(
                "When you move your cursor away and the notch collapses, it returns to this face.",
            )
            .size(11.0)
            .color(theme::text_secondary()),
        );
    }

    fn sec_notch_size(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        Self::section_title(ui, "SIZE");

        let n = &mut cfg.notch;
        Self::row_stacked(ui, "Collapsed", Some("The resting pill."), |ui| {
            *changed |= Self::slider_line(
                ui,
                "Width",
                egui::Slider::new(&mut n.collapsed_width, 60..=900).suffix(" px"),
            );
            *changed |= Self::slider_line(
                ui,
                "Height",
                egui::Slider::new(&mut n.collapsed_height, 18..=120).suffix(" px"),
            );
        });

        Self::row_stacked(ui, "Expanded", Some("The panel it opens into."), |ui| {
            *changed |= Self::slider_line(
                ui,
                "Width",
                egui::Slider::new(&mut n.expanded_width, 320..=2200).suffix(" px"),
            );
            *changed |= Self::slider_line(
                ui,
                "Height",
                egui::Slider::new(&mut n.expanded_height, 120..=900).suffix(" px"),
            );
        });
    }

    fn sec_notch_place(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        Self::section_title(ui, "PLACEMENT");

        Self::row_inline(ui, "Monitor", |ui| {
            let monitors = Vec::<venu_core::notch::layout::Rect>::new();
            let current = cfg
                .notch
                .monitor_index
                .min(monitors.len().saturating_sub(1));
            let label = monitors
                .get(current)
                .map(|m| {
                    format!(
                        "Display {} — {}x{}",
                        current + 1,
                        m.right - m.left,
                        m.bottom - m.top
                    )
                })
                .unwrap_or_else(|| "Display 1".to_string());

            egui::ComboBox::from_id_salt("notch_monitor_combo")
                .selected_text(label)
                .show_ui(ui, |ui| {
                    for (i, m) in monitors.iter().enumerate() {
                        let text = format!(
                            "Display {} — {}x{}",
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

        Self::row_inline(ui, "Align", |ui| {
            for (align, label) in [
                (NotchAlign::Right, "Right"),
                (NotchAlign::Center, "Center"),
                (NotchAlign::Left, "Left"),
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
            "Offset",
            Some("Y of 0 fuses the notch to the bezel; anything higher lets it float."),
            |ui| {
                *changed |= Self::slider_line(
                    ui,
                    "Sideways",
                    egui::Slider::new(&mut cfg.notch.offset_x, -2000..=2000).suffix(" px"),
                );
                *changed |= Self::slider_line(
                    ui,
                    "Down",
                    egui::Slider::new(&mut cfg.notch.offset_y, 0..=1200).suffix(" px"),
                );
            },
        );
    }

    /// A "None or a slide" picker for one side of the split pill.
    fn side_picker(ui: &mut egui::Ui, id: &str, value: &mut Option<SlideKind>, changed: &mut bool) {
        let text = value.map(|k| k.label()).unwrap_or("Nothing");
        egui::ComboBox::from_id_salt(id)
            .selected_text(text)
            .show_ui(ui, |ui| {
                *changed |= ui.selectable_value(value, None, "Nothing").clicked();
                for kind in SlideKind::ALL {
                    *changed |= ui
                        .selectable_value(value, Some(kind), kind.label())
                        .clicked();
                }
            });
    }

    fn sec_notch_layout(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        Self::section_title(ui, "LIVE PREVIEW");
        notch_preview::show(
            ui,
            cfg,
            notch_preview::Mode::Pill,
            notch_preview::Content::Layout,
        );
        ui.add_space(18.0);

        Self::section_title(ui, "SPLIT PILL");
        let split = &mut cfg.notch.split;
        *changed |= ui
            .toggle(&mut split.enabled, "Show more than one thing on the pill")
            .changed();
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "The face the notch is resting on stays in the middle; pick a face for either \
                 side. A side that matches the middle hides itself.",
            )
            .size(11.0)
            .color(theme::text_secondary()),
        );
        ui.add_space(12.0);

        if split.enabled {
            Self::row_inline(ui, "Left", |ui| {
                Self::side_picker(ui, "split_left", &mut split.left, changed);
            });
            Self::row_inline(ui, "Right", |ui| {
                Self::side_picker(ui, "split_right", &mut split.right, changed);
            });
            *changed |= ui
                .toggle(
                    &mut split.open_hovered,
                    "Hovering a side opens onto that slide",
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
                    ui.label(
                        RichText::new(format!(
                            "{} is not in the carousel, so hovering it opens the main face.",
                            kind.label()
                        ))
                        .size(11.0)
                        .color(theme::text_secondary()),
                    );
                    if ui.small_button("Add it").clicked() {
                        cfg.notch.slides.push(kind);
                        *changed = true;
                    }
                });
            }
            ui.add_space(12.0);
        }

        Self::divider(ui);
        Self::section_title(ui, "SATELLITE PODS");
        let pods = &mut cfg.notch.pods;
        *changed |= ui
            .toggle(&mut pods.enabled, "Show live activities beside the notch")
            .changed();
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Small pills bud out of the notch while something is happening and merge back \
                 into it when you open the panel. They redraw at most once a second.",
            )
            .size(11.0)
            .color(theme::text_secondary()),
        );
        ui.add_space(12.0);

        if pods.enabled {
            Self::row_inline(ui, "At most", |ui| {
                for (n, label) in [(2u32, "Two"), (1u32, "One")] {
                    if Self::segment(ui, label, pods.max == n).clicked() && pods.max != n {
                        pods.max = n;
                        *changed = true;
                    }
                }
            });

            Self::row_stacked(
                ui,
                "Show a pod for",
                Some("In priority order: when more is live than fits, the first ones win. A pod never repeats a face already on the pill."),
                |ui| {
                    *changed |= ui
                        .toggle(&mut pods.agents, "Coding agents at work")
                        .changed();
                    *changed |= ui.toggle(&mut pods.timer, "A running focus timer").changed();
                    *changed |= ui
                        .toggle(&mut pods.calendar, "A meeting now or coming up")
                        .changed();
                    *changed |= ui.toggle(&mut pods.media, "Music that is playing").changed();
                },
            );

            if pods.calendar {
                Self::row_stacked(
                    ui,
                    "Meeting lead time",
                    Some("How early an upcoming event gets its pod."),
                    |ui| {
                        *changed |= ui
                            .add(
                                egui::Slider::new(&mut pods.calendar_lead_mins, 1..=60)
                                    .suffix(" min"),
                            )
                            .changed();
                    },
                );
            }

            if pods.agents {
                Self::row_stacked(
                    ui,
                    "Agents",
                    Some("Anything can report work in progress to the local webhook. Claude Code: add scripts/notch-hooks/claude-activity.ps1 as a UserPromptSubmit hook — its Stop hook already ends the pod."),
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
                            if ui.small_button("Copy").clicked() {
                                ui.ctx().copy_text(example.clone());
                            }
                        });
                    },
                );
            }
        }
    }
}
