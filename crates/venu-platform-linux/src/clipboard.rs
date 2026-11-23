//! Linux system clipboard access via `arboard` with `wl-copy` / `wl-paste`
//! Wayland fallback when `arboard` cannot access the clipboard without focus.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::Mutex;

use venu_core::platform::Clipboard;

/// Maximum clipboard text size accepted or written (1 MiB).
pub const MAX_CLIPBOARD_BYTES: usize = 1024 * 1024;

/// System clipboard implementation for Linux (X11/Wayland).
#[derive(Default)]
pub struct LinuxClipboard {
    inner: Mutex<Option<arboard::Clipboard>>,
}

impl LinuxClipboard {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(arboard::Clipboard::new().ok()),
        }
    }

    fn with_arboard<T>(
        &self,
        f: impl FnOnce(&mut arboard::Clipboard) -> Result<T, arboard::Error>,
    ) -> Result<T, String> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| "clipboard mutex poisoned".to_owned())?;
        if guard.is_none() {
            *guard = arboard::Clipboard::new().ok();
        }
        let cb = guard
            .as_mut()
            .ok_or_else(|| "arboard clipboard unavailable".to_owned())?;
        f(cb).map_err(|e| e.to_string())
    }
}

impl Clipboard for LinuxClipboard {
    fn read_text(&self) -> Option<String> {
        // The hint has to be checked before arboard too: a password manager
        // marks its entry with `x-kde-passwordManagerHint`, and arboard hands
        // that text straight back. Reading it into the clipboard history would
        // park a secret in the notch.
        read_text_guarded(wl_paste_is_private(), || {
            if let Ok(text) = self.with_arboard(|cb| cb.get_text()) {
                return sanitize_clipboard_text(text);
            }
            wl_paste_text().and_then(sanitize_clipboard_text)
        })
    }

    fn write_text(&mut self, text: &str) -> Result<(), String> {
        if text.len() > MAX_CLIPBOARD_BYTES {
            return Err(format!(
                "clipboard text exceeds {MAX_CLIPBOARD_BYTES} byte limit"
            ));
        }
        match self.with_arboard(|cb| cb.set_text(text.to_owned())) {
            Ok(()) => Ok(()),
            Err(arboard_err) => wl_copy_text(text).map_err(|wl_err| {
                format!("arboard failed ({arboard_err}); wl-copy failed ({wl_err})")
            }),
        }
    }
}

fn sanitize_clipboard_text(text: String) -> Option<String> {
    if text.trim().is_empty() || text.len() > MAX_CLIPBOARD_BYTES {
        return None;
    }
    Some(text)
}

/// The read guard, kept separate so the ordering is provable: when the
/// password-manager hint is up, no backend is asked for the text at all.
fn read_text_guarded(private_hint: bool, read: impl FnOnce() -> Option<String>) -> Option<String> {
    if private_hint {
        return None;
    }
    read()
}

fn is_private_mime_list(mime_list: &str) -> bool {
    mime_list.lines().any(|line| {
        line.trim()
            .eq_ignore_ascii_case("x-kde-passwordManagerHint")
    })
}

fn wl_paste_is_private() -> bool {
    wl_paste_is_private_with_bin("wl-paste")
}

fn wl_paste_is_private_with_bin(bin: &str) -> bool {
    let Ok(output) = Command::new(bin)
        .arg("--list-types")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let types = String::from_utf8_lossy(&output.stdout);
    is_private_mime_list(&types)
}

fn wl_paste_text() -> Option<String> {
    wl_paste_text_with_bin("wl-paste")
}

fn wl_paste_text_with_bin(bin: &str) -> Option<String> {
    let mut child = Command::new(bin)
        .arg("--no-newline")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;
    let mut buf = Vec::new();
    stdout
        .take((MAX_CLIPBOARD_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() > MAX_CLIPBOARD_BYTES {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    }
    let status = child.wait().ok()?;
    if !status.success() {
        return None;
    }
    String::from_utf8(buf).ok()
}

fn wl_copy_text(text: &str) -> Result<(), String> {
    wl_copy_text_with_bin("wl-copy", text)
}

fn wl_copy_text_with_bin(bin: &str, text: &str) -> Result<(), String> {
    let mut child = Command::new(bin)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to spawn {bin}: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(text.as_bytes())
            .map_err(|e| format!("failed to write to {bin} stdin: {e}"))?;
    }

    let output = child
        .wait_with_output()
        .map_err(|e| format!("{bin} wait failed: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!(
            "{bin} exited with {}: {}",
            output.status,
            stderr.trim()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constructs_without_panicking_headless() {
        let cb = LinuxClipboard::new();
        // In headless/sandboxed environments without display, read_text returns None cleanly.
        let _ = cb.read_text();
    }

    #[test]
    fn sanitize_skips_empty_whitespace_and_oversized_entries() {
        assert_eq!(sanitize_clipboard_text(String::new()), None);
        assert_eq!(sanitize_clipboard_text("   \n\t  ".to_owned()), None);
        assert_eq!(
            sanitize_clipboard_text("a".repeat(MAX_CLIPBOARD_BYTES + 1)),
            None
        );
        let at_limit = "a".repeat(MAX_CLIPBOARD_BYTES);
        assert_eq!(sanitize_clipboard_text(at_limit.clone()), Some(at_limit));
    }

    #[test]
    fn private_hint_blocks_both_clipboard_backends() {
        // The password-manager hint wins over arboard: the reader must never
        // run, so the secret is never captured.
        let called = std::cell::Cell::new(false);
        let private = read_text_guarded(true, || {
            called.set(true);
            Some("hunter2".to_owned())
        });
        assert_eq!(private, None);
        assert!(!called.get(), "no backend may be read for a private entry");

        // Without the hint the same reader is used, so the guard is the only
        // reason a private entry is skipped.
        let public = read_text_guarded(false, || Some("public text".to_owned()));
        assert_eq!(public, Some("public text".to_owned()));
    }

    #[test]
    fn detects_private_password_manager_mime_hint() {
        assert!(is_private_mime_list(
            "text/plain;charset=utf-8\nx-kde-passwordManagerHint\n"
        ));
        assert!(is_private_mime_list("X-KDE-PASSWORDMANAGERHINT\n"));
        assert!(!is_private_mime_list(
            "text/plain;charset=utf-8\nUTF8_STRING\n"
        ));
    }

    #[test]
    fn write_text_rejects_oversized_payload() {
        let mut cb = LinuxClipboard::new();
        let oversized = "x".repeat(MAX_CLIPBOARD_BYTES + 1);
        let err = cb.write_text(&oversized).unwrap_err();
        assert!(err.contains("byte limit"));
    }

    #[test]
    fn missing_wl_clipboard_binaries_degrade_gracefully() {
        assert!(!wl_paste_is_private_with_bin("/nonexistent/venu-wl-paste"));
        assert_eq!(wl_paste_text_with_bin("/nonexistent/venu-wl-paste"), None);
        let err = wl_copy_text_with_bin("/nonexistent/venu-wl-copy", "hello").unwrap_err();
        assert!(err.contains("failed to spawn"));
    }
}
