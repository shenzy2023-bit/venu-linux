//! Preferences settings page (Window, Startup, Storage tabs).

use std::fs;
use std::path::{Path, PathBuf};

use eframe::egui::{self, Color32, RichText};

use venu_core::config::AppConfig;
use venu_core::Language;

use super::{color_picker, filedlg, theme, PageCtx, SettingsApp, ToggleExt, ACCENT_PRESETS};

/// Largest file the page will read back as settings. A config is a few
/// kilobytes; anything past this is not one, and parsing it would only spend
/// memory to reach the same conclusion.
const MAX_IMPORT_BYTES: u64 = 1024 * 1024;

/// How long an export, import or reset keeps its result on screen. Long
/// enough to read a path, short enough that the page settles again.
const NOTE_SECONDS: f64 = 10.0;

/// Autostart is written by the platform module, never by a second ad-hoc
/// writer: this page used to emit `Exec=<path>` unquoted and without
/// `--startup`, so a path containing a space broke the entry and the quiet
/// launch marker was lost.
mod linux_autostart {
    use crate::autostart::LinuxAutostart;
    use venu_core::platform::Autostart;

    pub fn is_enabled() -> bool {
        LinuxAutostart::new().is_enabled()
    }

    pub fn registered_command() -> Option<String> {
        let exe = std::env::current_exe().ok()?;
        Some(exe.display().to_string())
    }

    pub fn enable() -> Result<(), String> {
        LinuxAutostart::new().set_enabled(true)
    }

    pub fn disable() -> Result<(), String> {
        LinuxAutostart::new().set_enabled(false)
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

        Self::divider(ui);
        Self::section_title(ui, lang.pick("BACKUP", "YEDEK"));
        ui.label(
            RichText::new(lang.pick(
                "Export writes every setting in this window to a JSON file you pick, so you \
                 can keep a copy, carry it to another machine, or read it. Import replaces the \
                 settings in force with the ones in such a file.",
                "D\u{0131}\u{015f}a aktarma bu penceredeki t\u{00fc}m ayarlar\u{0131} se\u{00e7}ti\u{011f}in bir JSON dosyas\u{0131}na yazar; bir kopya saklamak, ba\u{015f}ka bir makineye ta\u{015f}\u{0131}mak veya okumak i\u{00e7}in kullan\u{0131}l\u{0131}r. \u{0130}\u{00e7}e aktarma, y\u{00fc}r\u{00fc}rl\u{00fc}kteki ayarlar\u{0131} b\u{00f6}yle bir dosyadakilerle de\u{011f}i\u{015f}tirir.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui
                .button(lang.pick("Export\u{2026}", "D\u{0131}\u{015f}a aktar\u{2026}"))
                .on_hover_text(lang.pick(
                    "Write the current settings to a file",
                    "Ge\u{00e7}erli ayarlar\u{0131} bir dosyaya yaz",
                ))
                .clicked()
            {
                let title = lang.pick(
                    "Export Venu settings",
                    "Venu ayarlar\u{0131}n\u{0131} d\u{0131}\u{015f}a aktar",
                );
                if let Some(path) = filedlg::pick_save_json(&export_directory(), title) {
                    let note = match export_config_file(cx.cfg, &path) {
                        Ok(()) => ConfigNote::Exported(path),
                        Err(reason) => ConfigNote::ExportFailed(reason),
                    };
                    set_config_note(ui, note);
                }
            }
            if ui
                .button(lang.pick("Import\u{2026}", "\u{0130}\u{00e7}e aktar\u{2026}"))
                .on_hover_text(lang.pick(
                    "Replace the current settings with a file's",
                    "Ge\u{00e7}erli ayarlar\u{0131} bir dosyadakilerle de\u{011f}i\u{015f}tir",
                ))
                .clicked()
            {
                let title = lang.pick(
                    "Import Venu settings",
                    "Venu ayarlar\u{0131}n\u{0131} i\u{00e7}e aktar",
                );
                if let Some(path) = filedlg::pick_json_file(title) {
                    let note = match import_config_file(cx.cfg, &path) {
                        Ok(()) => {
                            *cx.changed = true;
                            *cx.recording_hotkey = None;
                            sync_text_buffer(cx);
                            apply_window_level(ui.ctx(), cx.cfg);
                            ConfigNote::Imported(path)
                        }
                        Err(err) => ConfigNote::ImportFailed(err),
                    };
                    set_config_note(ui, note);
                }
            }
        });
        Self::draw_config_note(ui, lang);

        Self::divider(ui);
        Self::section_title(ui, lang.pick("RESET", "SIFIRLA"));
        ui.label(
            RichText::new(lang.pick(
                "Puts every setting on every page back to the value Venu ships with. Your \
                 interface language is kept, so a reset cannot leave you reading a language \
                 you did not choose.",
                "Her sayfadaki t\u{00fc}m ayarlar\u{0131} Venu'nun varsay\u{0131}lan de\u{011f}erlerine d\u{00f6}nd\u{00fc}r\u{00fc}r. Aray\u{00fc}z dilin korunur; b\u{00f6}ylece s\u{0131}f\u{0131}rlama seni se\u{00e7}medi\u{011f}in bir dilde b\u{0131}rakmaz.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );
        ui.add_space(10.0);
        Self::reset_to_defaults(ui, cx, lang);
    }

    /// The reset control. Unlike every other control in this window it cannot
    /// be walked back by hand, so it arms on the first click and only acts on
    /// the second.
    fn reset_to_defaults(ui: &mut egui::Ui, cx: &mut PageCtx<'_>, lang: Language) {
        let id = egui::Id::new("prefs_reset_armed");
        let armed = ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
        if !armed {
            if ui
                .button(lang.pick("Reset to defaults", "Varsay\u{0131}lanlara d\u{00f6}n"))
                .on_hover_text(lang.pick(
                    "Puts every setting back to its default",
                    "T\u{00fc}m ayarlar\u{0131} varsay\u{0131}lan de\u{011f}erine d\u{00f6}nd\u{00fc}r\u{00fc}r",
                ))
                .clicked()
            {
                ui.data_mut(|d| d.insert_temp(id, true));
            }
            return;
        }

        ui.horizontal(|ui| {
            ui.label(
                RichText::new(lang.pick(
                    "Reset every setting? This cannot be undone.",
                    "T\u{00fc}m ayarlar s\u{0131}f\u{0131}rlans\u{0131}n m\u{0131}? Bu i\u{015f}lem geri al\u{0131}namaz.",
                ))
                .size(12.0)
                .color(Color32::from_rgb(244, 160, 92)),
            );
            if ui
                .button(lang.pick("Reset", "S\u{0131}f\u{0131}rla"))
                .clicked()
            {
                *cx.cfg = reset_config(cx.cfg);
                *cx.changed = true;
                *cx.recording_hotkey = None;
                sync_text_buffer(cx);
                apply_window_level(ui.ctx(), cx.cfg);
                ui.data_mut(|d| d.insert_temp(id, false));
                set_config_note(ui, ConfigNote::Reset);
            }
            if ui.button(lang.pick("Cancel", "Vazge\u{00e7}")).clicked() {
                ui.data_mut(|d| d.insert_temp(id, false));
            }
        });
    }

    /// The result of the last backup action: the path it touched, or what
    /// went wrong. Leaves on its own rather than needing to be dismissed.
    fn draw_config_note(ui: &mut egui::Ui, lang: Language) {
        let id = config_note_id();
        let Some((at, note)) = ui.data(|d| d.get_temp::<(f64, ConfigNote)>(id)) else {
            return;
        };
        if ui.input(|i| i.time) - at > NOTE_SECONDS {
            ui.data_mut(|d| d.remove::<(f64, ConfigNote)>(id));
            return;
        }
        ui.add_space(10.0);
        let color = if note.ok() {
            theme::text_secondary()
        } else {
            Color32::from_rgb(244, 160, 92)
        };
        ui.label(RichText::new(note.message(lang)).size(11.0).color(color));
    }
}

/// One outcome of export, import or reset, kept so it can be said in the
/// reader's language at paint time.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ConfigNote {
    /// The settings were written to this file.
    Exported(PathBuf),
    /// These settings were read from this file and are now in force.
    Imported(PathBuf),
    /// Every setting is back at its default; the language was kept.
    Reset,
    /// Nothing was written; this is why.
    ExportFailed(String),
    /// Nothing was imported; this is why.
    ImportFailed(ImportError),
}

impl ConfigNote {
    fn ok(&self) -> bool {
        !matches!(self, Self::ExportFailed(_) | Self::ImportFailed(_))
    }

    fn message(&self, lang: Language) -> String {
        match self {
            Self::Exported(path) => format!(
                "{}{}",
                lang.pick("Exported to ", "\u{015e}uraya aktar\u{0131}ld\u{0131}: "),
                path.display()
            ),
            Self::Imported(path) => format!(
                "{}{}",
                path.display(),
                lang.pick(
                    " imported; those settings are in force now.",
                    " i\u{00e7}e aktar\u{0131}ld\u{0131}; bu ayarlar art\u{0131}k y\u{00fc}r\u{00fc}rl\u{00fc}kte."
                )
            ),
            Self::Reset => lang
                .pick(
                    "All settings are back at their defaults; your language was kept.",
                    "T\u{00fc}m ayarlar varsay\u{0131}lana d\u{00f6}nd\u{00fc}; dil se\u{00e7}imin korundu.",
                )
                .to_owned(),
            Self::ExportFailed(reason) => format!(
                "{}{reason}",
                lang.pick(
                    "Export failed: ",
                    "D\u{0131}\u{015f}a aktarma ba\u{015f}ar\u{0131}s\u{0131}z: "
                )
            ),
            Self::ImportFailed(err) => format!(
                "{}{}",
                lang.pick(
                    "Import failed: ",
                    "\u{0130}\u{00e7}e aktarma ba\u{015f}ar\u{0131}s\u{0131}z: "
                ),
                err.reason(lang)
            ),
        }
    }
}

/// Why a settings file could not be imported, so the page can say it in the
/// user's language instead of echoing a bare serde message.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ImportError {
    /// Past the size a settings file could plausibly be.
    TooLarge,
    /// The file could not be opened or read.
    Unreadable(String),
    /// The JSON did not parse into a config.
    Invalid(String),
}

impl ImportError {
    fn reason(&self, lang: Language) -> String {
        match self {
            Self::TooLarge => lang
                .pick(
                    "the file is larger than 1 MiB, so it is not a settings file.",
                    "dosya 1 MiB'den b\u{00fc}y\u{00fc}k; bu bir ayar dosyas\u{0131} de\u{011f}il.",
                )
                .to_owned(),
            Self::Unreadable(err) => format!(
                "{}{err}",
                lang.pick("the file could not be read: ", "dosya okunamad\u{0131}: ")
            ),
            Self::Invalid(err) => format!(
                "{}{err}",
                lang.pick(
                    "this is not a Venu settings file: ",
                    "bu bir Venu ayar dosyas\u{0131} de\u{011f}il: "
                )
            ),
        }
    }
}

/// The folder the live settings file lives in, which is where an export
/// starts: the same place the user already keeps this configuration.
fn export_directory() -> PathBuf {
    AppConfig::config_path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The config as the text an export holds: pretty JSON, indented so a person
/// can open the file and read or amend it.
fn config_to_json(cfg: &AppConfig) -> Result<String, String> {
    serde_json::to_string_pretty(cfg).map_err(|err| err.to_string())
}

/// Write `cfg` where the user asked for it. Serialising first means a config
/// that cannot be written as JSON leaves no half-written file behind.
fn export_config_file(cfg: &AppConfig, path: &Path) -> Result<(), String> {
    let text = config_to_json(cfg)?;
    fs::write(path, text).map_err(|err| format!("{}: {err}", path.display()))
}

/// Parse a settings file and put it through the same clean-up the loader
/// applies to the config on disk, so a hand-edited file cannot install a
/// notch state the window has no control for. Unknown fields are ignored,
/// as they are for the config the app loads at launch.
fn config_from_json(text: &str) -> Result<AppConfig, ImportError> {
    let mut cfg: AppConfig =
        serde_json::from_str(text).map_err(|err| ImportError::Invalid(err.to_string()))?;
    cfg.notch.upgrade_deck();
    cfg.notch.input.clean();
    cfg.notch.clamp();
    Ok(cfg)
}

/// Read and validate a chosen file without touching any live config.
fn read_config_file(path: &Path) -> Result<AppConfig, ImportError> {
    let size = fs::metadata(path)
        .map_err(|err| ImportError::Unreadable(err.to_string()))?
        .len();
    if size > MAX_IMPORT_BYTES {
        return Err(ImportError::TooLarge);
    }
    let text = fs::read_to_string(path).map_err(|err| ImportError::Unreadable(err.to_string()))?;
    config_from_json(&text)
}

/// Replace `current` with the settings in `path`, or leave it exactly as it
/// was. The swap happens only after the file parses, so a bad file is a
/// no-op rather than a half-applied configuration.
fn import_config_file(current: &mut AppConfig, path: &Path) -> Result<(), ImportError> {
    let imported = read_config_file(path)?;
    *current = imported;
    Ok(())
}

/// The defaults with the current language carried over: a reset should not
/// silently switch the interface to a language the user did not pick.
fn reset_config(current: &AppConfig) -> AppConfig {
    AppConfig {
        language: current.language,
        ..AppConfig::default()
    }
}

/// The marquee message is edited through its own buffer; a replaced config
/// has to refresh it, or the next keystroke there writes the old text back.
fn sync_text_buffer(cx: &mut PageCtx<'_>) {
    let text = cx.cfg.text.clone();
    *cx.temp_text = text;
}

/// The window's level is pushed when the pin is clicked, not read every
/// frame, so a replaced config has to push it too.
fn apply_window_level(ctx: &egui::Context, cfg: &AppConfig) {
    ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
        if cfg.settings_window.pinned {
            egui::WindowLevel::AlwaysOnTop
        } else {
            egui::WindowLevel::Normal
        },
    ));
}

fn config_note_id() -> egui::Id {
    egui::Id::new("prefs_config_note")
}

fn set_config_note(ui: &egui::Ui, note: ConfigNote) {
    let at = ui.input(|i| i.time);
    ui.data_mut(|d| d.insert_temp(config_note_id(), (at, note)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// Sibling files under the system temp directory, unique per process, so
    /// these tests never read or write the user's real config.
    static NEXT_FILE: AtomicU64 = AtomicU64::new(1);

    fn temp_settings_path(tag: &str) -> PathBuf {
        let id = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!("venu-prefs-{tag}-{}-{id}.json", std::process::id()))
    }

    fn sample_config() -> AppConfig {
        let mut cfg = AppConfig {
            text: "Mola zaman\u{0131}".to_owned(),
            language: Language::Tr,
            thickness: 44,
            ..AppConfig::default()
        };
        cfg.notch.usage.poll_interval_secs = 90;
        cfg.notch.retract.handle_width = 120;
        cfg
    }

    /// What the page writes, the page must be able to read back: an export
    /// that loses a field would quietly rewrite the user's setup on import.
    #[test]
    fn an_exported_config_imports_back_unchanged() {
        let cfg = sample_config();
        let path = temp_settings_path("round-trip");
        export_config_file(&cfg, &path).expect("export should write");
        let text = fs::read_to_string(&path).expect("export should exist");
        assert!(
            text.lines().count() > 10,
            "an export is pretty JSON, not one line"
        );

        let mut current = AppConfig::default();
        assert_eq!(import_config_file(&mut current, &path), Ok(()));
        assert_eq!(current, cfg);

        let _ = fs::remove_file(&path);
    }

    /// Older or newer files carry fields this build does not know; refusing
    /// them would make every upgrade a one-way door.
    #[test]
    fn unknown_fields_in_a_settings_file_are_tolerated() {
        let mut text = config_to_json(&AppConfig::default()).expect("default serialises");
        text = text.replacen('{', "{\n  \"future_setting\": 42,", 1);
        assert!(text.contains("future_setting"));

        let parsed = config_from_json(&text).expect("unknown fields are ignored");
        assert_eq!(parsed, AppConfig::default());
    }

    /// A file that is not settings must leave the live config exactly as it
    /// was: a half-applied config is worse than no import at all.
    #[test]
    fn invalid_json_is_rejected_without_mutating_the_config() {
        let path = temp_settings_path("invalid");
        fs::write(&path, "{ this is not json }").expect("write fixture");
        let mut current = sample_config();
        let before = current.clone();

        let result = import_config_file(&mut current, &path);
        assert!(matches!(result, Err(ImportError::Invalid(_))));
        assert_eq!(current, before, "a rejected import changes nothing");

        let _ = fs::remove_file(&path);
    }

    /// A config is a few kilobytes. A sparse file is enough to stand in for
    /// the 80 MiB of chat log someone might pick by mistake.
    #[test]
    fn a_file_larger_than_one_mib_is_refused() {
        let path = temp_settings_path("huge");
        let file = fs::File::create(&path).expect("create fixture");
        file.set_len(MAX_IMPORT_BYTES + 1).expect("size fixture");
        drop(file);

        let mut current = sample_config();
        let before = current.clone();
        assert_eq!(
            import_config_file(&mut current, &path),
            Err(ImportError::TooLarge)
        );
        assert_eq!(current, before);

        let _ = fs::remove_file(&path);
    }

    /// Reset is the one action that rewrites the interface: it may restore
    /// every default, but not the language the user is reading it in.
    #[test]
    fn reset_keeps_the_language_and_restores_the_defaults() {
        let cfg = sample_config();
        let reset = reset_config(&cfg);

        let expected = AppConfig {
            language: Language::Tr,
            ..AppConfig::default()
        };
        assert_eq!(reset, expected);
        assert_eq!(reset.language, Language::Tr);
        assert_ne!(reset.text, cfg.text);
        assert_ne!(reset.thickness, cfg.thickness);
        assert_ne!(reset.notch.usage.poll_interval_secs, 90);
    }

    /// The status line is the only report of a backup action, so every
    /// outcome has to say something in both languages — and say where the
    /// file went, or why it did not go anywhere.
    #[test]
    fn every_backup_note_reads_in_both_languages() {
        let path = PathBuf::from("/tmp/venu-config.json");
        let notes = [
            ConfigNote::Exported(path.clone()),
            ConfigNote::Imported(path.clone()),
            ConfigNote::Reset,
            ConfigNote::ExportFailed("permission denied".to_owned()),
            ConfigNote::ImportFailed(ImportError::TooLarge),
        ];
        for note in notes {
            let en = note.message(Language::En);
            let tr = note.message(Language::Tr);
            assert!(!en.trim().is_empty(), "{note:?} has no English text");
            assert!(!tr.trim().is_empty(), "{note:?} has no Turkish text");
            assert_ne!(en, tr, "{note:?} was not translated");
        }

        assert!(ConfigNote::Exported(path)
            .message(Language::En)
            .contains("venu-config.json"));
        assert!(ConfigNote::Exported(PathBuf::from("/tmp/a.json")).ok());
        assert!(!ConfigNote::ImportFailed(ImportError::TooLarge).ok());
        assert!(!ConfigNote::ExportFailed("disk full".to_owned()).ok());
    }
}
