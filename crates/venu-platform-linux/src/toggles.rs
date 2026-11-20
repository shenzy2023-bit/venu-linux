//! Linux Quick Toggles: KDE Plasma dark mode and D-Bus ScreenSaver keep-awake.

use std::process::Command;

use zbus::blocking::Connection;

const DARK_SCHEME: &str = "BreezeDark";
const LIGHT_SCHEME: &str = "BreezeLight";

const SCREENSAVER_DEST: &str = "org.freedesktop.ScreenSaver";
const SCREENSAVER_PATH: &str = "/org/freedesktop/ScreenSaver";
const SCREENSAVER_IFACE: &str = "org.freedesktop.ScreenSaver";

/// Manages Linux desktop quick toggles (dark mode and keep-awake).
#[derive(Debug, Default)]
pub struct LinuxToggles {
    inhibit_cookie: Option<u32>,
    keep_awake: bool,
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
        self.keep_awake
    }

    /// Enables or disables screen-saver/idle inhibition via
    /// `org.freedesktop.ScreenSaver.Inhibit` / `UnInhibit`.
    pub fn set_keep_awake(&mut self, awake: bool) -> Result<(), String> {
        if awake == self.keep_awake {
            return Ok(());
        }

        let conn = Connection::session()
            .map_err(|e| format!("D-Bus session bus unavailable for keep-awake: {e}"))?;

        if awake {
            let reply = conn
                .call_method(
                    Some(SCREENSAVER_DEST),
                    SCREENSAVER_PATH,
                    Some(SCREENSAVER_IFACE),
                    "Inhibit",
                    &("Venu", "Keep awake quick toggle"),
                )
                .map_err(|e| format!("ScreenSaver.Inhibit failed: {e}"))?;
            let cookie: u32 = reply
                .body()
                .deserialize()
                .map_err(|e| format!("invalid Inhibit cookie reply: {e}"))?;
            self.inhibit_cookie = Some(cookie);
            self.keep_awake = true;
        } else {
            if let Some(cookie) = self.inhibit_cookie.take() {
                conn.call_method(
                    Some(SCREENSAVER_DEST),
                    SCREENSAVER_PATH,
                    Some(SCREENSAVER_IFACE),
                    "UnInhibit",
                    &(cookie,),
                )
                .map_err(|e| format!("ScreenSaver.UnInhibit failed: {e}"))?;
            }
            self.keep_awake = false;
        }

        Ok(())
    }
}

impl Drop for LinuxToggles {
    fn drop(&mut self) {
        if let Some(cookie) = self.inhibit_cookie.take() {
            if let Ok(conn) = Connection::session() {
                let _ = conn.call_method(
                    Some(SCREENSAVER_DEST),
                    SCREENSAVER_PATH,
                    Some(SCREENSAVER_IFACE),
                    "UnInhibit",
                    &(cookie,),
                );
            }
        }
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

    #[test]
    fn detects_dark_and_light_schemes() {
        assert_eq!(parse_dark_scheme("BreezeDark\n"), Some(true));
        assert_eq!(parse_dark_scheme("BreezeLight\n"), Some(false));
        assert_eq!(parse_dark_scheme("BreezeClassic"), Some(false));
        assert_eq!(parse_dark_scheme("   \n"), None);
    }
}
