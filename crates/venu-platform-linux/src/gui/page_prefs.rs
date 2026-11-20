//! Preferences settings page (Window, Startup, Storage tabs).

use eframe::egui::{self, Color32, RichText};

use venu_core::config::AppConfig;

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
        let win = &mut cx.cfg.settings_window;

        Self::section_title(ui, "ACCENT");
        Self::row_stacked(
            ui,
            "Accent colour",
            Some("Used for switches, tabs, sliders and the selected page."),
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
                    if color_picker::color_picker_button(ui, "Custom accent", &mut win.accent)
                        .changed()
                    {
                        win.accent[3] = 1.0;
                        *cx.changed = true;
                    }
                });
            },
        );

        Self::divider(ui);
        Self::section_title(ui, "GLASS");
        Self::row_stacked(
            ui,
            "Glass strength",
            Some(
                "How frosted this window is. Lower lets more of the blurred desktop show \
                 through; higher is closer to a solid panel. Windows does the blurring, so it \
                 costs nothing while the window sits still.",
            ),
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
        Self::section_title(ui, "WINDOW");
        Self::row_inline(ui, "Float above other windows", |ui| {
            if ui
                .toggle(&mut win.pinned, "")
                .on_hover_text("Also on the pin button at the top of every page")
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
        });
        ui.label(
            RichText::new(
                "Closing the window hides it to the tray; Venu keeps running. Press Ctrl+F \
                 anywhere to search the settings.",
            )
            .size(11.0)
            .color(theme::text_secondary()),
        );
    }

    pub(super) fn tab_prefs_startup(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::section_title(ui, "STARTUP");
        let help = "Start Venu quietly in the background when you sign in to your desktop \
                    session. Writes a standard XDG autostart entry under ~/.config/autostart/venu.desktop.";
        let note_id = egui::Id::new("startup_note");
        Self::row_stacked(ui, "Launch on startup", Some(help), |ui| {
            let mut enabled = cx.cfg.launch_on_startup || linux_autostart::is_enabled();
            let check = ui
                .toggle(&mut enabled, "Start with desktop session")
                .on_hover_text("Writes ~/.config/autostart/venu.desktop");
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
                        Some("Could not update ~/.config/autostart/venu.desktop.")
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
        });
    }

    pub(super) fn tab_prefs_storage(ui: &mut egui::Ui, _cx: &mut PageCtx<'_>) {
        Self::section_title(ui, "YOUR SETTINGS");

        ui.label(
            RichText::new("Everything in this window is saved here, as soon as you change it.")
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
                .button("Copy path")
                .on_hover_text("Copy the settings file path to the clipboard")
                .clicked()
            {
                ui.ctx().copy_text(shown.clone());
            }
        });
    }
}
