//! Background `codexbar` poller for multi-provider AI usage limits.
//!
//! Runs `codexbar usage --provider all --format json` on a configurable cadence
//! with a strict 20-second timeout, never logs raw stdout/stderr (avoiding any
//! account email leakage), retains prior data marked stale on errors, and
//! degrades silently when `codexbar` is not installed.

use std::io::{ErrorKind, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use venu_core::config::UsageConfig;
use venu_core::notch::usage::{
    apply_codexbar_poll_result, mark_codexbar_poll_failed, parse_codexbar_json,
};

const POLL_TIMEOUT: Duration = Duration::from_secs(20);
const POLL_WAIT_STEP: Duration = Duration::from_millis(25);
const MAX_CODEXBAR_OUTPUT_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
enum PollCommandResult {
    Ok(String),
    Partial(String),
    NotFound,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PollOutcome {
    Updated,
    NotFound,
    Failed,
}

#[derive(Debug, Clone)]
struct PollerState {
    stop: bool,
    enabled: bool,
    interval: Duration,
    providers: Vec<String>,
    dirty: bool,
    codexbar_available: bool,
}

/// Owns the background `codexbar` polling thread and wakes the Wayland loop on updates.
pub struct UsagePoller {
    shared: Arc<(Mutex<PollerState>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl UsagePoller {
    /// Spawns a background poller configured by `cfg`.
    pub fn start(cfg: &UsageConfig, wake: Option<Arc<dyn Fn() + Send + Sync>>) -> Self {
        let shared = Arc::new((
            Mutex::new(PollerState {
                stop: false,
                enabled: cfg.codexbar_enabled,
                interval: Duration::from_secs(cfg.safe_poll_interval_secs()),
                providers: cfg.providers.clone(),
                dirty: true,
                codexbar_available: true,
            }),
            Condvar::new(),
        ));
        let shared_bg = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("venu-usage-poller".to_string())
            .spawn(move || poller_loop(shared_bg, wake))
            .ok();
        Self { shared, thread }
    }

    /// Applies updated configuration, waking the poller only if relevant settings changed.
    pub fn update_config(&self, cfg: &UsageConfig) {
        let new_interval = Duration::from_secs(cfg.safe_poll_interval_secs());
        let (lock, cv) = &*self.shared;
        let Ok(mut state) = lock.lock() else {
            return;
        };
        if state.enabled != cfg.codexbar_enabled
            || state.interval != new_interval
            || state.providers != cfg.providers
        {
            state.enabled = cfg.codexbar_enabled;
            state.interval = new_interval;
            state.providers = cfg.providers.clone();
            state.codexbar_available = true;
            state.dirty = true;
            cv.notify_all();
        }
    }

    /// Returns whether `codexbar` was found on `$PATH`.
    pub fn codexbar_available(&self) -> bool {
        self.shared
            .0
            .lock()
            .map(|s| s.codexbar_available)
            .unwrap_or(false)
    }
}

impl Drop for UsagePoller {
    fn drop(&mut self) {
        let (lock, cv) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state.stop = true;
            cv.notify_all();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn poller_loop(
    shared: Arc<(Mutex<PollerState>, Condvar)>,
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
) {
    let (lock, cv) = &*shared;
    loop {
        let (enabled, interval, providers, available) = {
            let Ok(mut state) = lock.lock() else {
                return;
            };
            while !state.stop && (!state.enabled || !state.codexbar_available) {
                state = match cv.wait(state) {
                    Ok(g) => g,
                    Err(_) => return,
                };
            }
            if state.stop {
                return;
            }
            state.dirty = false;
            (
                state.enabled,
                state.interval,
                state.providers.clone(),
                state.codexbar_available,
            )
        };

        if !enabled || !available {
            continue;
        }

        let Some(bin_path) = resolve_codexbar_binary() else {
            if let Ok(mut state) = lock.lock() {
                state.codexbar_available = false;
            }
            continue;
        };
        let bin_str = bin_path.to_string_lossy();

        let outcome = poll_once_with(
            &bin_str,
            &[
                "usage",
                "--provider",
                "all",
                "--format",
                "json",
                "--json-only",
            ],
            &providers,
            POLL_TIMEOUT,
            now_epoch_secs(),
        );

        match outcome {
            PollOutcome::Updated | PollOutcome::Failed => {
                if let Some(wake_fn) = &wake {
                    wake_fn();
                }
            }
            PollOutcome::NotFound => {
                if let Ok(mut state) = lock.lock() {
                    state.codexbar_available = false;
                }
                continue;
            }
        }

        let Ok(state) = lock.lock() else {
            return;
        };
        if state.stop {
            return;
        }
        if !state.dirty {
            let _ = cv.wait_timeout(state, interval);
        }
    }
}

fn is_executable_file(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|meta| meta.is_file() && (meta.permissions().mode() & 0o111) != 0)
        .unwrap_or(false)
}

fn resolve_codexbar_binary() -> Option<PathBuf> {
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let candidate = dir.join("codexbar");
            if is_executable_file(&candidate) {
                return Some(candidate);
            }
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let candidate = PathBuf::from(home).join(".local/bin/codexbar");
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// Returns whether an executable `codexbar` binary is currently available.
pub fn is_codexbar_available() -> bool {
    resolve_codexbar_binary().is_some()
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn poll_once_with(
    bin: &str,
    args: &[&str],
    providers: &[String],
    timeout: Duration,
    now_secs: u64,
) -> PollOutcome {
    let (raw, allow_empty) = match run_codexbar_command(bin, args, timeout) {
        PollCommandResult::Ok(raw) => (raw, true),
        PollCommandResult::Partial(raw) => (raw, false),
        PollCommandResult::NotFound => return PollOutcome::NotFound,
        PollCommandResult::Failed => {
            mark_codexbar_poll_failed(now_secs);
            return PollOutcome::Failed;
        }
    };
    match parse_codexbar_json(&raw, providers, now_secs) {
        Ok(parsed) if allow_empty || !parsed.is_empty() => {
            apply_codexbar_poll_result(parsed, now_secs);
            PollOutcome::Updated
        }
        _ => {
            // Do not log raw stdout/stderr: it may contain account emails.
            mark_codexbar_poll_failed(now_secs);
            PollOutcome::Failed
        }
    }
}

fn run_codexbar_command(bin: &str, args: &[&str], timeout: Duration) -> PollCommandResult {
    let mut child = match Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(err) if err.kind() == ErrorKind::NotFound => return PollCommandResult::NotFound,
        Err(_) => return PollCommandResult::Failed,
    };

    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return PollCommandResult::Failed;
    };

    let reader_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout
            .take((MAX_CODEXBAR_OUTPUT_BYTES + 1) as u64)
            .read_to_end(&mut buf);
        buf
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                thread::sleep(POLL_WAIT_STEP);
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };

    let buf = reader_handle.join().unwrap_or_default();
    let Some(status) = status else {
        return PollCommandResult::Failed;
    };
    if buf.len() > MAX_CODEXBAR_OUTPUT_BYTES {
        return PollCommandResult::Failed;
    }
    if status.success() {
        return String::from_utf8(buf)
            .map(PollCommandResult::Ok)
            .unwrap_or(PollCommandResult::Failed);
    }
    if buf.is_empty() {
        return PollCommandResult::Failed;
    }
    String::from_utf8(buf)
        .map(PollCommandResult::Partial)
        .unwrap_or(PollCommandResult::Failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_binary_returns_not_found_without_marking_failed() {
        let outcome = poll_once_with(
            "/nonexistent/venu-codexbar-missing",
            &[],
            &[],
            Duration::from_secs(1),
            1_795_173_265,
        );
        assert_eq!(outcome, PollOutcome::NotFound);
    }

    #[test]
    fn slow_process_triggers_timeout_and_kills_child() {
        let start = Instant::now();
        let res = run_codexbar_command("sleep", &["5"], Duration::from_millis(120));
        let elapsed = start.elapsed();
        assert_eq!(res, PollCommandResult::Failed);
        assert!(
            elapsed < Duration::from_secs(2),
            "timeout kill took too long: {elapsed:?}"
        );
    }

    #[test]
    fn valid_json_stdout_parses_without_leaking_emails() {
        let fixture = r#"[{"provider":"codex","rateWindowLabels":{"primary":"Session"},"usage":{"accountEmail":"secret@example.com","loginMethod":"free","primary":{"usedPercent":19,"resetsAt":"2026-12-08T16:02:50Z"}}}]"#;
        let res = run_codexbar_command("printf", &["%s", fixture], Duration::from_secs(2));
        let PollCommandResult::Ok(raw) = res else {
            panic!("expected Ok from printf, got {res:?}");
        };
        let parsed = parse_codexbar_json(&raw, &["codex".to_string()], 1_795_173_265).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].id, "codex");
        assert_eq!(parsed[0].windows[0].used_pct, 19.0);
        assert!(!format!("{parsed:?}").contains("secret@example.com"));
    }

    #[test]
    fn disabled_poller_starts_and_stops_cleanly() {
        let cfg = UsageConfig {
            codexbar_enabled: false,
            poll_interval_secs: 60,
            providers: vec!["claude".to_string()],
        };
        let poller = UsagePoller::start(&cfg, None);
        assert!(poller.codexbar_available());
        drop(poller);
    }

    #[test]
    fn executable_file_check_rejects_missing_and_non_exec() {
        let missing = PathBuf::from("/nonexistent/venu-missing-codexbar-bin");
        assert!(!is_executable_file(&missing));

        let temp_path = std::env::temp_dir().join(format!(
            "venu-codexbar-exec-check-{}.sh",
            std::process::id()
        ));
        std::fs::write(&temp_path, b"#!/bin/sh\nexit 0\n").unwrap();

        let mut perms = std::fs::metadata(&temp_path).unwrap().permissions();
        perms.set_mode(0o644);
        std::fs::set_permissions(&temp_path, perms).unwrap();
        let non_exec_ok = !is_executable_file(&temp_path);

        let mut perms = std::fs::metadata(&temp_path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&temp_path, perms).unwrap();
        let exec_ok = is_executable_file(&temp_path);

        let _ = std::fs::remove_file(&temp_path);
        assert!(non_exec_ok);
        assert!(exec_ok);
    }

    fn with_restored_usage_store(f: impl FnOnce()) {
        static STORE_TEST_LOCK: Mutex<()> = Mutex::new(());
        let _guard = STORE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let store = venu_core::notch::usage::provider_usage_store();
        let prev = store.read().clone();
        struct Restore(venu_core::notch::usage::UsageStore);
        impl Drop for Restore {
            fn drop(&mut self) {
                *venu_core::notch::usage::provider_usage_store().write() = self.0.clone();
            }
        }
        let _restore = Restore(prev);
        f();
    }

    #[test]
    fn nonzero_exit_with_valid_json_stdout_parses_available_providers() {
        with_restored_usage_store(|| {
            let script = r#"printf '%s' '[{"provider":"claude","error":{"code":1,"message":"not configured"}},{"provider":"codex","rateWindowLabels":{"primary":"Session"},"usage":{"loginMethod":"free","primary":{"usedPercent":19,"resetsAt":"2026-12-08T16:02:50Z"}}}]'; exit 1"#;
            let outcome = poll_once_with(
                "sh",
                &["-c", script],
                &["claude".to_string(), "codex".to_string()],
                Duration::from_secs(2),
                1_795_173_265,
            );
            assert_eq!(outcome, PollOutcome::Updated);
            let store = venu_core::notch::usage::provider_usage_store();
            let snapshot = store.read();
            let codex = snapshot
                .providers
                .iter()
                .find(|p| p.id == "codex")
                .expect("expected codex provider after partial poll");
            assert_eq!(codex.windows[0].used_pct, 19.0);
        });
    }

    #[test]
    fn nonzero_exit_with_all_errors_marks_poll_failed() {
        with_restored_usage_store(|| {
            let script = r#"printf '%s' '[{"provider":"claude","error":{"code":1,"message":"not configured"}}]' ; exit 1"#;
            let outcome = poll_once_with(
                "sh",
                &["-c", script],
                &["claude".to_string()],
                Duration::from_secs(2),
                1_795_173_265,
            );
            assert_eq!(outcome, PollOutcome::Failed);
            assert!(
                !venu_core::notch::usage::provider_usage_store()
                    .read()
                    .last_poll_ok
            );
        });
    }
}
