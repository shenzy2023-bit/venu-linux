//! Background `codexbar` poller for multi-provider AI usage limits.
//!
//! Runs `codexbar usage --provider all --format json` on a configurable cadence
//! with a strict 20-second timeout, never logs raw stdout/stderr (avoiding any
//! account email leakage), retains prior data marked stale on errors, and
//! degrades silently when `codexbar` is not installed.

use std::io::{ErrorKind, Read};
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

        let outcome = poll_once_with(
            "codexbar",
            &["usage", "--provider", "all", "--format", "json"],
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
    match run_codexbar_command(bin, args, timeout) {
        PollCommandResult::Ok(raw) => match parse_codexbar_json(&raw, providers, now_secs) {
            Ok(parsed) => {
                apply_codexbar_poll_result(parsed, now_secs);
                PollOutcome::Updated
            }
            Err(_) => {
                // Do not log raw stdout/stderr: it may contain account emails.
                mark_codexbar_poll_failed(now_secs);
                PollOutcome::Failed
            }
        },
        PollCommandResult::NotFound => PollOutcome::NotFound,
        PollCommandResult::Failed => {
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
    if !status.success() || buf.len() > MAX_CODEXBAR_OUTPUT_BYTES {
        return PollCommandResult::Failed;
    }

    match String::from_utf8(buf) {
        Ok(text) => PollCommandResult::Ok(text),
        Err(_) => PollCommandResult::Failed,
    }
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
}
