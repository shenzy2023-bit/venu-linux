mod edge;
mod features;
mod flash;
mod input;
mod notch;
mod retract;

pub use edge::*;
pub use features::*;
pub use flash::*;
pub use input::*;
pub use notch::*;
pub use retract::*;

use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Monotonic suffix keeping sibling temp files unique within a process.
static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(1);

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppConfig {
    pub text: String,
    /// Master switch for the edge marquee — the strips of scrolling text
    /// around the screen border, which are a separate overlay from the notch.
    /// Off, every strip is torn down regardless of which edges are ticked, so
    /// the edge selection is preserved for when it comes back.
    #[serde(default = "default_true")]
    pub overlay_enabled: bool,
    #[serde(default = "default_phrase_spacing")]
    pub phrase_spacing: u32,
    pub edges: EdgeSelection,
    pub padding: PaddingConfig,
    pub thickness: u32,
    pub font: FontConfig,
    pub colors: ColorConfig,
    pub animation: AnimConfig,
    pub click_through: bool,
    pub always_on_top: bool,
    pub monitor_index: usize,
    #[serde(default)]
    pub notch: NotchConfig,
    #[serde(default)]
    pub status: StatusConfig,
    #[serde(default)]
    pub wallpaper: WallpaperConfig,
    #[serde(default)]
    pub marquee: MarqueeConfig,
    #[serde(default)]
    pub flash: FlashConfig,
    /// The settings window's glass, and whether it floats above others.
    #[serde(default)]
    pub settings_window: SettingsWindowConfig,
    /// Whether Venu registers itself to start when Windows signs in. The
    /// registry side of this lives in `crate::autostart`; the entry is
    /// refreshed against this flag on every launch.
    #[serde(default)]
    pub launch_on_startup: bool,
    /// Interface language (`"en"` or `"tr"`).
    #[serde(default)]
    pub language: crate::i18n::Language,
    /// Third-party plugins: master switch, disabled ids, per-plugin settings.
    #[serde(default)]
    pub plugins: PluginConfig,
}

fn default_phrase_spacing() -> u32 {
    6
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            text: "⭐ REMINDER: Stay focused & stay hydrated! • Venu Dynamic Notch ⭐".to_string(),
            overlay_enabled: true,
            phrase_spacing: 6,
            edges: EdgeSelection::default(),
            padding: PaddingConfig::default(),
            thickness: 36,
            font: FontConfig::default(),
            colors: ColorConfig::default(),
            animation: AnimConfig::default(),
            click_through: true,
            always_on_top: true,
            monitor_index: 0,
            notch: NotchConfig::default(),
            status: StatusConfig::default(),
            wallpaper: WallpaperConfig::default(),
            marquee: MarqueeConfig::default(),
            flash: FlashConfig::default(),
            settings_window: SettingsWindowConfig::default(),
            launch_on_startup: false,
            language: crate::i18n::Language::En,
            plugins: PluginConfig::default(),
        }
    }
}

impl AppConfig {
    /// Upgrade only the old bundled/default family names. Other user-selected
    /// families stay intact, and the rest of the JSON config is untouched.
    fn migrate_font_defaults(&mut self) -> bool {
        let mut changed = false;
        if is_legacy_default_font(&self.font.family, "Segoe UI") {
            self.font.family = "Geist".to_string();
            changed = true;
        }
        if is_legacy_default_font(&self.notch.font_family, "Plus Jakarta Sans") {
            self.notch.font_family = "Geist".to_string();
            changed = true;
        }
        if is_legacy_default_font(&self.flash.font.family, "Segoe UI") {
            self.flash.font.family = "Geist".to_string();
            changed = true;
        }
        changed
    }

    pub fn config_path() -> PathBuf {
        if let Some(mut path) = app_config_directory() {
            path.push("venu");
            let _ = fs::create_dir_all(&path);
            path.push("config.json");
            path
        } else {
            PathBuf::from("config.json")
        }
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        match read_existing_config(&path) {
            Some(Ok(mut config)) => {
                let fonts = config.migrate_font_defaults();
                let deck = config.notch.upgrade_deck();
                config.notch.clamp();
                if fonts || deck {
                    config.save();
                }
                return config;
            }
            Some(Err(reason)) => {
                // Never clobber a user config we failed to parse: keep it (and a
                // recovery copy) on disk and run on defaults for this session.
                return recover_defaults_for(&path, &reason);
            }
            None => {}
        }

        // Backward compatibility fallback: check legacy movingtext path if venu doesn't exist yet
        if let Some(mut legacy_path) = app_config_directory() {
            legacy_path.push("movingtext");
            legacy_path.push("config.json");
            if let Some(Ok(mut config)) = read_existing_config(&legacy_path) {
                let _ = config.migrate_font_defaults();
                let _ = config.notch.upgrade_deck();
                config.notch.clamp();
                config.save();
                return config;
            }
        }

        let default_cfg = Self::default();
        default_cfg.save();
        default_cfg
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Ok(content) = serde_json::to_string_pretty(self) {
            if let Err(err) = write_config_atomically(&path, &content) {
                eprintln!("[venu-config] failed to write {}: {err}", path.display());
            }
        }
    }
}

/// Reads `path`, returning `None` when it does not exist and `Err` when it
/// exists but cannot be read or parsed.
fn read_existing_config(path: &Path) -> Option<Result<AppConfig, String>> {
    if !path.exists() {
        return None;
    }
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) => return Some(Err(format!("could not read the file: {err}"))),
    };
    Some(serde_json::from_str::<AppConfig>(&content).map_err(|err| format!("invalid JSON: {err}")))
}

/// Returns defaults for a session whose config file is unreadable, keeping the
/// original file (and a dated recovery copy) intact for the user to repair.
fn recover_defaults_for(path: &Path, reason: &str) -> AppConfig {
    eprintln!(
        "[venu-config] could not load {} ({reason}); keeping the existing file and using defaults for this run",
        path.display()
    );
    match backup_corrupt_config(path) {
        Some(backup) => eprintln!(
            "[venu-config] preserved a recovery copy at {}",
            backup.display()
        ),
        None => eprintln!(
            "[venu-config] could not write a recovery copy next to {}",
            path.display()
        ),
    }
    AppConfig::default()
}

/// Copies a corrupt config to `<name>.corrupt.<epoch>.bak`, refusing to
/// overwrite an existing backup from the same second.
fn backup_corrupt_config(path: &Path) -> Option<PathBuf> {
    let epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let mut backup_os = path.as_os_str().to_os_string();
    backup_os.push(format!(".corrupt.{epoch}.bak"));
    let backup = PathBuf::from(backup_os);
    if backup.exists() {
        return Some(backup);
    }
    match fs::copy(path, &backup) {
        Ok(_) => Some(backup),
        Err(_) => None,
    }
}

/// Writes `content` to `path` through a sibling temp file plus `fs::rename`, so
/// a crash or a full disk can never leave a half-written `config.json`.
fn write_config_atomically(path: &Path, content: &str) -> std::io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config.json");

    for _ in 0..8 {
        let unique = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let tmp_path = parent.join(format!("{file_name}.tmp.{}.{unique}", std::process::id()));
        let mut file = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
        {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        };

        let result = file
            .write_all(content.as_bytes())
            .and_then(|()| file.sync_all())
            .and_then(|()| fs::rename(&tmp_path, path));
        if let Err(err) = result {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
        return Ok(());
    }

    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        format!("could not create a temp file next to {}", path.display()),
    ))
}

fn is_legacy_default_font(family: &str, previous_default: &str) -> bool {
    let family = family.trim();
    family.is_empty() || family.eq_ignore_ascii_case(previous_default)
}

fn app_config_directory() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    let appdata_override = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(not(target_os = "windows"))]
    let appdata_override = None;

    app_config_directory_from(appdata_override, dirs::config_dir())
}

fn app_config_directory_from(
    appdata_override: Option<PathBuf>,
    known_folder: Option<PathBuf>,
) -> Option<PathBuf> {
    appdata_override
        .filter(|path| !path.as_os_str().is_empty())
        .or(known_folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appdata_override_is_used_before_the_known_folder() {
        let override_path = PathBuf::from("C:/test/AppData/Roaming");
        let known_folder = PathBuf::from("C:/user/AppData/Roaming");
        assert_eq!(
            app_config_directory_from(Some(override_path.clone()), Some(known_folder.clone())),
            Some(override_path)
        );
        assert_eq!(
            app_config_directory_from(Some(PathBuf::new()), Some(known_folder.clone())),
            Some(known_folder)
        );
    }

    #[test]
    fn notch_config_written_before_shape_split_and_pods_still_loads() {
        // Strip the new keys out of a current config, as an older Venu
        // would have written it, and read it back.
        let mut value = serde_json::to_value(AppConfig::default()).unwrap();
        let notch = value["notch"].as_object_mut().unwrap();
        for key in ["shape", "split", "pods"] {
            assert!(notch.remove(key).is_some(), "{key} is serialised");
        }
        let old: AppConfig = serde_json::from_value(value).unwrap();
        assert_eq!(old.notch.shape, ShapeConfig::default());
        assert_eq!(old.notch.split, SplitConfig::default());
        assert_eq!(old.notch.pods, PodsConfig::default());
        assert!(
            !old.notch.split.enabled && !old.notch.pods.enabled,
            "both are opt-in"
        );
    }

    #[test]
    fn default_shape_reproduces_the_original_silhouette() {
        // What `window.rs` drew before shapes were configurable.
        let legacy_radius = |h: f32, t: f32| {
            let pill = (h * 0.5).min(20.0);
            pill + (26.0 - pill) * t
        };
        let legacy_flare = |t: f32| 16.0 + (24.0 - 16.0) * t;
        let shape = ShapeConfig::default();
        for h in [18.0, 34.0, 40.0, 60.0, 120.0] {
            for t in [0.0, 0.25, 0.5, 1.0] {
                assert!(
                    (shape.radius_at(h, t) - legacy_radius(h, t)).abs() < 1e-4,
                    "h {h} t {t}"
                );
            }
        }
        for t in [0.0, 0.5, 1.0] {
            assert!((shape.shoulder_at(t) - legacy_flare(t)).abs() < 1e-4);
        }
        assert_eq!(
            (
                shape.outline_strength(),
                shape.sheen_strength(),
                shape.shadow_strength()
            ),
            (1.0, 1.0, 1.0)
        );
    }

    #[test]
    fn shape_numbers_are_clamped_and_presets_apply() {
        let mut shape = ShapeConfig {
            corner_radius: f32::NAN,
            corner_radius_open: 900.0,
            shoulder: -4.0,
            outline: f32::INFINITY,
            ..ShapeConfig::default()
        };
        assert_eq!(shape.radius_at(34.0, 0.0), 0.0);
        assert_eq!(shape.radius_at(34.0, 1.0), ShapeConfig::MAX_RADIUS);
        // Fused shoulders never collapse to zero (see MIN_FUSED_SHOULDER).
        assert_eq!(shape.shoulder_at(0.0), ShapeConfig::MIN_FUSED_SHOULDER);
        assert_eq!(shape.outline_strength(), 0.0);

        shape.apply_preset(ShapePreset::Pill);
        // A pill preset is fully round whatever the pill's height.
        assert_eq!(shape.radius_at(34.0, 0.0), 17.0);
        assert_eq!(shape.radius_at(80.0, 0.0), 40.0);
        shape.apply_preset(ShapePreset::Custom);
        assert_eq!(shape.preset, ShapePreset::Custom);
        assert_eq!(shape.radius_at(80.0, 0.0), 40.0, "Custom keeps the numbers");
    }

    #[test]
    fn new_font_defaults_use_geist() {
        let config = AppConfig::default();
        assert_eq!(config.font.family, "Geist");
        assert_eq!(config.notch.font_family, "Geist");
        assert_eq!(config.flash.font.family, "Geist");
    }

    #[test]
    fn font_migration_changes_only_legacy_defaults_and_round_trips() {
        let mut config = AppConfig::default();
        config.font.family = "Segoe UI".to_string();
        config.notch.font_family = "Plus Jakarta Sans".to_string();
        config.flash.font.family = "  ".to_string();

        assert!(config.migrate_font_defaults());
        assert_eq!(config.font.family, "Geist");
        assert_eq!(config.notch.font_family, "Geist");
        assert_eq!(config.flash.font.family, "Geist");

        let encoded = serde_json::to_string(&config).unwrap();
        let decoded: AppConfig = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, config);
        assert!(!config.clone().migrate_font_defaults());

        config.flash.font.family = "Segoe UI".to_string();
        assert!(config.migrate_font_defaults());
        assert_eq!(config.flash.font.family, "Geist");

        config.font.family = "Plus Jakarta Sans".to_string();
        config.notch.font_family = "Segoe UI".to_string();
        config.flash.font.family = "Arial".to_string();
        assert!(!config.migrate_font_defaults());
        assert_eq!(config.font.family, "Plus Jakarta Sans");
        assert_eq!(config.notch.font_family, "Segoe UI");
        assert_eq!(config.flash.font.family, "Arial");
    }

    #[test]
    fn old_notification_config_defaults_windows_listener_to_off() {
        let old_config = r#"{"enabled":true,"allowed_apps":["Codex"],"webhook_port":18923}"#;
        let decoded: NotificationConfig = serde_json::from_str(old_config).unwrap();
        assert!(!decoded.windows_listener_enabled);
        assert!(decoded.enabled);
        assert_eq!(decoded.allowed_apps, ["Codex"]);
    }

    #[test]
    fn stats_controls_preserve_other_slides_and_the_current_face() {
        let mut notch = NotchConfig {
            slides: vec![SlideKind::Clock, SlideKind::Media, SlideKind::Usage],
            active_slide: 1,
            ..Default::default()
        };
        notch.set_stats_enabled(true);
        assert_eq!(
            notch.slides,
            [
                SlideKind::Clock,
                SlideKind::Media,
                SlideKind::Usage,
                SlideKind::Stats
            ]
        );
        assert_eq!(notch.clamped_active(), 1);

        notch.set_stats_default(true);
        assert_eq!(notch.default_collapsed, CollapsedMode::Stats);
        assert_eq!(notch.clamped_active(), 1);
        notch.set_stats_enabled(false);
        assert_eq!(
            notch.slides,
            [SlideKind::Clock, SlideKind::Media, SlideKind::Usage]
        );
        assert_eq!(notch.default_collapsed, CollapsedMode::LastActive);
        assert_eq!(notch.clamped_active(), 1);
    }

    #[test]
    fn configs_from_before_the_controls_load_with_safe_defaults() {
        // A notch block as v0.5.2 wrote it: no input, media, shelf,
        // clipboard or deck revision, and the old scroll switch off.
        let notch = NotchConfig {
            slides: vec![SlideKind::Clock, SlideKind::Media],
            scroll_to_switch: false,
            ..Default::default()
        };
        let mut value = serde_json::to_value(&notch).unwrap();
        let object = value.as_object_mut().unwrap();
        for key in ["input", "media", "shelf", "clipboard", "deck_revision"] {
            object.remove(key);
        }
        let mut old: NotchConfig = serde_json::from_value(value).unwrap();

        assert_eq!(old.input, InputConfig::default());
        assert_eq!(old.input.open_with, OpenWith::Both);
        assert!(!old.clipboard.enabled, "clipboard history must stay opt-in");
        // The old switch keeps its meaning until a new choice is made.
        assert_eq!(old.scroll_pages(), ScrollPages::Off);
        old.input.scroll = Some(ScrollPages::OpenOnly);
        assert_eq!(old.scroll_pages(), ScrollPages::OpenOnly);

        // The Shelf appears once, and stays gone if removed afterwards.
        assert!(old.upgrade_deck());
        assert_eq!(old.deck_revision, NotchConfig::DECK_REVISION);
        assert!(old.slides.contains(&SlideKind::Shelf));
        assert!(old.slides.contains(&SlideKind::Usage));
        old.slides.retain(|s| *s != SlideKind::Shelf);
        assert!(!old.upgrade_deck());
        assert!(!old.slides.contains(&SlideKind::Shelf));
    }

    #[test]
    fn deck_revision_two_adds_usage_slide_and_opencode_provider() {
        assert_eq!(NotchConfig::DECK_REVISION, 2);

        // A revision-1 config: Usage removed, no OpenCode provider.
        let mut notch = NotchConfig {
            slides: vec![SlideKind::Clock, SlideKind::Shelf],
            deck_revision: 1,
            ..NotchConfig::default()
        };
        notch.slides.retain(|s| *s != SlideKind::Usage);
        notch
            .usage
            .providers
            .retain(|p| !p.eq_ignore_ascii_case("opencodego"));

        assert!(notch.upgrade_deck());
        assert_eq!(notch.deck_revision, 2);
        assert!(notch.slides.contains(&SlideKind::Usage));
        assert!(notch.usage.providers.iter().any(|p| p == "opencodego"));
        assert!(notch.slides.contains(&SlideKind::Shelf), "rev 1 is kept");

        // Removing both afterwards is respected: upgrades run only once.
        notch.slides.retain(|s| *s != SlideKind::Usage);
        notch.usage.providers.retain(|p| p != "opencodego");
        assert!(!notch.upgrade_deck());
        assert!(!notch.slides.contains(&SlideKind::Usage));
        assert!(!notch.usage.providers.iter().any(|p| p == "opencodego"));

        // An `opencode` alias already present must not be duplicated.
        let mut aliased = NotchConfig {
            deck_revision: 1,
            ..NotchConfig::default()
        };
        aliased
            .usage
            .providers
            .retain(|p| p != "opencodego" && p != "opencode");
        aliased.usage.providers.push("opencode".to_string());
        assert!(aliased.upgrade_deck());
        assert_eq!(
            aliased
                .usage
                .providers
                .iter()
                .filter(
                    |p| p.eq_ignore_ascii_case("opencode") || p.eq_ignore_ascii_case("opencodego")
                )
                .count(),
            1
        );
    }

    #[test]
    fn a_fresh_deck_has_the_shelf_but_not_the_clipboard() {
        let notch = NotchConfig::default();
        assert!(notch.slides.contains(&SlideKind::Shelf));
        assert!(!notch.slides.contains(&SlideKind::Clipboard));
        assert_eq!(notch.deck_revision, NotchConfig::DECK_REVISION);
    }

    #[test]
    fn the_shelf_pins_each_path_once_and_has_a_ceiling() {
        let mut shelf = ShelfConfig::default();
        assert!(shelf.pin(r"C:\Tools\build.bat"));
        assert!(!shelf.pin(r"c:\tools\BUILD.bat"), "same path, other case");
        assert!(!shelf.pin("   "));
        for i in 0..ShelfConfig::MAX_ITEMS {
            shelf.pin(&format!(r"C:\file{i}.txt"));
        }
        assert_eq!(shelf.items.len(), ShelfConfig::MAX_ITEMS);
    }

    #[test]
    fn the_notch_always_keeps_a_way_to_close() {
        let mut input = InputConfig {
            close_on_esc: false,
            close_on_outside_click: false,
            close_on_leave: false,
            ..Default::default()
        };
        input.clean();
        assert!(input.close_on_outside_click);
    }

    #[test]
    fn wheel_switches_map_to_where_scrolling_works() {
        assert!(ScrollPages::from_parts(true, false).applies(false));
        assert!(!ScrollPages::from_parts(true, false).applies(true));
        assert!(ScrollPages::from_parts(false, true).applies(true));
        assert!(!ScrollPages::from_parts(false, false).applies(true));
        assert_eq!(ScrollPages::from_parts(true, true), ScrollPages::Always);
    }

    #[test]
    fn reset_controls_restores_behaviour_but_keeps_shortcuts() {
        let mut input = InputConfig {
            open_with: OpenWith::Hover,
            close_on_leave: false,
            menu_on_pill: false,
            mouse_trigger: MouseTrigger::CtrlClick,
            hotkey_toggle: Some(Hotkey::ctrl_alt("J")),
            ..InputConfig::default()
        };
        input.reset_behaviour();
        assert_eq!(input.open_with, OpenWith::Both);
        assert!(input.close_on_leave && input.menu_on_pill);
        assert_eq!(input.mouse_trigger, MouseTrigger::Off);
        assert_eq!(input.hotkey_toggle, Some(Hotkey::ctrl_alt("J")));
    }

    #[test]
    fn deck_order_lists_every_feature_and_follows_the_deck() {
        let mut notch = NotchConfig {
            slides: vec![SlideKind::Media, SlideKind::Clock],
            ..NotchConfig::default()
        };
        let order = notch.deck_order();
        assert_eq!(order.len(), SlideKind::ALL.len());
        assert_eq!(&order[..2], &[SlideKind::Media, SlideKind::Clock]);

        // A hidden feature keeps its remembered place between two that are on.
        notch.slide_order = vec![SlideKind::Clock, SlideKind::Timer, SlideKind::Media];
        notch.slides = vec![SlideKind::Clock, SlideKind::Media];
        assert_eq!(
            &notch.deck_order()[..3],
            &[SlideKind::Clock, SlideKind::Timer, SlideKind::Media]
        );

        // The deck's own order wins for features that are on.
        notch.slides = vec![SlideKind::Media, SlideKind::Clock];
        assert_eq!(
            &notch.deck_order()[..3],
            &[SlideKind::Media, SlideKind::Timer, SlideKind::Clock]
        );
    }

    #[test]
    fn set_deck_keeps_the_resting_face_and_never_empties() {
        let mut notch = NotchConfig {
            slides: vec![SlideKind::Clock, SlideKind::Media],
            active_slide: 1,
            ..NotchConfig::default()
        };
        let order = vec![SlideKind::Media, SlideKind::Timer, SlideKind::Clock];
        assert!(notch.set_deck(order.clone(), |k| k != SlideKind::Timer));
        assert_eq!(notch.slides, vec![SlideKind::Media, SlideKind::Clock]);
        assert_eq!(notch.active_slide, 0, "still resting on Now Playing");
        assert!(!notch.set_deck(order, |_| false));
        assert_eq!(notch.slides.len(), 2, "an empty deck is refused");
    }

    #[test]
    fn usage_config_defaults_and_clamps_poll_interval() {
        let mut value = serde_json::to_value(AppConfig::default()).unwrap();
        let notch = value["notch"].as_object_mut().unwrap();
        notch.remove("usage");
        let mut decoded: AppConfig = serde_json::from_value(value).unwrap();
        assert_eq!(decoded.notch.usage, UsageConfig::default());
        assert!(decoded.notch.usage.codexbar_enabled);
        assert_eq!(decoded.notch.usage.poll_interval_secs, 60);
        assert_eq!(
            decoded.notch.usage.providers,
            vec!["claude", "codex", "antigravity", "opencodego"]
        );

        decoded.notch.usage.poll_interval_secs = 2;
        decoded.notch.clamp();
        assert_eq!(decoded.notch.usage.poll_interval_secs, 15);

        decoded.notch.usage.poll_interval_secs = 99999;
        decoded.notch.clamp();
        assert_eq!(decoded.notch.usage.poll_interval_secs, 3600);
    }

    #[test]
    fn language_defaults_to_en_and_round_trips() {
        let mut value = serde_json::to_value(AppConfig::default()).unwrap();
        let root = value.as_object_mut().unwrap();
        assert_eq!(root.remove("language"), Some(serde_json::json!("en")));
        let decoded: AppConfig = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(decoded.language, crate::i18n::Language::En);

        let mut tr_value = value;
        tr_value.as_object_mut().unwrap().insert(
            "language".to_string(),
            serde_json::Value::String("tr".to_string()),
        );
        let tr_cfg: AppConfig = serde_json::from_value(tr_value).unwrap();
        assert_eq!(tr_cfg.language, crate::i18n::Language::Tr);
    }

    #[test]
    fn configs_written_before_plugins_existed_load_with_plugins_enabled() {
        let mut value = serde_json::to_value(AppConfig::default()).unwrap();
        let root = value.as_object_mut().unwrap();
        assert!(
            root.remove("plugins").is_some(),
            "plugins are serialised today"
        );

        // The old file: everything else, no `plugins` key at all.
        let decoded: AppConfig = serde_json::from_value(value).unwrap();
        assert_eq!(decoded.plugins, PluginConfig::default());
        assert!(decoded.plugins.enabled, "plugins default to on");
        assert!(decoded.plugins.disabled_ids.is_empty());
        assert!(decoded.plugins.settings.is_empty());

        // The next save writes the block back.
        let saved = serde_json::to_value(&decoded).unwrap();
        assert!(saved.get("plugins").is_some());

        // A file that already has the block keeps every answer.
        let mut custom = AppConfig::default();
        custom.plugins.enabled = false;
        custom.plugins.disabled_ids = vec!["weather".to_string()];
        custom.plugins.settings.insert(
            "music".to_string(),
            std::collections::BTreeMap::from([("source".to_string(), serde_json::json!("local"))]),
        );
        let round_trip: AppConfig =
            serde_json::from_str(&serde_json::to_string(&custom).unwrap()).unwrap();
        assert_eq!(round_trip.plugins, custom.plugins);
    }

    fn scratch_config_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "venu-config-{label}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn atomic_save_replaces_the_file_and_leaves_no_temp_leftovers() {
        let base = scratch_config_dir("atomic");
        let path = base.join("venu").join("config.json");

        write_config_atomically(&path, r#"{"round":1}"#).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), r#"{"round":1}"#);

        write_config_atomically(&path, r#"{"round":2}"#).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), r#"{"round":2}"#);

        let leftovers: Vec<String> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".tmp."))
            .collect();
        assert!(leftovers.is_empty(), "temp leftovers: {leftovers:?}");

        // A missing parent directory is created for fresh installs.
        let nested = base.join("deep").join("venu").join("config.json");
        write_config_atomically(&nested, "{}").unwrap();
        assert_eq!(fs::read_to_string(&nested).unwrap(), "{}");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn corrupt_config_is_preserved_and_backed_up_instead_of_clobbered() {
        let base = scratch_config_dir("corrupt");
        let path = base.join("venu").join("config.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let corrupt = "{ this is not valid json ";
        fs::write(&path, corrupt).unwrap();

        let reason = match read_existing_config(&path) {
            Some(Err(reason)) => reason,
            other => panic!("expected a parse error, got {other:?}"),
        };
        assert!(reason.contains("invalid JSON"), "reason: {reason}");

        let recovered = recover_defaults_for(&path, &reason);
        assert_eq!(recovered, AppConfig::default());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            corrupt,
            "a corrupt config must never be overwritten"
        );

        let backups: Vec<PathBuf> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("config.json.corrupt.") && n.ends_with(".bak"))
            })
            .collect();
        assert_eq!(backups.len(), 1, "expected exactly one recovery copy");
        assert_eq!(fs::read_to_string(&backups[0]).unwrap(), corrupt);

        // A missing file simply reports "nothing to read".
        assert!(read_existing_config(&base.join("missing.json")).is_none());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn config_with_unknown_top_level_keys_still_loads_and_keeps_known_values() {
        // Forward compatibility: a config written by a newer Venu may carry keys
        // this build has never heard of. `AppConfig` has no
        // `deny_unknown_fields`, so those keys must be tolerated on load (the
        // user keeps their settings instead of being reset to defaults) and
        // dropped on the next save.
        let base = scratch_config_dir("unknown-keys");
        let path = base.join("venu").join("config.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();

        let mut value = serde_json::to_value(AppConfig::default()).unwrap();
        let root = value.as_object_mut().unwrap();
        root.insert(
            "weather_slide".to_string(),
            serde_json::json!({ "enabled": true, "city": "Istanbul" }),
        );
        root.insert("paint_engine".to_string(), serde_json::json!("v3"));
        root.insert("thickness".to_string(), serde_json::json!(52));
        fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();

        let loaded = match read_existing_config(&path) {
            Some(Ok(config)) => config,
            other => panic!("unknown keys must not fail the load, got {other:?}"),
        };
        assert_eq!(loaded.thickness, 52, "known keys still apply");
        assert_eq!(loaded.text, AppConfig::default().text);
        assert_eq!(loaded.language, crate::i18n::Language::En);

        let saved = serde_json::to_value(&loaded).unwrap();
        assert!(
            saved.get("weather_slide").is_none(),
            "unknown keys are dropped"
        );
        assert!(
            saved.get("paint_engine").is_none(),
            "unknown keys are dropped"
        );

        let _ = fs::remove_dir_all(&base);
    }
}
