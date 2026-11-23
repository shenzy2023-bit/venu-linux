//! Background `codexbar` poller for multi-provider AI usage limits.
//!
//! Polls each configured provider concurrently with a strict per-provider
//! timeout, never logs raw stdout/stderr (avoiding any account email leakage),
//! retains prior data marked stale on errors, and degrades silently when
//! `codexbar` is not installed. Every provider result is written to the shared
//! store the moment its worker finishes, so fast providers (`opencodego`)
//! appear in the notch within a second even while slow ones (`antigravity`)
//! are still running. The latest snapshot is also persisted to
//! `$XDG_RUNTIME_DIR/venu/usage-snapshot.json` so the standalone Settings
//! process can show live data.

use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use venu_core::config::UsageConfig;
use venu_core::notch::usage::{
    apply_codexbar_poll_result, apply_codexbar_provider_result, mark_codexbar_poll_failed,
    mark_codexbar_provider_stale, parse_codexbar_json, provider_usage_store, UsageStore,
};

use crate::runtime_dir::{current_uid, ensure_private_parent_dir, resolve_runtime_path};

/// Slow providers such as `antigravity` take ~20s; leave them room to finish.
const PER_PROVIDER_TIMEOUT: Duration = Duration::from_secs(35);
const POLL_WAIT_STEP: Duration = Duration::from_millis(25);
const MAX_CODEXBAR_OUTPUT_BYTES: usize = 2 * 1024 * 1024;
/// Retry cadence while `codexbar` is not installed, so installing it later
/// works without restarting Venu.
const CODEXBAR_RETRY_BACKOFF: Duration = Duration::from_secs(60);
/// Snapshot path relative to the resolved runtime directory.
const USAGE_SNAPSHOT_NAME: &str = "venu/usage-snapshot.json";
const MAX_SNAPSHOT_BYTES: u64 = 4 * 1024 * 1024;

static SNAPSHOT_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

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
    /// The desktop session is locked: nothing is on screen and nothing may be
    /// spent on it, so no `codexbar` child is spawned until it unlocks.
    paused: bool,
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
                paused: false,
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

    /// Requests an immediate out-of-band poll (Settings "Refresh now" / IPC).
    pub fn trigger_refresh(&self) {
        let (lock, cv) = &*self.shared;
        let Ok(mut state) = lock.lock() else {
            return;
        };
        state.dirty = true;
        state.codexbar_available = true;
        cv.notify_all();
    }

    /// Pauses polling while the desktop session is locked, and resumes it.
    ///
    /// A locked session shows no usage face, and `codexbar` is a fresh process
    /// per provider per poll, so there is nothing worth spending on it. A
    /// resume marks the state dirty: the notch wants current numbers the moment
    /// the lock screen goes away, not one interval later.
    pub fn set_paused(&self, paused: bool) {
        let (lock, cv) = &*self.shared;
        let Ok(mut state) = lock.lock() else {
            return;
        };
        if state.paused == paused {
            return;
        }
        state.paused = paused;
        if !paused {
            state.dirty = true;
            // The pause can have hidden a missing-binary backoff whose flag
            // would otherwise keep the gate shut now: re-check `$PATH`.
            state.codexbar_available = true;
        }
        cv.notify_all();
    }

    /// Whether polling is currently paused for a locked session.
    pub fn is_paused(&self) -> bool {
        self.shared.0.lock().map(|s| s.paused).unwrap_or(false)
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

/// Resolves the persisted usage snapshot path in the private runtime directory.
pub fn usage_snapshot_path() -> PathBuf {
    resolve_runtime_path(
        std::env::var_os("XDG_RUNTIME_DIR").as_deref(),
        std::env::var_os("XDG_CACHE_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
        USAGE_SNAPSHOT_NAME,
        current_uid(),
    )
}

/// Loads the last persisted [`UsageStore`] snapshot, if one exists.
///
/// The standalone Settings process uses this to show live usage data written by
/// the notch process.
pub fn load_usage_snapshot() -> Option<UsageStore> {
    load_usage_snapshot_from(&usage_snapshot_path())
}

fn load_usage_snapshot_from(path: &Path) -> Option<UsageStore> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_SNAPSHOT_BYTES {
        return None;
    }
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Persists the current global usage store snapshot atomically (`0o600`).
pub fn persist_usage_snapshot() {
    let snapshot = provider_usage_store().read().clone();
    let _ = write_snapshot_to(&usage_snapshot_path(), &snapshot);
}

fn write_snapshot_to(path: &Path, store: &UsageStore) -> std::io::Result<()> {
    ensure_private_parent_dir(path)?;
    let json = serde_json::to_vec(store)
        .map_err(|err| std::io::Error::new(ErrorKind::InvalidData, err))?;

    let seq = SNAPSHOT_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut tmp_name = path.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(format!(".tmp-{}-{seq}", std::process::id()));
    let tmp_path = path.with_file_name(tmp_name);

    {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp_path)?;
        file.write_all(&json)?;
        let _ = file.sync_all();
    }
    std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o600))?;
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

/// Canonicalizes a configured provider id into the `codexbar --provider` id.
fn canonical_cli_provider(raw: &str) -> Option<String> {
    let id = raw.trim().to_ascii_lowercase();
    if id.is_empty() || id.contains('@') {
        return None;
    }
    if id == "opencode" {
        Some("opencodego".to_string())
    } else {
        Some(id)
    }
}

/// Deduplicated CLI provider list for one poll cycle (`opencode` -> `opencodego`).
fn poll_targets(providers: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(providers.len());
    for raw in providers {
        let Some(id) = canonical_cli_provider(raw) else {
            continue;
        };
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// Whether the loop may poll right now: configured, `codexbar` present, and the
/// desktop session not locked.
fn polling_allowed(state: &PollerState) -> bool {
    state.enabled && state.codexbar_available && !state.paused
}

fn poller_loop(
    shared: Arc<(Mutex<PollerState>, Condvar)>,
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
) {
    let (lock, cv) = &*shared;
    loop {
        let (interval, providers) = {
            let Ok(mut state) = lock.lock() else {
                return;
            };
            while !state.stop && !polling_allowed(&state) {
                state = match cv.wait(state) {
                    Ok(g) => g,
                    Err(_) => return,
                };
            }
            if state.stop {
                return;
            }
            state.dirty = false;
            (state.interval, state.providers.clone())
        };

        let Some(bin_path) = resolve_codexbar_binary() else {
            // Never sleep forever: retry after a backoff so installing codexbar
            // starts live polling without a Venu restart.
            if !wait_missing_binary_backoff(lock, cv, interval) {
                return;
            }
            continue;
        };
        let bin_str = bin_path.to_string_lossy().to_string();

        let targets = poll_targets(&providers);
        let now_secs = now_epoch_secs();
        let mut outcomes: Vec<PollOutcome> = Vec::with_capacity(targets.len().max(1));

        if targets.is_empty() {
            // No per-provider configuration: fall back to a single `all` poll.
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
                PER_PROVIDER_TIMEOUT,
                now_secs,
            );
            if outcome != PollOutcome::NotFound {
                persist_usage_snapshot();
                if let Some(wake_fn) = &wake {
                    wake_fn();
                }
            }
            outcomes.push(outcome);
        } else {
            // One worker per provider: each applies its own result and wakes the
            // notch as soon as it finishes.
            let results = thread::scope(|scope| {
                let mut handles = Vec::with_capacity(targets.len());
                for provider_id in &targets {
                    let bin = bin_str.clone();
                    let wake_fn = wake.clone();
                    handles.push(scope.spawn(move || {
                        poll_and_apply_provider(&bin, provider_id, wake_fn.as_ref())
                    }));
                }
                handles
                    .into_iter()
                    .map(|handle| handle.join().unwrap_or(PollOutcome::Failed))
                    .collect::<Vec<PollOutcome>>()
            });
            outcomes.extend(results);
        }

        let attempted = outcomes
            .iter()
            .filter(|outcome| **outcome != PollOutcome::NotFound)
            .count();
        let updated = outcomes
            .iter()
            .filter(|outcome| **outcome == PollOutcome::Updated)
            .count();

        if attempted == 0 {
            // The binary vanished between the PATH check and the spawn.
            if !wait_missing_binary_backoff(lock, cv, interval) {
                return;
            }
            continue;
        }

        if updated == 0 {
            // Only when *every* configured provider failed does the whole store
            // go stale; partial failures are marked per provider.
            mark_codexbar_poll_failed(now_secs);
            persist_usage_snapshot();
            if let Some(wake_fn) = &wake {
                wake_fn();
            }
        }

        let Ok(state) = lock.lock() else {
            return;
        };
        if state.stop {
            return;
        }
        if state.paused {
            // Locked: no cadence to keep, just wait for the resume (or a
            // shutdown) instead of spinning through the interval.
            let Ok(mut state) = cv.wait_while(state, |state| !state.stop && state.paused) else {
                return;
            };
            if state.stop {
                return;
            }
            state.dirty = true;
            continue;
        }
        if !state.dirty {
            let _ = cv.wait_timeout(state, interval);
        }
    }
}

/// Sleeps the missing-binary backoff while still honouring stop / config / refresh.
///
/// Returns `false` when the poller was stopped and the loop must exit.
fn wait_missing_binary_backoff(
    lock: &Mutex<PollerState>,
    cv: &Condvar,
    interval: Duration,
) -> bool {
    let backoff = interval.max(CODEXBAR_RETRY_BACKOFF);
    let Ok(mut state) = lock.lock() else {
        return false;
    };
    state.codexbar_available = false;
    let deadline = Instant::now() + backoff;
    loop {
        if state.stop {
            return false;
        }
        // A lock screen during the backoff ends the wait: the top of the loop
        // parks on the pause instead of lingering here.
        if state.dirty || !state.enabled || state.paused {
            break;
        }
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        state = match cv.wait_timeout(state, deadline - now) {
            Ok((guard, _)) => guard,
            Err(_) => return false,
        };
    }
    if state.stop {
        return false;
    }
    state.dirty = false;
    // A pause leaves the availability question open: the top of the loop
    // re-checks `$PATH` once the session unlocks.
    if !state.paused {
        state.codexbar_available = true;
    }
    true
}

/// Runs one provider poll and applies it to the store, persisting + waking on completion.
fn poll_and_apply_provider(
    bin: &str,
    provider_id: &str,
    wake: Option<&Arc<dyn Fn() + Send + Sync>>,
) -> PollOutcome {
    let outcome = poll_provider_with(bin, provider_id, PER_PROVIDER_TIMEOUT, now_epoch_secs());
    if outcome != PollOutcome::NotFound {
        persist_usage_snapshot();
        if let Some(wake_fn) = wake {
            wake_fn();
        }
    }
    outcome
}

fn poll_provider_with(
    bin: &str,
    provider_id: &str,
    timeout: Duration,
    now_secs: u64,
) -> PollOutcome {
    let args = [
        "usage",
        "--provider",
        provider_id,
        "--format",
        "json",
        "--json-only",
    ];
    match run_codexbar_command(bin, &args, timeout) {
        PollCommandResult::NotFound => PollOutcome::NotFound,
        PollCommandResult::Failed => {
            mark_codexbar_provider_stale(provider_id, now_secs);
            PollOutcome::Failed
        }
        PollCommandResult::Ok(raw) | PollCommandResult::Partial(raw) => {
            apply_provider_output(provider_id, &raw, now_secs)
        }
    }
}

/// Parses one provider's payload and applies it, staling only that provider on error.
///
/// A payload without any window for the requested provider (e.g. `codexbar`'s
/// "not configured" error entry) counts as a per-provider failure, never as a
/// healthy empty poll.
fn apply_provider_output(provider_id: &str, raw: &str, now_secs: u64) -> PollOutcome {
    let allowed = [provider_id.to_string()];
    match parse_codexbar_json(raw, &allowed, now_secs) {
        Ok(parsed) if !parsed.is_empty() => {
            for provider in parsed {
                apply_codexbar_provider_result(provider, now_secs);
            }
            PollOutcome::Updated
        }
        _ => {
            // Never mark other providers stale: each worker owns one provider.
            mark_codexbar_provider_stale(provider_id, now_secs);
            PollOutcome::Failed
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

    #[test]
    fn poll_targets_normalizes_opencode_and_deduplicates() {
        let targets = poll_targets(&[
            "opencode".to_string(),
            "opencodego".to_string(),
            "Codex".to_string(),
            "codex".to_string(),
            " ".to_string(),
            "user@example.com".to_string(),
        ]);
        assert_eq!(targets, vec!["opencodego", "codex"]);
        assert!(poll_targets(&[]).is_empty());
    }

    #[test]
    fn per_provider_failure_does_not_stale_other_healthy_providers() {
        with_restored_usage_store(|| {
            let now = 1_795_173_265;
            let codex_json = r#"[{"provider":"codex","rateWindowLabels":{"primary":"Session"},"usage":{"loginMethod":"free","primary":{"usedPercent":19}}}]"#;
            assert_eq!(
                apply_provider_output("codex", codex_json, now),
                PollOutcome::Updated
            );

            // A failing provider only touches itself.
            assert_eq!(
                apply_provider_output("claude", "not json", now + 5),
                PollOutcome::Failed
            );

            // codexbar's "not configured" error entry counts as a failure, not
            // as a healthy empty poll.
            let error_json = r#"[{"provider":"claude","error":{"kind":"provider","message":"No available fetch strategy for claude."}}]"#;
            assert_eq!(
                apply_provider_output("claude", error_json, now + 6),
                PollOutcome::Failed
            );

            let store = venu_core::notch::usage::provider_usage_store();
            let snapshot = store.read();
            let codex = snapshot
                .providers
                .iter()
                .find(|p| p.id == "codex")
                .expect("codex must stay in the store");
            assert!(!codex.stale, "healthy provider must not go stale");
            assert!(snapshot.last_poll_ok, "partial failures stay healthy");
            assert!(
                !snapshot.providers.iter().any(|p| p.id == "claude"),
                "a failed provider with no prior data is simply absent"
            );
        });
    }

    #[test]
    fn opencodego_worker_applies_three_windows_under_the_opencode_alias() {
        with_restored_usage_store(|| {
            let now = 1_795_173_265;
            let fixture = r#"[{"provider":"opencodego","source":"local+cli","usage":{"updatedAt":"2026-11-20T11:14:25Z","primary":{"windowMinutes":300,"usedPercent":3,"resetsAt":"2026-11-20T15:52:46Z"},"secondary":{"windowMinutes":10080,"usedPercent":1,"resetsAt":"2026-11-27T11:14:25Z"},"tertiary":{"windowMinutes":43200,"usedPercent":0,"resetsAt":"2026-12-08T16:02:50Z"}},"rateWindowLabels":{"primary":"5-hour","secondary":"Weekly","tertiary":"Monthly"}}]"#;

            // `opencode` in config still parses the `opencodego` payload.
            assert_eq!(
                apply_provider_output("opencode", fixture, now),
                PollOutcome::Updated
            );

            let store = venu_core::notch::usage::provider_usage_store();
            let snapshot = store.read();
            let provider = snapshot
                .providers
                .iter()
                .find(|p| p.id == "opencodego")
                .expect("opencodego provider");
            assert_eq!(provider.label, "OpenCode");
            assert_eq!(provider.windows.len(), 3);
            assert_eq!(provider.windows[0].label, "5-hour");
            assert_eq!(provider.windows[2].label, "Monthly");
        });
    }

    #[test]
    fn snapshot_write_and_load_round_trip() {
        let base = std::env::temp_dir().join(format!("venu-usage-snap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let path = base.join("venu").join("usage-snapshot.json");

        assert_eq!(load_usage_snapshot_from(&path), None);

        let store = UsageStore {
            providers: vec![venu_core::notch::usage::ProviderUsage {
                id: "opencodego".to_string(),
                label: "OpenCode".to_string(),
                plan: None,
                context_used_pct: None,
                cost_usd: None,
                windows: vec![venu_core::notch::usage::RateWindow {
                    label: "5-hour".to_string(),
                    used_pct: 3.0,
                    resets_at: None,
                    resets_at_secs: None,
                    window_minutes: Some(300),
                }],
                updated_at_secs: 1_795_173_265,
                stale: false,
            }],
            last_poll_secs: 1_795_173_265,
            last_poll_ok: true,
        };
        write_snapshot_to(&path, &store).unwrap();

        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "snapshot must stay private");
        assert_eq!(load_usage_snapshot_from(&path), Some(store));

        // No stray temp files are left behind.
        let leftovers: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn trigger_refresh_marks_the_poller_dirty() {
        let cfg = UsageConfig {
            codexbar_enabled: false,
            poll_interval_secs: 600,
            providers: vec!["opencodego".to_string()],
        };
        let poller = UsagePoller::start(&cfg, None);
        poller.trigger_refresh();
        let (lock, _) = &*poller.shared;
        let state = lock.lock().unwrap();
        assert!(state.dirty);
        assert!(state.codexbar_available);
        drop(state);
        drop(poller);
    }

    #[test]
    fn a_locked_session_holds_the_poll_gate_until_it_resumes() {
        let unlocked = PollerState {
            stop: false,
            enabled: true,
            paused: false,
            interval: Duration::from_secs(600),
            providers: vec!["opencodego".to_string()],
            dirty: false,
            codexbar_available: true,
        };
        assert!(polling_allowed(&unlocked));

        // Locked: nothing the pause does not stop, whatever else says go.
        assert!(
            !polling_allowed(&PollerState {
                paused: true,
                ..unlocked.clone()
            }),
            "a locked session must not spawn codexbar"
        );
        // The old gates keep their meaning.
        assert!(!polling_allowed(&PollerState {
            enabled: false,
            ..unlocked.clone()
        }));
        assert!(!polling_allowed(&PollerState {
            codexbar_available: false,
            ..unlocked.clone()
        }));

        // The handle flips exactly the flag the gate reads, both ways.
        let cfg = UsageConfig {
            codexbar_enabled: false,
            poll_interval_secs: 600,
            providers: vec!["opencodego".to_string()],
        };
        let poller = UsagePoller::start(&cfg, None);
        poller.set_paused(true);
        assert!(poller.is_paused());
        poller.set_paused(false);
        assert!(!poller.is_paused());
        drop(poller);
    }
}
