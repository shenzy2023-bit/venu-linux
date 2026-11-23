//! Linux Quick Toggles: KDE Plasma dark mode and keep-awake inhibition.
//!
//! Dark mode reads the desktop's own preference,
//! `org.freedesktop.appearance color-scheme` on the session bus, before falling
//! back to the active KDE colour scheme. The scheme's brightness comes from its
//! `.colors` file rather than from its name, so a dark scheme that does not call
//! itself "dark" (Nordic, Catppuccin, a custom theme) is neither misread nor
//! overwritten the first time the switch is clicked: the scheme the user had is
//! remembered for the lifetime of this process and put back on the way out.
//!
//! Keep-awake prefers `org.freedesktop.login1.Manager.Inhibit` (`idle`) because
//! it only delays idle-triggered sleep; `org.freedesktop.ScreenSaver.Inhibit`
//! also suppresses the session lock, so it is used only when logind is missing.

use std::cmp::Ordering;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;

use zbus::blocking::Connection;
use zbus::zvariant::{OwnedFd, OwnedValue, Value};

const DARK_SCHEME: &str = "BreezeDark";
const LIGHT_SCHEME: &str = "BreezeLight";

/// The settings portal carries the appearance preference every major toolkit
/// honours; KDE's own config is only the fallback.
const PORTAL_DEST: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PORTAL_SETTINGS_IFACE: &str = "org.freedesktop.portal.Settings";
const APPEARANCE_NAMESPACE: &str = "org.freedesktop.appearance";
const COLOR_SCHEME_KEY: &str = "color-scheme";

const KREADCONFIG: &str = "kreadconfig6";
const APPLY_COLORSCHEME: &str = "plasma-apply-colorscheme";

/// Relative luminance of a scheme's window background below which it counts as
/// dark. BreezeDark sits near 0.02 and BreezeLight near 0.87, so the exact
/// value only matters for the unusual mid-grey scheme.
const DARK_LUMA_THRESHOLD: f64 = 0.5;

const SCREENSAVER_DEST: &str = "org.freedesktop.ScreenSaver";
const SCREENSAVER_PATH: &str = "/org/freedesktop/ScreenSaver";
const SCREENSAVER_IFACE: &str = "org.freedesktop.ScreenSaver";

const LOGIN1_DEST: &str = "org.freedesktop.login1";
const LOGIN1_PATH: &str = "/org/freedesktop/login1";
const LOGIN1_MANAGER_IFACE: &str = "org.freedesktop.login1.Manager";

/// Restricts the inhibitor to idle handling, i.e. it blocks the idle action
/// (automatic sleep) instead of `sleep`, which would also fight an explicit
/// suspend request, and instead of the ScreenSaver interface, which locks.
const LOGIN1_WHAT: &str = "idle";
/// `block` (not `delay`) so the idle action is cancelled while the toggle is on.
const LOGIN1_MODE: &str = "block";
const KEEP_AWAKE_WHO: &str = "Venu";
/// Shown by `systemd-inhibit --list` and logind's own diagnostics.
const KEEP_AWAKE_REASON: &str = "Venu: keep awake";

/// An active keep-awake inhibition; releasing it ends the lock.
#[derive(Debug)]
enum Inhibition {
    /// logind hands back a file descriptor: keeping it open holds the lock and
    /// closing it releases the lock, so it must outlive the toggle.
    Logind(OwnedFd),
    /// ScreenSaver cookie that has to be handed to `UnInhibit`.
    ScreenSaver(u32),
}

impl Inhibition {
    /// Releases the inhibition, reporting why it could not be released.
    fn release(self) -> Result<(), String> {
        match self {
            Self::Logind(fd) => {
                // Closing the fd *is* the documented release operation.
                drop(fd);
                Ok(())
            }
            Self::ScreenSaver(cookie) => {
                let conn = Connection::session().map_err(|e| {
                    format!("D-Bus session bus unavailable to release keep-awake: {e}")
                })?;
                conn.call_method(
                    Some(SCREENSAVER_DEST),
                    SCREENSAVER_PATH,
                    Some(SCREENSAVER_IFACE),
                    "UnInhibit",
                    &(cookie,),
                )
                .map_err(|e| format!("ScreenSaver.UnInhibit failed: {e}"))?;
                Ok(())
            }
        }
    }
}

/// A colour scheme installed on the desktop.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Scheme {
    /// Name as `plasma-apply-colorscheme` and `kreadconfig6` spell it.
    name: String,
    /// `Some(true)` when the scheme's window background is dark, `None` when
    /// the `.colors` file could not be read.
    dark: Option<bool>,
}

/// What the dark-mode switch has done to the user's scheme so far.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct SchemeState {
    /// The scheme the desktop had before Venu first replaced it.
    original: Option<Scheme>,
    /// The scheme Venu applied, while it is still the one Venu owns.
    applied: Option<Scheme>,
}

/// Outcome of one click: the scheme to apply, and the state to store once the
/// desktop has accepted it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct DarkModePlan {
    /// Scheme name to hand to `plasma-apply-colorscheme`.
    target: String,
    /// Bookkeeping to keep after `target` is applied successfully.
    next: SchemeState,
}

/// Manages Linux desktop quick toggles (dark mode and keep-awake).
#[derive(Debug, Default)]
pub struct LinuxToggles {
    /// `Some` only while an inhibitor is actually held, so `is_keep_awake` can
    /// never claim the desktop stays awake without a real D-Bus handle.
    keep_awake: Option<Inhibition>,
    /// The user's own scheme, remembered across clicks. A mutex because both
    /// toggle methods take `&self`: the UI thread and the poller share one
    /// instance and neither may reset the other's bookkeeping.
    schemes: Mutex<SchemeState>,
}

impl LinuxToggles {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns whether the desktop currently prefers a dark appearance.
    ///
    /// The portal's `org.freedesktop.appearance color-scheme` is the desktop
    /// preference and wins. When the portal is unavailable or answers "no
    /// preference", the active KDE scheme's background brightness decides, and
    /// only a scheme whose `.colors` file cannot be read falls back to its
    /// name.
    pub fn is_dark_mode(&self) -> Option<bool> {
        if let Some(dark) = portal_prefers_dark() {
            return Some(dark);
        }
        current_scheme().map(|scheme| {
            scheme
                .dark
                .or_else(|| name_is_dark(&scheme.name))
                .unwrap_or(false)
        })
    }

    /// Switches the desktop to a dark or light colour scheme.
    ///
    /// The first click records the scheme in use; the click that asks for the
    /// brightness that scheme had puts it back instead of jumping to a KDE
    /// default, so custom themes survive a round trip. The target scheme is
    /// chosen by brightness, with the KDE default used when it is installed and
    /// the closest installed counterpart otherwise.
    pub fn set_dark_mode(&self, dark: bool) -> Result<(), String> {
        let current = current_scheme();
        let available = available_schemes();
        let mut state = self.schemes.lock().unwrap_or_else(|e| e.into_inner());
        let plan = plan_dark_mode(&state, current.as_ref(), &available, dark);
        apply_color_scheme(&plan.target)?;
        // Only remember what was actually applied: a failed call must leave
        // the bookkeeping untouched so the user's scheme is still restored.
        *state = plan.next;
        Ok(())
    }

    /// Returns whether keep-awake inhibition is currently active.
    pub fn is_keep_awake(&self) -> bool {
        self.keep_awake.is_some()
    }

    /// Enables or disables keep-awake inhibition.
    ///
    /// Unlike the old implementation this does not route through
    /// `org.freedesktop.ScreenSaver`, whose inhibitor also blocks the session
    /// lock; the Windows feature only keeps the machine from sleeping. When no
    /// inhibitor can be taken the call fails and [`Self::is_keep_awake`] stays
    /// `false` instead of reporting a lock that does not exist.
    pub fn set_keep_awake(&mut self, awake: bool) -> Result<(), String> {
        if awake == self.is_keep_awake() {
            return Ok(());
        }

        if awake {
            let inhibition = first_working_inhibitor(inhibit_logind, inhibit_screensaver)?;
            self.keep_awake = Some(inhibition);
        } else {
            // Drop the handle first: even if the D-Bus release fails the toggle
            // must not keep reporting "awake".
            if let Some(inhibition) = self.keep_awake.take() {
                inhibition.release()?;
            }
        }

        Ok(())
    }
}

impl Drop for LinuxToggles {
    fn drop(&mut self) {
        if let Some(inhibition) = self.keep_awake.take() {
            let _ = inhibition.release();
        }
    }
}

/// Reads the desktop appearance preference from `org.freedesktop.portal.Settings`.
///
/// `None` means "no usable answer" (portal missing, call failed, or the desktop
/// reports no preference), which leaves the decision to the KDE config.
fn portal_prefers_dark() -> Option<bool> {
    let conn = Connection::session().ok()?;
    let reply = conn
        .call_method(
            Some(PORTAL_DEST),
            PORTAL_PATH,
            Some(PORTAL_SETTINGS_IFACE),
            "Read",
            &(APPEARANCE_NAMESPACE, COLOR_SCHEME_KEY),
        )
        .ok()?;
    let value: OwnedValue = reply.body().deserialize().ok()?;
    color_scheme_is_dark(&value)
}

/// Maps a `color-scheme` setting to dark/light.
///
/// `1` = prefer dark, `2` = prefer light, `0` = no preference → `None`. The
/// portal emits the setting wrapped in a variant, sometimes nested one level
/// deeper depending on the portal build, so variants are unwrapped first.
fn color_scheme_is_dark(value: &Value<'_>) -> Option<bool> {
    let mut value = value;
    loop {
        match value {
            Value::Value(inner) => value = inner.as_ref(),
            Value::U32(1) | Value::I32(1) => return Some(true),
            Value::U32(2) | Value::I32(2) => return Some(false),
            _ => return None,
        }
    }
}

/// Reads the active scheme's name and, when available, its brightness.
fn current_scheme() -> Option<Scheme> {
    let name = current_scheme_name()?;
    let dark = scheme_file_body(&name)
        .and_then(|body| scheme_background_luma(&body))
        .map(luma_is_dark);
    Some(Scheme { name, dark })
}

/// Reads `[General] ColorScheme` from `kdeglobals` via `kreadconfig6`.
fn current_scheme_name() -> Option<String> {
    let output = Command::new(KREADCONFIG)
        .args(["--group", "General", "--key", "ColorScheme"])
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    let text = String::from_utf8(output.stdout).ok()?;
    let name = text.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// Every scheme `plasma-apply-colorscheme` reports, with whatever brightness
/// could be read from its `.colors` file.
fn available_schemes() -> Vec<Scheme> {
    let listed = Command::new(APPLY_COLORSCHEME)
        .arg("--list-schemes")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|text| parse_scheme_list(&text))
        .unwrap_or_default();
    if listed.is_empty() {
        // Without the helper only the KDE defaults can be offered.
        return vec![
            Scheme {
                name: DARK_SCHEME.to_string(),
                dark: Some(true),
            },
            Scheme {
                name: LIGHT_SCHEME.to_string(),
                dark: Some(false),
            },
        ];
    }
    listed
        .into_iter()
        .map(|name| {
            let dark = scheme_file_body(&name)
                .and_then(|body| scheme_background_luma(&body))
                .map(luma_is_dark);
            Scheme { name, dark }
        })
        .collect()
}

/// Applies one colour scheme through `plasma-apply-colorscheme`.
fn apply_color_scheme(scheme: &str) -> Result<(), String> {
    let output = Command::new(APPLY_COLORSCHEME)
        .arg(scheme)
        .output()
        .map_err(|e| format!("failed to run {APPLY_COLORSCHEME}: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!(
            "{APPLY_COLORSCHEME} exited with {}: {}",
            output.status,
            stderr.trim()
        ))
    }
}

/// Reads the installed `.colors` file for `name`.
fn scheme_file_body(name: &str) -> Option<String> {
    color_scheme_dirs()
        .into_iter()
        .map(|dir| dir.join(format!("{name}.colors")))
        .find_map(|path| std::fs::read_to_string(path).ok())
}

/// XDG directories that may hold KDE colour schemes, user's own first.
fn color_scheme_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(data_home) =
        env_path("XDG_DATA_HOME").or_else(|| env_path("HOME").map(|home| home.join(".local/share")))
    {
        dirs.push(data_home.join("color-schemes"));
    }
    match std::env::var_os("XDG_DATA_DIRS").filter(|value| !value.is_empty()) {
        Some(list) => {
            dirs.extend(std::env::split_paths(&list).map(|dir| dir.join("color-schemes")))
        }
        None => dirs.extend(
            ["/usr/local/share", "/usr/share"]
                .iter()
                .map(|dir| PathBuf::from(dir).join("color-schemes")),
        ),
    }
    dirs
}

/// Reads an environment variable as a non-empty path.
fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Extracts scheme names from `plasma-apply-colorscheme --list-schemes`.
///
/// The tool prints a localized header and one ` * Name` line per scheme, and
/// marks the active one with a localized parenthetical, so only the bullet and
/// that marker are structural:
///
/// ```text
/// Sisteminizde aşağıdaki renk şemaları var:
///  * BreezeLight
///  * BreezeDark (geçerli renk şeması)
/// ```
fn parse_scheme_list(output: &str) -> Vec<String> {
    output
        .lines()
        .filter_map(|line| line.trim().strip_prefix('*'))
        .filter_map(|entry| {
            let name = entry.split(" (").next().unwrap_or(entry).trim();
            (!name.is_empty()).then(|| name.to_string())
        })
        .collect()
}

/// Returns the window background luminance declared by a `.colors` file.
fn scheme_background_luma(colors: &str) -> Option<f64> {
    let mut in_window = false;
    for line in colors.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_window = line.eq_ignore_ascii_case("[Colors:Window]");
            continue;
        }
        if !in_window {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("BackgroundNormal") {
            let (red, green, blue) = parse_rgb(value)?;
            return Some(relative_luminance(red, green, blue));
        }
    }
    None
}

/// Parses a KDE `r,g,b` colour triple.
fn parse_rgb(value: &str) -> Option<(u8, u8, u8)> {
    let mut parts = value.split(',').map(|part| part.trim().parse::<u8>().ok());
    Some((parts.next()??, parts.next()??, parts.next()??))
}

/// WCAG relative luminance of an sRGB colour: 0 (black) to 1 (white).
fn relative_luminance(red: u8, green: u8, blue: u8) -> f64 {
    let linear = |channel: u8| {
        let value = f64::from(channel) / 255.0;
        if value <= 0.040_45 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(red) + 0.7152 * linear(green) + 0.0722 * linear(blue)
}

/// Whether a relative luminance belongs to a dark background.
fn luma_is_dark(luma: f64) -> bool {
    luma < DARK_LUMA_THRESHOLD
}

/// Guesses a scheme's brightness from its name; `None` when the name is silent.
fn name_is_dark(name: &str) -> Option<bool> {
    let lower = name.to_ascii_lowercase();
    if lower.contains("dark") {
        Some(true)
    } else if lower.contains("light") {
        Some(false)
    } else {
        None
    }
}

/// The KDE scheme name used when nothing installed fits better.
fn default_scheme_name(dark: bool) -> &'static str {
    if dark {
        DARK_SCHEME
    } else {
        LIGHT_SCHEME
    }
}

/// Length of the case-insensitive common prefix of two scheme names.
fn common_prefix_len(left: &str, right: &str) -> usize {
    left.chars()
        .zip(right.chars())
        .take_while(|(left, right)| left.eq_ignore_ascii_case(right))
        .count()
}

/// Chooses the installed scheme to use for the requested brightness.
///
/// The KDE default (`BreezeDark`/`BreezeLight`) wins when it is installed.
/// Otherwise installed schemes whose brightness matches are ranked by name
/// similarity to the current scheme, so `NordicDarker` falls back to its own
/// family (`Nordic`) instead of an unrelated theme, and names are only trusted
/// when no `.colors` file could be read.
fn pick_counterpart(
    available: &[Scheme],
    want_dark: bool,
    current: Option<&str>,
) -> Option<Scheme> {
    let default = default_scheme_name(want_dark);
    if let Some(exact) = available.iter().find(|scheme| scheme.name == default) {
        return Some(exact.clone());
    }

    let mut candidates: Vec<&Scheme> = available
        .iter()
        .filter(|scheme| scheme.dark == Some(want_dark))
        .collect();
    if candidates.is_empty() {
        candidates = available
            .iter()
            .filter(|scheme| name_is_dark(&scheme.name) == Some(want_dark))
            .collect();
    }

    candidates.sort_by(|left, right| {
        let similarity = match current {
            Some(current) => {
                common_prefix_len(&right.name, current).cmp(&common_prefix_len(&left.name, current))
            }
            None => Ordering::Equal,
        };
        similarity
            .then(left.name.len().cmp(&right.name.len()))
            .then(left.name.cmp(&right.name))
    });
    candidates.first().map(|scheme| (*scheme).clone())
}

/// Decides which scheme a dark-mode click should apply.
///
/// The first click that replaces the user's scheme records it; the click that
/// asks for the brightness that scheme had puts it back instead of switching to
/// another default. Brightness, not the name, drives the decision, so a dark
/// theme called `Nordic` behaves exactly like `BreezeDark`. When no scheme can
/// be read at all the KDE defaults are used, still after recording whatever
/// name the desktop reported.
fn plan_dark_mode(
    state: &SchemeState,
    current: Option<&Scheme>,
    available: &[Scheme],
    want_dark: bool,
) -> DarkModePlan {
    if let Some(applied) = &state.applied {
        if applied.dark == Some(want_dark) {
            // Already on the scheme chosen for this brightness; re-applying it
            // is harmless and keeps the original remembered.
            return DarkModePlan {
                target: applied.name.clone(),
                next: state.clone(),
            };
        }
        if let Some(original) = &state.original {
            // Leaving Venu's scheme: put the user's own scheme back.
            return DarkModePlan {
                target: original.name.clone(),
                next: SchemeState {
                    original: Some(original.clone()),
                    applied: None,
                },
            };
        }
    }

    let target = pick_counterpart(
        available,
        want_dark,
        current.map(|scheme| scheme.name.as_str()),
    )
    .map(|scheme| scheme.name)
    .unwrap_or_else(|| default_scheme_name(want_dark).to_string());
    let original = state.original.clone().or_else(|| current.cloned());
    DarkModePlan {
        next: SchemeState {
            original,
            applied: Some(Scheme {
                name: target.clone(),
                dark: Some(want_dark),
            }),
        },
        target,
    }
}

/// Takes a non-locking `idle` inhibitor on the system bus via logind.
fn inhibit_logind() -> Result<Inhibition, String> {
    let conn = Connection::system()
        .map_err(|e| format!("D-Bus system bus unavailable for keep-awake: {e}"))?;
    let reply = conn
        .call_method(
            Some(LOGIN1_DEST),
            LOGIN1_PATH,
            Some(LOGIN1_MANAGER_IFACE),
            "Inhibit",
            &(LOGIN1_WHAT, KEEP_AWAKE_WHO, KEEP_AWAKE_REASON, LOGIN1_MODE),
        )
        .map_err(|e| format!("login1.Manager.Inhibit failed: {e}"))?;
    let fd: OwnedFd = reply
        .body()
        .deserialize()
        .map_err(|e| format!("invalid Inhibit file descriptor reply: {e}"))?;
    Ok(Inhibition::Logind(fd))
}

/// Fallback inhibitor: also blocks the session lock, so only used when logind
/// is not reachable (containers, non-systemd systems).
fn inhibit_screensaver() -> Result<Inhibition, String> {
    let conn = Connection::session()
        .map_err(|e| format!("D-Bus session bus unavailable for keep-awake: {e}"))?;
    let reply = conn
        .call_method(
            Some(SCREENSAVER_DEST),
            SCREENSAVER_PATH,
            Some(SCREENSAVER_IFACE),
            "Inhibit",
            &(KEEP_AWAKE_WHO, KEEP_AWAKE_REASON),
        )
        .map_err(|e| format!("ScreenSaver.Inhibit failed: {e}"))?;
    let cookie: u32 = reply
        .body()
        .deserialize()
        .map_err(|e| format!("invalid Inhibit cookie reply: {e}"))?;
    Ok(Inhibition::ScreenSaver(cookie))
}

/// Tries the non-locking logind inhibitor first and only falls back to
/// `org.freedesktop.ScreenSaver` when logind is unavailable.
///
/// The bus calls are injected so the fallback decision is unit-testable without
/// touching a live bus, and so a working logind never causes a ScreenSaver
/// inhibit (which would take the lock with it).
fn first_working_inhibitor<H, A, B>(logind: A, screensaver: B) -> Result<H, String>
where
    A: FnOnce() -> Result<H, String>,
    B: FnOnce() -> Result<H, String>,
{
    match logind() {
        Ok(handle) => Ok(handle),
        Err(logind_error) => screensaver().map_err(|screensaver_error| {
            format!(
                "no keep-awake backend available (logind: {logind_error}; \
                 ScreenSaver: {screensaver_error})"
            )
        }),
    }
}

/// Interprets a `kreadconfig6` `ColorScheme` value by its name.
///
/// Kept as the last-resort fallback for schemes whose `.colors` file cannot be
/// read: [`current_scheme`] prefers the file's window background brightness,
/// which is what makes schemes such as `Nordic` read correctly.
pub fn parse_dark_scheme(scheme: &str) -> Option<bool> {
    let trimmed = scheme.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(name_is_dark(trimmed).unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// Output shape of `plasma-apply-colorscheme --list-schemes` on this
    /// machine: localized header, bullet lines, localized "current" marker.
    const SCHEME_LIST: &str = "Sisteminizde aşağıdaki renk şemaları var:\n\
         * BreezeLight\n\
         * BreezeClassic\n\
         * BreezeDark (geçerli renk şeması)\n\
         * Nordic\n\
         * nordicbluish\n";

    fn scheme(name: &str, dark: Option<bool>) -> Scheme {
        Scheme {
            name: name.to_string(),
            dark,
        }
    }

    fn breeze() -> Vec<Scheme> {
        vec![
            scheme(LIGHT_SCHEME, Some(false)),
            scheme("BreezeClassic", Some(false)),
            scheme(DARK_SCHEME, Some(true)),
        ]
    }

    #[test]
    fn detects_dark_and_light_schemes() {
        assert_eq!(parse_dark_scheme("BreezeDark\n"), Some(true));
        assert_eq!(parse_dark_scheme("BreezeLight\n"), Some(false));
        assert_eq!(parse_dark_scheme("BreezeClassic"), Some(false));
        assert_eq!(parse_dark_scheme("   \n"), None);
        // A name without a marker is not a brightness verdict by itself.
        assert_eq!(name_is_dark("Nordic"), None);
        assert_eq!(name_is_dark("NordicDarker"), Some(true));
        // …and the legacy helper keeps treating it as "not dark".
        assert_eq!(parse_dark_scheme("Nordic"), Some(false));
    }

    #[test]
    fn brightness_comes_from_the_colors_file_not_the_name() {
        let dark = "[General]\nColorScheme=Nordic\n\n[Colors:Window]\n\
                    BackgroundNormal=46,52,64\nForegroundNormal=236,239,244\n";
        let light = "[Colors:Window]\nBackgroundNormal=239,240,241\n";
        assert_eq!(
            scheme_background_luma(dark).map(luma_is_dark),
            Some(true),
            "Nordic is dark even though its name never says so"
        );
        assert_eq!(scheme_background_luma(light).map(luma_is_dark), Some(false));
    }

    #[test]
    fn unreadable_colors_file_yields_no_verdict() {
        assert_eq!(scheme_background_luma(""), None);
        assert_eq!(
            scheme_background_luma("[Colors:View]\nBackgroundNormal=0,0,0\n"),
            None,
            "only the window background decides"
        );
        assert_eq!(
            scheme_background_luma("[Colors:Window]\nBackgroundNormal=oops\n"),
            None
        );
    }

    #[test]
    fn scheme_list_skips_the_header_and_the_current_marker() {
        assert_eq!(
            parse_scheme_list(SCHEME_LIST),
            vec![
                "BreezeLight",
                "BreezeClassic",
                "BreezeDark",
                "Nordic",
                "nordicbluish"
            ]
        );
        assert!(parse_scheme_list("").is_empty());
        assert!(parse_scheme_list("no schemes here").is_empty());
    }

    #[test]
    fn portal_values_map_to_dark_light_and_no_preference() {
        assert_eq!(color_scheme_is_dark(&Value::U32(1)), Some(true));
        assert_eq!(color_scheme_is_dark(&Value::U32(2)), Some(false));
        assert_eq!(color_scheme_is_dark(&Value::U32(0)), None);
        assert_eq!(color_scheme_is_dark(&Value::U32(7)), None);
        // The portal nests the setting inside a variant.
        let nested = Value::Value(Box::new(Value::U32(1)));
        assert_eq!(color_scheme_is_dark(&nested), Some(true));
    }

    #[test]
    fn counterpart_prefers_the_installed_kde_default() {
        assert_eq!(
            pick_counterpart(&breeze(), true, Some("Nordic")),
            Some(scheme(DARK_SCHEME, Some(true)))
        );
        assert_eq!(
            pick_counterpart(&breeze(), false, Some("Nordic")),
            Some(scheme(LIGHT_SCHEME, Some(false)))
        );
    }

    #[test]
    fn counterpart_falls_back_to_the_closest_installed_scheme() {
        let installed = vec![
            scheme("Nordic", Some(true)),
            scheme("SolarizedDark", Some(true)),
            scheme("Paper", Some(false)),
        ];
        assert_eq!(
            pick_counterpart(&installed, true, Some("NordicDarker")),
            Some(scheme("Nordic", Some(true))),
            "the same family wins over an unrelated dark scheme"
        );
        assert_eq!(
            pick_counterpart(&installed, false, Some("NordicDarker")),
            Some(scheme("Paper", Some(false)))
        );
        assert_eq!(
            pick_counterpart(&breeze()[..1], true, None),
            None,
            "no dark scheme installed and no name to guess from"
        );
    }

    #[test]
    fn counterpart_trusts_names_when_no_scheme_file_was_readable() {
        let installed = vec![scheme("Mystery", None), scheme("MysteryDark", None)];
        assert_eq!(
            pick_counterpart(&installed, true, None),
            Some(scheme("MysteryDark", None))
        );
    }

    #[test]
    fn plan_remembers_and_restores_a_custom_scheme() {
        let available = breeze();
        let nordic = scheme("Nordic", Some(true));
        let light = scheme(LIGHT_SCHEME, Some(false));

        let first = plan_dark_mode(&SchemeState::default(), Some(&nordic), &available, false);
        assert_eq!(first.target, LIGHT_SCHEME);
        assert_eq!(
            first.next.original,
            Some(nordic.clone()),
            "the custom scheme is recorded before it is replaced"
        );
        assert_eq!(first.next.applied, Some(light.clone()));

        let back = plan_dark_mode(&first.next, Some(&light), &available, true);
        assert_eq!(
            back.target, "Nordic",
            "toggling back restores the user's scheme, not BreezeDark"
        );
        assert_eq!(back.next.original, Some(nordic.clone()));
        assert_eq!(back.next.applied, None);

        // The original stays remembered for the next round trip.
        let again = plan_dark_mode(&back.next, Some(&nordic), &available, false);
        assert_eq!(again.target, LIGHT_SCHEME);
        assert_eq!(again.next.original, Some(nordic));
    }

    #[test]
    fn plan_reapplies_its_own_scheme_without_losing_the_original() {
        let available = breeze();
        let dark = scheme(DARK_SCHEME, Some(true));
        let first = plan_dark_mode(&SchemeState::default(), Some(&dark), &available, false);
        let again = plan_dark_mode(
            &first.next,
            Some(&scheme(LIGHT_SCHEME, Some(false))),
            &available,
            false,
        );
        assert_eq!(again.target, LIGHT_SCHEME);
        assert_eq!(again.next, first.next);
    }

    #[test]
    fn plan_falls_back_to_kde_defaults_when_the_scheme_is_unknown() {
        // No readable name, no scheme list: defaults are still applied.
        let plan = plan_dark_mode(&SchemeState::default(), None, &[], true);
        assert_eq!(plan.target, DARK_SCHEME);
        assert_eq!(plan.next.original, None, "nothing was there to remember");
        assert_eq!(plan.next.applied, Some(scheme(DARK_SCHEME, Some(true))));

        // A name we could read but whose brightness we could not is still kept
        // for the way back.
        let mystery = scheme("Mystery", None);
        let plan = plan_dark_mode(&SchemeState::default(), Some(&mystery), &[], false);
        assert_eq!(plan.target, LIGHT_SCHEME);
        assert_eq!(plan.next.original, Some(mystery));
        let back = plan_dark_mode(&plan.next, None, &[], true);
        assert_eq!(back.target, "Mystery");
        assert_eq!(back.next.applied, None);
    }

    #[test]
    fn logind_is_preferred_and_screensaver_is_never_touched() {
        let fell_back = Cell::new(false);
        let chosen = first_working_inhibitor(
            || Ok("logind"),
            || {
                fell_back.set(true);
                Ok("screensaver")
            },
        );
        assert_eq!(chosen.ok(), Some("logind"));
        assert!(
            !fell_back.get(),
            "ScreenSaver.Inhibit must not run when logind works; it locks the session"
        );
    }

    #[test]
    fn screensaver_is_used_only_when_logind_fails() {
        let chosen = first_working_inhibitor(
            || Err::<&str, _>("logind unavailable".to_string()),
            || Ok("screensaver"),
        );
        assert_eq!(chosen.ok(), Some("screensaver"));
    }

    #[test]
    fn no_backend_reports_an_error_instead_of_pretending() {
        let error = first_working_inhibitor(
            || Err::<&str, _>("system bus missing".to_string()),
            || Err("session bus missing".to_string()),
        )
        .unwrap_err();
        assert!(error.contains("system bus missing"), "{error}");
        assert!(error.contains("session bus missing"), "{error}");

        // Without a live inhibit the toggle must not claim keep-awake.
        let toggles = LinuxToggles::new();
        assert!(!toggles.is_keep_awake());
    }
}
