//! Notifications settings page (General, Apps, Alerts, Integration tabs).

use eframe::egui::{self, Color32, Frame, Margin, Rect, RichText, Rounding, Sense, Stroke, Vec2};

use venu_core::config::AppConfig;
use venu_core::Language;

use super::{paint_glyph, theme, Glyph, PageCtx, SettingsApp, ToggleExt};

/// Warm tone for caveats, matching the other Settings pages.
const CAUTION: Color32 = Color32::from_rgb(244, 160, 92);

/// The two buttons on the Notifications → Integration tab. Kept as an enum so
/// the control-socket string each one sends has one source and can be
/// asserted in a test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NotifyAction {
    Test,
    Clear,
}

impl NotifyAction {
    /// The control-socket command this button sends to the overlay.
    const fn command(self) -> &'static str {
        match self {
            Self::Test => crate::ipc::CMD_NOTIFY_TEST,
            Self::Clear => crate::ipc::CMD_NOTIFY_CLEAR,
        }
    }
}

impl SettingsApp {
    pub(super) fn tab_notif_general(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::sec_notif_general(ui, cx.cfg, cx.changed);
        Self::divider(ui);
        Self::sec_notif_windows(ui, cx);
    }

    pub(super) fn tab_notif_apps(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::sec_notif_apps(ui, cx.cfg, cx.changed);
        Self::divider(ui);
        Self::sec_notif_colors(ui, cx.cfg, cx.changed);
    }

    pub(super) fn tab_notif_alerts(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::sec_notif_alerts(ui, cx.cfg, cx.changed);
    }

    pub(super) fn tab_notif_integration(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::sec_notif_integration(ui, cx.cfg, cx.changed);
    }

    fn sec_notif_general(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        Self::section_title(
            ui,
            lang.pick("NOTIFICATIONS", "B\u{0130}LD\u{0130}R\u{0130}MLER"),
        );
        if ui
            .toggle(
                &mut cfg.notch.notifications.enabled,
                lang.pick(
                    "Show notifications in the notch",
                    "\u{00c7}entikte bildirimleri g\u{00f6}ster",
                ),
            )
            .changed()
        {
            *changed = true;
        }
        ui.add_space(4.0);
        ui.label(
            RichText::new(lang.pick(
                "When an app you allow sends a notification, the notch opens into a short alert \
                 with a glowing border, then settles back. Click the alert to read it in full.",
                "\u{0130}zinli bir uygulama bildirim g\u{00f6}nderdi\u{011f}inde \u{00e7}entik parlayan kenarl\u{0131} k\u{0131}sa bir uyar\u{0131} olarak a\u{00e7}\u{0131}l\u{0131}r.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );
    }

    fn sec_notif_windows(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        let lang = cx.cfg.language;
        Self::section_title(
            ui,
            lang.pick(
                "DESKTOP NOTIFICATIONS",
                "MASA\u{00dc}ST\u{00dc} B\u{0130}LD\u{0130}R\u{0130}MLER\u{0130}",
            ),
        );
        ui.label(
            RichText::new(lang.pick(
                "Show recent desktop notifications (via D-Bus org.freedesktop.Notifications) in the notch.",
                "Son masa\u{00fc}st\u{00fc} bildirimlerini (D-Bus org.freedesktop.Notifications \u{00fc}zerinden) \u{00e7}entikte g\u{00f6}sterir.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );
        ui.add_space(8.0);
        // There used to be a "D-Bus listener" switch here. It only wrote a
        // config field the overlay never read, so it did nothing. The monitor
        // is started by "Show notifications in the notch" above, and what this
        // row reports is the overlay's real state, read back over the control
        // socket.
        Self::row_inline(ui, lang.pick("D-Bus monitor", "D-Bus izleyicisi"), |ui| {
            let (state, color) = Self::notify_monitor_state(ui, lang);
            let (dot, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 3.5, color);
            ui.label(RichText::new(state).size(12.0).color(color));
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new(lang.pick(
                "The monitor follows \u{201c}Show notifications in the notch\u{201d} above, so \
                 there is no second switch to leave stranded. Status comes from the running \
                 overlay, which has to be running to report it.",
                "\u{0130}zleyici yukar\u{0131}daki \u{201c}\u{00c7}entikte bildirimleri \
                 g\u{00f6}ster\u{201d} anahtar\u{0131}na ba\u{011f}l\u{0131}d\u{0131}r; ayr\u{0131} \
                 bir anahtar yoktur. Durum \u{00e7}al\u{0131}\u{015f}an uygulamadan okunur, bu \
                 y\u{00fc}zden Venu'nun a\u{00e7}\u{0131}k olmas\u{0131} gerekir.",
            ))
            .size(11.0)
            .color(theme::text_tertiary()),
        );
        ui.add_space(8.0);
        ui.label(
            RichText::new(lang.pick(
                "Venu keeps the latest four in memory for this session only. Clearing them in \
                 the notch does not remove anything from your desktop, and nothing is saved to disk.",
                "Venu bu oturum i\u{00e7}in son d\u{00f6}rt bildirimi yaln\u{0131}zca bellekte tutar.",
            ))
            .size(11.0)
            .color(theme::text_tertiary()),
        );
    }

    /// Asks the running overlay for its monitor state and reports it in the
    /// user's words. The request is throttled: Settings is a separate process,
    /// so this is the only way to know whether the D-Bus monitor attached.
    fn notify_monitor_state(ui: &mut egui::Ui, lang: Language) -> (&'static str, Color32) {
        let now = ui.input(|i| i.time);
        let id = egui::Id::new("notif_monitor_status_request");
        let last = ui
            .data_mut(|d| d.get_temp::<f64>(id))
            .unwrap_or(f64::NEG_INFINITY);
        let requested = now - last >= 2.0;
        if requested {
            let _ = crate::ipc::send_control_command(crate::ipc::CMD_NOTIFY_STATUS);
            ui.data_mut(|d| d.insert_temp(id, now));
        }

        match crate::ipc::read_notify_status() {
            Some(status) if !status.notifications_enabled => (
                lang.pick(
                    "Paused \u{2014} notifications are off above",
                    "Duraklat\u{0131}ld\u{0131} \u{2014} bildirimler kapal\u{0131}",
                ),
                theme::text_tertiary(),
            ),
            Some(status) if status.monitor_connected => (
                lang.pick("Watching the session bus", "Oturum veriyolu izleniyor"),
                theme::accent(),
            ),
            Some(_) => (
                lang.pick(
                    "No session bus, or the monitor was denied",
                    "Oturum veriyolu yok veya izleyici reddedildi",
                ),
                CAUTION,
            ),
            // Nothing published yet: either the first reply is still in
            // flight, or no overlay is running to answer.
            None if requested => (
                lang.pick("Checking\u{2026}", "Denetleniyor\u{2026}"),
                theme::text_tertiary(),
            ),
            None => (
                lang.pick(
                    "Venu isn't running",
                    "Venu \u{00e7}al\u{0131}\u{015f}m\u{0131}yor",
                ),
                CAUTION,
            ),
        }
    }

    /// Sends one TRY IT button's command to the overlay and records what came
    /// back, so a failure is shown inline rather than silently ignored.
    fn run_notify_action(ui: &mut egui::Ui, lang: Language, action: NotifyAction) {
        let note = match crate::ipc::send_control_command(action.command()) {
            Ok(true) => (
                false,
                match action {
                    NotifyAction::Test => lang
                        .pick(
                            "Sent \u{2014} it should appear on the notch now.",
                            "G\u{00f6}nderildi \u{2014} \u{00e7}entikte g\u{00f6}r\u{00fc}nmelidir.",
                        )
                        .to_owned(),
                    NotifyAction::Clear => {
                        lang.pick("Cleared in the notch.", "\u{00c7}entikte temizlendi.").to_owned()
                    }
                },
            ),
            Ok(false) => (
                true,
                lang.pick(
                    "Venu isn't running. Start it, then try again.",
                    "Venu \u{00e7}al\u{0131}\u{015f}m\u{0131}yor. Ba\u{015f}lat\u{0131}p tekrar deneyin.",
                )
                .to_owned(),
            ),
            Err(err) => (true, err),
        };
        ui.data_mut(|d| d.insert_temp(Self::notify_note_id(), note));
    }

    /// Where the TRY IT buttons leave their last reply.
    fn notify_note_id() -> egui::Id {
        egui::Id::new("notif_try_it_note")
    }

    /// Names offered as one-click additions to the allowed apps.
    const SUGGESTED_APPS: [&'static str; 8] = [
        "Claude",
        "Codex",
        "Antigravity",
        "Cursor",
        "VS Code",
        "Terminal",
        "Slack",
        "Discord",
    ];

    fn sec_notif_apps(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        Self::section_title(
            ui,
            lang.pick("ALLOWED APPS", "\u{0130}Z\u{0130}NL\u{0130} UYGULAMALAR"),
        );
        ui.label(
            RichText::new(lang.pick(
                "Only these apps can open the notch. Leave the list empty to let every app \
                 through.",
                "Yaln\u{0131}zca bu uygulamalar \u{00e7}enti\u{011f}i a\u{00e7}abilir. T\u{00fc}m uygulamalar i\u{00e7}in listeyi bo\u{015f} b\u{0131}rak.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );
        ui.add_space(10.0);

        let notes = &mut cfg.notch.notifications;
        let mut edited = false;

        let mut remove = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            if notes.allowed_apps.is_empty() {
                ui.label(
                    RichText::new(
                        lang.pick("Every app is allowed", "T\u{00fc}m uygulamalara izinli"),
                    )
                    .size(12.0)
                    .color(theme::text_tertiary()),
                );
            }
            for (i, app) in notes.allowed_apps.iter().enumerate() {
                let color = notes.get_app_color(app);
                if Self::app_chip(ui, app, color, lang) {
                    remove = Some(i);
                }
            }
        });
        if let Some(i) = remove {
            notes.allowed_apps.remove(i);
            edited = true;
        }

        ui.add_space(10.0);
        let id = egui::Id::new("notif_add_app");
        let mut name = ui.data_mut(|d| d.get_temp::<String>(id).unwrap_or_default());
        ui.horizontal(|ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut name)
                    .hint_text(
                        RichText::new(lang.pick(
                            "App name, as it appears in its notifications",
                            "Bildirimlerde g\u{00f6}r\u{00fc}nen uygulama ad\u{0131}",
                        ))
                        .color(theme::text_tertiary()),
                    )
                    .desired_width(ui.available_width() - 70.0),
            );
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.button(lang.pick("Add", "Ekle")).clicked() || entered) && !name.trim().is_empty()
            {
                let new = name.trim().to_owned();
                if !notes
                    .allowed_apps
                    .iter()
                    .any(|a| a.eq_ignore_ascii_case(&new))
                {
                    notes.allowed_apps.push(new);
                    edited = true;
                }
                name.clear();
            }
        });
        ui.data_mut(|d| d.insert_temp(id, name));

        let missing: Vec<&str> = Self::SUGGESTED_APPS
            .into_iter()
            .filter(|s| !notes.allowed_apps.iter().any(|a| a.eq_ignore_ascii_case(s)))
            .collect();
        if !missing.is_empty() {
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                ui.label(
                    RichText::new(lang.pick("Suggestions", "\u{00d6}neriler"))
                        .size(11.0)
                        .color(theme::text_tertiary()),
                );
                for app in missing {
                    if ui.small_button(format!("+ {app}")).clicked() {
                        notes.allowed_apps.push(app.to_owned());
                        edited = true;
                    }
                }
            });
        }

        if edited {
            *changed = true;
        }
    }

    /// A removable chip for one allowed app. Returns true when its remove
    /// button was clicked.
    fn app_chip(ui: &mut egui::Ui, name: &str, color: [f32; 4], lang: Language) -> bool {
        let galley = ui.painter().layout_no_wrap(
            name.to_owned(),
            egui::FontId::proportional(12.0),
            theme::text_primary(),
        );
        let size = Vec2::new(galley.size().x + 48.0, 26.0);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        ui.painter().rect(
            rect,
            Rounding::same(13.0),
            theme::surface_hover(),
            Stroke::new(1.0_f32, theme::divider()),
        );
        let dot = Color32::from_rgb(
            (color[0] * 255.0) as u8,
            (color[1] * 255.0) as u8,
            (color[2] * 255.0) as u8,
        );
        ui.painter()
            .circle_filled(rect.left_center() + Vec2::new(13.0, 0.0), 4.0, dot);
        ui.painter().galley(
            egui::pos2(rect.left() + 23.0, rect.center().y - galley.size().y * 0.5),
            galley,
            theme::text_primary(),
        );
        let x = Rect::from_center_size(
            rect.right_center() - Vec2::new(13.0, 0.0),
            Vec2::splat(18.0),
        );
        let tip = match lang {
            Language::En => format!("Stop allowing {name}"),
            Language::Tr => format!("{name} iznini kald\u{0131}r"),
        };
        let response = ui
            .interact(x, ui.id().with(("chip_remove", name)), Sense::click())
            .on_hover_text(tip);
        if response.hovered() {
            ui.painter()
                .circle_filled(x.center(), 9.0, theme::surface_active());
        }
        paint_glyph(
            ui.painter(),
            Glyph::Close,
            x.center(),
            theme::text_secondary(),
        );
        response.clicked()
    }

    fn sec_notif_colors(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        Self::section_title(ui, lang.pick("APP COLOURS", "UYGULAMA RENKLER\u{0130}"));
        ui.label(
            RichText::new(lang.pick(
                "The badge and glowing border each app's alerts wear.",
                "Her uygulaman\u{0131}n uyar\u{0131}lar\u{0131}nda kullan\u{0131}lan rozet ve kenar rengi.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );
        ui.add_space(10.0);

        let notes = &mut cfg.notch.notifications;
        let apps: Vec<String> = if notes.allowed_apps.is_empty() {
            Self::SUGGESTED_APPS.iter().map(|s| s.to_string()).collect()
        } else {
            notes.allowed_apps.clone()
        };
        for app in apps {
            let mut color = notes.get_app_color(&app);
            let before = color;
            Self::color_row(ui, &app, &mut color, changed);
            if color != before {
                notes.app_colors.insert(app, color);
            }
        }
    }

    fn sec_notif_alerts(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        Self::section_title(ui, lang.pick("ALERTS", "UYARILAR"));

        Self::row_stacked(
            ui,
            lang.pick("How long an alert stays", "Uyar\u{0131} g\u{00f6}r\u{00fc}nme s\u{00fc}resi"),
            Some(lang.pick(
                "Before the notch settles back. Hovering it keeps it open.",
                "\u{00c7}enti\u{011f}in kapanmadan \u{00f6}nceki s\u{00fc}resi. \u{00dc}zerine gelmek a\u{00e7}\u{0131}k tutar.",
            )),
            |ui| {
                *changed |= ui
                    .add(
                        egui::Slider::new(
                            &mut cfg.notch.notifications.toast_duration_secs,
                            2.0..=10.0,
                        )
                        .suffix(" s")
                        .step_by(0.5),
                    )
                    .changed();
            },
        );

        Self::row_inline(
            ui,
            lang.pick("Border animation", "Kenar animasyonu"),
            |ui| {
                egui::ComboBox::from_id_salt("notif_glow_style")
                    .selected_text(cfg.notch.notifications.glow_style.label())
                    .show_ui(ui, |ui| {
                        for style in venu_core::config::NotificationGlowStyle::ALL {
                            if ui
                                .selectable_value(
                                    &mut cfg.notch.notifications.glow_style,
                                    style,
                                    style.label(),
                                )
                                .clicked()
                            {
                                *changed = true;
                            }
                        }
                    });
            },
        );

        Self::divider(ui);
        Self::section_title(ui, lang.pick("BATTERY", "P\u{0130}L"));
        let battery = &mut cfg.notch.battery;
        if ui
            .toggle(
                &mut battery.enabled,
                lang.pick(
                    "Charging and low-battery alerts",
                    "\u{015e}arj ve d\u{00fc}\u{015f}\u{00fc}k pil uyar\u{0131}lar\u{0131}",
                ),
            )
            .changed()
        {
            *changed = true;
        }
        ui.add_space(4.0);
        ui.label(
            RichText::new(lang.pick(
                "A short alert when the charger goes in or out, and when the battery runs low. \
                 Nothing happens on a PC without a battery.",
                "\u{015e}arj tak\u{0131}ld\u{0131}\u{011f}\u{0131}nda/\u{00e7}\u{0131}kar\u{0131}ld\u{0131}\u{011f}\u{0131}nda veya pil azald\u{0131}\u{011f}\u{0131}nda k\u{0131}sa bir uyar\u{0131} g\u{00f6}sterir.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );
        ui.add_space(12.0);
        ui.add_enabled_ui(battery.enabled, |ui| {
            Self::row_stacked(
                ui,
                lang.pick(
                    "Warn when the battery falls to",
                    "D\u{00fc}\u{015f}\u{00fc}k pil e\u{015f}i\u{011f}i",
                ),
                Some(lang.pick(
                    "And again at half of it.",
                    "Ve bu de\u{011f}erin yar\u{0131}s\u{0131}nda tekrar uyar\u{0131}r.",
                )),
                |ui| {
                    *changed |= ui
                        .add(egui::Slider::new(&mut battery.low_pct, 5..=50).suffix("%"))
                        .changed();
                },
            );
        });
    }

    fn sec_notif_integration(ui: &mut egui::Ui, cfg: &mut AppConfig, _changed: &mut bool) {
        let lang = cfg.language;
        Self::section_title(
            ui,
            lang.pick(
                "SEND YOUR OWN",
                "KEND\u{0130} B\u{0130}LD\u{0130}R\u{0130}M\u{0130}N\u{0130} G\u{00d6}NDER",
            ),
        );
        ui.label(
            RichText::new(lang.pick(
                "Scripts, build tools and AI agents can raise an alert by posting JSON to Venu's \
                 local address. It only listens on this PC.",
                "Betikler, derleme ara\u{00e7}lar\u{0131} ve AI ajanlar\u{0131} yerel adrese JSON g\u{00f6}ndererek uyar\u{0131} olu\u{015f}turabilir.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );
        ui.add_space(10.0);

        let url = format!(
            "http://127.0.0.1:{}/notify",
            cfg.notch.notifications.webhook_port
        );
        Self::row_inline(ui, lang.pick("Address", "Adres"), |ui| {
            if ui.small_button(lang.pick("Copy", "Kopyala")).clicked() {
                ui.ctx().copy_text(url.clone());
            }
            ui.label(
                RichText::new(&url)
                    .font(egui::FontId::monospace(11.5))
                    .color(theme::text_primary()),
            );
        });

        let example = format!(
            "curl -X POST {url} -H \"Content-Type: application/json\" \
             -d '{{\"app\":\"Build\",\"title\":\"Done\",\"body\":\"All tests passed\"}}'"
        );
        Frame::none()
            .fill(Color32::from_black_alpha(70))
            .rounding(Rounding::same(8.0))
            .inner_margin(Margin::same(10.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(
                    egui::Label::new(
                        RichText::new(&example)
                            .font(egui::FontId::monospace(10.5))
                            .color(theme::text_secondary()),
                    )
                    .wrap(),
                );
            });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui
                .small_button(lang.pick("Copy example", "\u{00d6}rne\u{011f}i kopyala"))
                .clicked()
            {
                ui.ctx().copy_text(example.clone());
            }
        });

        Self::divider(ui);
        Self::section_title(ui, lang.pick("TRY IT", "DENE"));
        ui.horizontal(|ui| {
            if ui
                .button(lang.pick("Send a test notification", "Test bildirimi g\u{00f6}nder"))
                .clicked()
            {
                Self::run_notify_action(ui, lang, NotifyAction::Test);
            }
            if ui
                .button(lang.pick("Clear all notifications", "T\u{00fc}m bildirimleri temizle"))
                .clicked()
            {
                Self::run_notify_action(ui, lang, NotifyAction::Clear);
            }
        });
        if let Some((failed, note)) =
            ui.data_mut(|d| d.get_temp::<(bool, String)>(Self::notify_note_id()))
        {
            ui.add_space(4.0);
            ui.label(RichText::new(note).size(11.0).color(if failed {
                CAUTION
            } else {
                theme::text_tertiary()
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::ControlCommand;

    /// The buttons talk to the overlay over the control socket. If a button's
    /// string stopped matching a parsed command, the click would be silently
    /// dropped by the server (it answers `err`), which is exactly the bug this
    /// page used to have.
    #[test]
    fn try_it_buttons_send_wire_commands_the_overlay_dispatches() {
        assert_eq!(NotifyAction::Test.command(), "notify-test");
        assert_eq!(NotifyAction::Clear.command(), "notify-clear");

        assert_eq!(
            ControlCommand::from_wire(NotifyAction::Test.command()),
            Some(ControlCommand::NotifyTest)
        );
        assert_eq!(
            ControlCommand::from_wire(NotifyAction::Clear.command()),
            Some(ControlCommand::NotifyClear)
        );
    }
}
