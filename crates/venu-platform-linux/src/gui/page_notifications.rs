//! Notifications settings page (General, Apps, Alerts, Integration tabs).

use eframe::egui::{self, Color32, Frame, Margin, Rect, RichText, Rounding, Sense, Stroke, Vec2};

use venu_core::config::AppConfig;
use venu_core::Language;

use super::{paint_glyph, theme, Glyph, NativeNotificationAction, PageCtx, SettingsApp, ToggleExt};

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
        Self::row_inline(ui, lang.pick("D-Bus listener", "D-Bus dinleyicisi"), |ui| {
            let mut enabled = cx.cfg.notch.notifications.windows_listener_enabled;
            if ui
                .toggle(&mut enabled, lang.pick("Enabled", "Etkin"))
                .changed()
            {
                cx.cfg.notch.notifications.windows_listener_enabled = enabled;
                *cx.changed = true;
                *cx.native_notification_action = Some(if enabled {
                    NativeNotificationAction::Connect
                } else {
                    NativeNotificationAction::Disconnect
                });
            }
        });
        ui.add_space(4.0);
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
            venu_core::notch::notify::update_server_allowed_apps(notes.allowed_apps.clone());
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
                venu_core::notch::notify::global_store().write().push(
                    "Venu",
                    lang.pick("This is a test", "Bu bir test bildirimi"),
                    lang.pick(
                        "Alerts from your allowed apps will look like this.",
                        "\u{0130}zinli uygulamalardan gelen uyar\u{0131}lar b\u{00f6}yle g\u{00f6}r\u{00fc}n\u{00fc}r.",
                    ),
                    venu_core::notch::notify::NotificationLevel::Info,
                    cfg.notch.notifications.toast_duration_secs,
                    &[],
                );
            }
            if ui
                .button(lang.pick("Clear all notifications", "T\u{00fc}m bildirimleri temizle"))
                .clicked()
            {
                venu_core::notch::notify::global_store().write().clear_all();
            }
        });
    }
}
