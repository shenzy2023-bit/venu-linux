//! Per-user XDG autostart registration (`~/.config/autostart/venu.desktop`).
//!
//! Writes a standard freedesktop Desktop Entry with `X-KDE-autostart-after=panel`
//! so Venu launches quietly after the Plasma panel is ready.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use venu_core::platform::Autostart;

const DESKTOP_FILENAME: &str = "venu.desktop";
const QUIET_FLAG: &str = "--startup";

/// Manages `~/.config/autostart/venu.desktop` for per-user login autostart.
#[derive(Debug, Default)]
pub struct LinuxAutostart;

impl LinuxAutostart {
    pub fn new() -> Self {
        Self
    }

    /// Resolve the XDG autostart directory (`$XDG_CONFIG_HOME/autostart` or `~/.config/autostart`).
    pub fn autostart_dir() -> Option<PathBuf> {
        let config_home = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .filter(|v| !v.is_empty())
                    .map(|h| PathBuf::from(h).join(".config"))
            })?;
        Some(config_home.join("autostart"))
    }

    /// Full path to the managed `venu.desktop` entry.
    pub fn desktop_file_path() -> Option<PathBuf> {
        Self::autostart_dir().map(|dir| dir.join(DESKTOP_FILENAME))
    }

    /// Render the `.desktop` file contents for `exe`.
    pub fn render_desktop_entry(exe: &Path) -> String {
        let escaped_exe = escape_desktop_exec_arg(&exe.to_string_lossy());
        format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Version=1.0\n\
             Name=Venu\n\
             Comment=Venu Dynamic Notch\n\
             Exec={escaped_exe} {QUIET_FLAG}\n\
             Icon=venu\n\
             Terminal=false\n\
             Categories=Utility;\n\
             X-KDE-autostart-after=panel\n",
        )
    }
}

/// Quotes and escapes an executable path for a freedesktop `.desktop` `Exec=` key.
///
/// Strips control characters (`\n`, `\r`, `\0`) so paths cannot inject extra
/// desktop-entry keys, escapes `"`, `\`, `` ` ``, `$` inside double quotes,
/// and doubles `%` so desktop field codes are not expanded.
fn escape_desktop_exec_arg(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('"');
    for ch in raw.chars() {
        if matches!(ch, '\n' | '\r' | '\0') {
            continue;
        }
        match ch {
            '\\' | '"' | '`' | '$' => {
                out.push('\\');
                out.push(ch);
            }
            '%' => out.push_str("%%"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

impl Autostart for LinuxAutostart {
    fn is_managed_by_os(&self) -> bool {
        false
    }

    fn is_enabled(&self) -> bool {
        Self::desktop_file_path()
            .map(|path| path.is_file())
            .unwrap_or(false)
    }

    fn set_enabled(&mut self, enabled: bool) -> Result<(), String> {
        let path = Self::desktop_file_path()
            .ok_or_else(|| "cannot resolve XDG_CONFIG_HOME or HOME for autostart".to_owned())?;

        if enabled {
            let parent = path
                .parent()
                .ok_or_else(|| "autostart desktop path has no parent directory".to_owned())?;
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create autostart directory: {e}"))?;

            let exe = std::env::current_exe()
                .map_err(|e| format!("cannot resolve current executable: {e}"))?;
            let contents = Self::render_desktop_entry(&exe);
            fs::write(&path, contents)
                .map_err(|e| format!("failed to write {}: {e}", path.display()))?;
        } else if let Err(err) = fs::remove_file(&path) {
            if err.kind() != ErrorKind::NotFound {
                return Err(format!("failed to remove {}: {err}", path.display()));
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    struct TempXdgGuard {
        root: PathBuf,
        prev_xdg: Option<std::ffi::OsString>,
    }

    impl TempXdgGuard {
        fn new(name: &str) -> Self {
            let unique = format!(
                "venu-autostart-test-{}-{}",
                name,
                std::process::id()
            );
            let root = std::env::temp_dir().join(unique);
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).expect("create temp XDG_CONFIG_HOME");
            let prev_xdg = std::env::var_os("XDG_CONFIG_HOME");
            std::env::set_var("XDG_CONFIG_HOME", &root);
            Self { root, prev_xdg }
        }
    }

    impl Drop for TempXdgGuard {
        fn drop(&mut self) {
            match &self.prev_xdg {
                Some(val) => std::env::set_var("XDG_CONFIG_HOME", val),
                None => std::env::remove_var("XDG_CONFIG_HOME"),
            }
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn autostart_roundtrip_with_temp_xdg_config_home() {
        let _lock = ENV_LOCK.lock().expect("env lock");
        let guard = TempXdgGuard::new("roundtrip");

        let mut autostart = LinuxAutostart::new();
        assert!(!autostart.is_managed_by_os());
        assert!(!autostart.is_enabled());

        autostart.set_enabled(true).expect("enable autostart");
        assert!(autostart.is_enabled());

        let desktop_path = guard.root.join("autostart").join(DESKTOP_FILENAME);
        assert!(desktop_path.is_file());
        let content = fs::read_to_string(&desktop_path).expect("read venu.desktop");
        assert!(content.contains("Type=Application"));
        assert!(content.contains("Exec=\""));
        assert!(content.contains(QUIET_FLAG));
        assert!(content.contains("X-KDE-autostart-after=panel"));

        autostart.set_enabled(false).expect("disable autostart");
        assert!(!autostart.is_enabled());
        assert!(!desktop_path.exists());

        // Disabling when already absent should remain idempotent.
        autostart
            .set_enabled(false)
            .expect("disable when already absent");
    }

    #[test]
    fn desktop_entry_escapes_quotes_shell_metachars_and_newlines() {
        let tricky = Path::new("/opt/my \"venu\"/$HOME/`id`/100%f\nEvil=true");
        let rendered = LinuxAutostart::render_desktop_entry(tricky);
        assert!(
            rendered.contains(r#"Exec="/opt/my \"venu\"/\$HOME/\`id\`/100%%fEvil=true" --startup"#),
            "unexpected Exec line in:\n{rendered}"
        );
        assert!(!rendered.contains("\nEvil=true"));
    }
}
