//! Linux Quick Toggles: KDE Plasma dark mode and keep-awake inhibition.
//!
//! Keep-awake prefers `org.freedesktop.login1.Manager.Inhibit` (`idle`) because
//! it only delays idle-triggered sleep; `org.freedesktop.ScreenSaver.Inhibit`
//! also suppresses the session lock, so it is used only when logind is missing.

use std::process::Command;

use zbus::blocking::Connection;
use zbus::zvariant::OwnedFd;

const DARK_SCHEME: &str = "BreezeDark";
const LIGHT_SCHEME: &str = "BreezeLight";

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

/// Manages Linux desktop quick toggles (dark mode and keep-awake).
#[derive(Debug, Default)]
pub struct LinuxToggles {
    /// `Some` only while an inhibitor is actually held, so `is_keep_awake` can
    /// never claim the desktop stays awake without a real D-Bus handle.
    keep_awake: Option<Inhibition>,
}

impl LinuxToggles {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads the active KDE color scheme via `kreadconfig6` and returns whether
    /// it appears to be a dark theme.
    pub fn is_dark_mode(&self) -> Option<bool> {
        let output = Command::new("kreadconfig6")
            .args(["--group", "General", "--key", "ColorScheme"])
            .output()
            .ok()
            .filter(|o| o.status.success())?;
        let scheme = String::from_utf8(output.stdout).ok()?;
        parse_dark_scheme(&scheme)
    }

    /// Applies `BreezeDark` or `BreezeLight` via `plasma-apply-colorscheme`.
    pub fn set_dark_mode(&self, dark: bool) -> Result<(), String> {
        let scheme = if dark { DARK_SCHEME } else { LIGHT_SCHEME };
        let output = Command::new("plasma-apply-colorscheme")
            .arg(scheme)
            .output()
            .map_err(|e| format!("failed to run plasma-apply-colorscheme: {e}"))?;
        if output.status.success() {
            Ok(())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr);
            Err(format!(
                "plasma-apply-colorscheme exited with {}: {}",
                output.status,
                stderr.trim()
            ))
        }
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

/// Interprets a `kreadconfig6` `ColorScheme` value as dark (`true`) or light (`false`).
pub fn parse_dark_scheme(scheme: &str) -> Option<bool> {
    let trimmed = scheme.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.to_ascii_lowercase().contains("dark"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn detects_dark_and_light_schemes() {
        assert_eq!(parse_dark_scheme("BreezeDark\n"), Some(true));
        assert_eq!(parse_dark_scheme("BreezeLight\n"), Some(false));
        assert_eq!(parse_dark_scheme("BreezeClassic"), Some(false));
        assert_eq!(parse_dark_scheme("   \n"), None);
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
