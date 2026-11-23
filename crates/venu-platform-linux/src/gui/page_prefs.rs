//! Preferences settings page (Window, Startup, Storage tabs).

use eframe::egui::{self, Color32, RichText};

use venu_core::config::AppConfig;
use venu_core::Language;

use super::{color_picker, theme, PageCtx, SettingsApp, ToggleExt, ACCENT_PRESETS};

mod linux_autostart {
    use std::path::PathBuf;

    fn desktop_path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join("autostart").join("venu.desktop"))
    }

    pub fn is_enabled() -> bool {
        desktop_path().is_some_and(|p| p.exists())
    }

    pub fn registered_command() -> Option<String> {
        let exe = std::env::current_exe().ok()?;
        Some(exe.display().to_string())
    }

    pub fn enable() -> Result<(), String> {
        let path =
            desktop_path().ok_or_else(|| "cannot determine XDG config directory".to_owned())?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let exe = registered_command().unwrap_or_else(|| "venu".to_owned());
        let contents = format!(
            "[Desktop Entry]\nType=Application\nName=Venu\nExec={exe}\nX-GNOME-Autostart-enabled=true\n"
        );
        std::fs::write(&path, contents).map_err(|e| e.to_string())
    }

    pub fn disable() -> Result<(), String> {
        if let Some(path) = desktop_path() {
            if path.exists() {
                std::fs::remove_file(path).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }
}

impl SettingsApp {
    pub(super) fn tab_prefs_window(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        let lang = cx.cfg.language;

        Self::section_title(ui, lang.pick("LANGUAGE", "D\u{0130}L"));
        Self::row_inline(
            ui,
            lang.pick("Interface language", "Aray\u{00fc}z dili"),
            |ui| {
                for option in Language::ALL {
                    if Self::segment(ui, option.label(), cx.cfg.language == option).clicked()
                        && cx.cfg.language != option
                    {
                        cx.cfg.language = option;
                        *cx.changed = true;
                    }
                }
            },
        );
        ui.label(
            RichText::new(lang.pick(
                "Applies across the notch overlay, right-click menu, tray icon, and Settings window.",
                "\u{00c7}entik katman\u{0131}, sa\u{011f} t\u{0131}k men\u{00fc}s\u{00fc}, sistem tepsisi ve Ayarlar penceresinde an\u{0131}nda ge\u{00e7}erlidir.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );

        let win = &mut cx.cfg.settings_window;

        Self::divider(ui);
        Self::section_title(ui, lang.pick("ACCENT", "VURGU RENG\u{0130}"));
        Self::row_stacked(
            ui,
            lang.pick("Accent colour", "Vurgu rengi"),
            Some(lang.pick(
                "Used for switches, tabs, sliders and the selected page.",
                "Anahtarlar, sekmeler, kayd\u{0131}r\u{0131}c\u{0131}lar ve se\u{00e7}ili sayfa i\u{00e7}in kullan\u{0131}l\u{0131}r.",
            )),
            |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    for preset in ACCENT_PRESETS {
                        if Self::accent_dot(ui, preset, win.accent == preset).clicked() {
                            win.accent = preset;
                            *cx.changed = true;
                        }
                    }
                    ui.add_space(6.0);
                    if color_picker::color_picker_button(
                        ui,
                        lang.pick("Custom accent", "\u{00d6}zel vurgu"),
                        &mut win.accent,
                    )
                    .changed()
                    {
                        win.accent[3] = 1.0;
                        *cx.changed = true;
                    }
                });
            },
        );

        Self::divider(ui);
        Self::section_title(ui, lang.pick("GLASS", "CAM EFEKT\u{0130}"));
        Self::row_stacked(
            ui,
            lang.pick("Glass strength", "Cam yo\u{011f}unlu\u{011f}u"),
            Some(lang.pick(
                "How frosted this window is. Lower lets more of the blurred desktop show \
                 through; higher is closer to a solid panel. The compositor handles the blur, so \
                 it costs nothing while the window sits still.",
                "Bu pencerenin ne kadar buzlu olaca\u{011f}\u{0131}n\u{0131} belirler. D\u{00fc}\u{015f}\u{00fc}k de\u{011f}erler arka plan\u{0131} daha \u{00e7}ok g\u{00f6}sterir; y\u{00fc}ksek de\u{011f}erler daha opak bir panel verir.",
            )),
            |ui| {
                let mut pct = (win.glass * 100.0).round();
                let floor = (venu_core::config::SettingsWindowConfig::MIN_GLASS * 100.0).round();
                if ui
                    .add(
                        egui::Slider::new(&mut pct, floor..=100.0)
                            .fixed_decimals(0)
                            .suffix("%"),
                    )
                    .changed()
                {
                    win.glass = pct / 100.0;
                    *cx.changed = true;
                }
            },
        );

        Self::divider(ui);
        Self::section_title(ui, lang.pick("WINDOW", "PENCERE"));
        Self::row_inline(
            ui,
            lang.pick(
                "Float above other windows",
                "Di\u{011f}er pencerelerin \u{00fc}st\u{00fc}nde tut",
            ),
            |ui| {
                if ui
                    .toggle(&mut win.pinned, "")
                    .on_hover_text(lang.pick(
                        "Also on the pin button at the top of every page",
                        "Her sayfan\u{0131}n \u{00fc}st\u{00fc}ndeki sabitleme d\u{00fc}\u{011f}mesinde de bulunur",
                    ))
                    .changed()
                {
                    ui.ctx()
                        .send_viewport_cmd(egui::ViewportCommand::WindowLevel(if win.pinned {
                            egui::WindowLevel::AlwaysOnTop
                        } else {
                            egui::WindowLevel::Normal
                        }));
                    *cx.changed = true;
                }
            },
        );
        ui.label(
            RichText::new(lang.pick(
                "Closing Settings closes only this window; Venu keeps running in the background \
                 and stays in the tray. Press Ctrl+W to close it, Ctrl+F to search the settings.",
                "Ayarlar\u{0131} kapatmak yaln\u{0131}zca bu pencereyi kapat\u{0131}r; Venu arka planda \u{00e7}al\u{0131}\u{015f}maya ve tepside durmaya devam eder. Kapatmak i\u{00e7}in Ctrl+W, arama i\u{00e7}in Ctrl+F tu\u{015f}una bas.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );
    }

    pub(super) fn tab_prefs_startup(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        let lang = cx.cfg.language;
        Self::section_title(ui, lang.pick("STARTUP", "BA\u{015e}LANGI\u{00c7}"));
        let help = lang.pick(
            "Start Venu quietly in the background when you sign in to your desktop \
             session. Writes a standard XDG autostart entry under ~/.config/autostart/venu.desktop.",
            "Masa\u{00fc}st\u{00fc} oturumunu a\u{00e7}t\u{0131}\u{011f}\u{0131}nda Venu\u{2019}yu arka planda sessizce ba\u{015f}lat\u{0131}r. ~/.config/autostart/venu.desktop dosyas\u{0131}n\u{0131} yazar.",
        );
        let note_id = egui::Id::new("startup_note");
        Self::row_stacked(
            ui,
            lang.pick(
                "Launch on startup",
                "Oturum a\u{00e7}\u{0131}l\u{0131}\u{015f}ta ba\u{015f}lat",
            ),
            Some(help),
            |ui| {
                let mut enabled = cx.cfg.launch_on_startup || linux_autostart::is_enabled();
                let check = ui
                    .toggle(
                        &mut enabled,
                        lang.pick(
                            "Start with desktop session",
                            "Masa\u{00fc}st\u{00fc} oturumu ile ba\u{015f}lat",
                        ),
                    )
                    .on_hover_text(lang.pick(
                        "Writes ~/.config/autostart/venu.desktop",
                        "~/.config/autostart/venu.desktop dosyas\u{0131}n\u{0131} g\u{00fc}nceller",
                    ));
                if check.changed() {
                    let result = if enabled {
                        linux_autostart::enable()
                    } else {
                        linux_autostart::disable()
                    };
                    let note = match result {
                        Ok(()) => {
                            cx.cfg.launch_on_startup = enabled;
                            *cx.changed = true;
                            None
                        }
                        Err(e) => {
                            eprintln!("[settings] autostart toggle failed: {e}");
                            Some(lang.pick(
                                "Could not update ~/.config/autostart/venu.desktop.",
                                "~/.config/autostart/venu.desktop g\u{00fc}ncellenemedi.",
                            ))
                        }
                    };
                    ui.ctx().data_mut(|d| match note {
                        Some(text) => d.insert_temp(note_id, text.to_owned()),
                        None => d.remove::<String>(note_id),
                    });
                }
                if let Some(text) = ui.ctx().data(|d| d.get_temp::<String>(note_id)) {
                    ui.label(
                        RichText::new(text)
                            .size(11.0)
                            .color(Color32::from_rgb(244, 160, 92)),
                    );
                }
                if cx.cfg.launch_on_startup {
                    if let Some(cmd) = linux_autostart::registered_command() {
                        ui.label(RichText::new(cmd).size(10.5).color(theme::text_tertiary()));
                    }
                }
            },
        );
    }

    pub(super) fn tab_prefs_storage(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        let lang = cx.cfg.language;
        Self::section_title(ui, lang.pick("YOUR SETTINGS", "AYAR DOSYASI"));

        ui.label(
            RichText::new(lang.pick(
                "Everything in this window is saved here, as soon as you change it.",
                "Bu penceredeki t\u{00fc}m de\u{011f}i\u{015f}iklikler an\u{0131}nda bu dosyaya kaydedilir.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );
        ui.add_space(8.0);

        let path = AppConfig::config_path();
        let shown = path.display().to_string();
        let mut readonly = shown.as_str();
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut readonly)
                    .desired_width(ui.available_width() - 92.0)
                    .font(egui::FontId::proportional(11.0)),
            );
            if ui
                .button(lang.pick("Copy path", "Yolu kopyala"))
                .on_hover_text(lang.pick(
                    "Copy the settings file path to the clipboard",
                    "Ayar dosyas\u{0131} yolunu panoya kopyala",
                ))
                .clicked()
            {
                ui.ctx().copy_text(shown.clone());
            }
        });
    }
}
