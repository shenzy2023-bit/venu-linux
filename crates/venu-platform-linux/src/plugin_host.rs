//! Discovery, sandboxed execution, and the background host for third-party
//! notch plugins.
//!
//! A plugin is a directory holding a `plugin.json` and an entry script. This
//! module is the only place that touches the filesystem and spawns processes
//! for them; the rules (what a manifest may say, what a reply may contain) and
//! the state (what each plugin last reported, how badly it is failing) live in
//! [`venu_core::plugin`].
//!
//! Everything here is deliberately paranoid:
//!
//! - discovery refuses an entry point that resolves outside the plugin's own
//!   directory, so a manifest cannot point Venu at `/usr/bin/curl`;
//! - execution clears the environment and hands the child a small, explicit
//!   set of variables;
//! - a run is killed at the manifest's deadline and its output is capped, so a
//!   hostile or broken plugin cannot hang or flood the overlay.
//!
//! Nothing in here draws. The notch asks [`PluginHost::snapshot`] for the
//! store and renders what the plugins said.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ::notify::{RecommendedWatcher, RecursiveMode, Watcher};
use parking_lot::RwLock;

use venu_core::plugin::{
    PluginId, PluginManifest, PluginMode, PluginRecord, PluginRequest, PluginResponse, PluginStore,
};
use venu_core::Language;

/// The manifest every plugin directory must contain.
pub const MANIFEST_NAME: &str = "plugin.json";

/// Hard cap on what a plugin may write to stdout in one run.
pub const MAX_STDOUT_BYTES: usize = 256 * 1024;

/// Hard cap on what a plugin may write to stderr in one run. The text is only
/// used for the failure line in Settings, never logged wholesale.
pub const MAX_STDERR_BYTES: usize = 8 * 1024;

/// The system-wide plugins directory, owned by the package manager.
pub const SYSTEM_PLUGINS_DIR: &str = "/usr/share/venu/plugins";

/// Per-plugin settings, keyed by plugin id then by setting key.
pub type PluginSettings = BTreeMap<String, BTreeMap<String, serde_json::Value>>;

/// How often the wait loop looks at the child again.
const WAIT_STEP: Duration = Duration::from_millis(5);

/// Longest the worker sleeps without a command. Filesystem events and control
/// messages interrupt it sooner.
const IDLE_WAIT: Duration = Duration::from_secs(5);

/// How long to keep draining a pipe after the child is gone. A plugin that
/// hands its stdout to a background process gets this much, then we move on.
const READER_GRACE: Duration = Duration::from_millis(100);

/// `$XDG_CONFIG_HOME/venu/plugins`, or `~/.config/venu/plugins`.
///
/// `None` when neither `XDG_CONFIG_HOME` nor `HOME` is set, which means there
/// is nowhere to look for user plugins.
pub fn user_plugins_dir() -> Option<PathBuf> {
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(|home| PathBuf::from(home).join(".config"))
        })?;
    Some(config_home.join("venu").join("plugins"))
}

/// `/usr/share/venu/plugins`, where distribution packages install plugins.
pub fn system_plugins_dir() -> PathBuf {
    PathBuf::from(SYSTEM_PLUGINS_DIR)
}

/// Scan `dirs` for plugin directories.
///
/// Only immediate subdirectories of each directory are considered, in the
/// order the directories were given, so a user plugin shadows a system plugin
/// with the same id. A directory that has no `plugin.json` is not a plugin and
/// is skipped silently; a directory that *has* one but whose manifest, entry
/// point or settings are unusable is skipped with a line on stderr, because
/// silently doing nothing is the hardest failure to debug.
///
/// `disabled_ids` are the plugins the user switched off: they are still
/// discovered (so Settings can list and re-enable them) but marked
/// [`PluginRecord::enabled`] `false`.
pub fn discover_plugins(dirs: &[PathBuf], disabled_ids: &[String]) -> Vec<PluginRecord> {
    let mut seen: BTreeSet<PluginId> = BTreeSet::new();
    let mut records = Vec::new();

    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        let mut children: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        children.sort();

        for plugin_dir in children {
            let Some(record) = load_plugin(&plugin_dir, disabled_ids) else {
                continue;
            };
            if !seen.insert(record.manifest.id.clone()) {
                // First directory wins, matching how the notch lists them.
                continue;
            }
            records.push(record);
        }
    }

    records
}

/// Read and validate one plugin directory. `None` means "not a usable plugin",
/// with the reason already on stderr.
fn load_plugin(plugin_dir: &Path, disabled_ids: &[String]) -> Option<PluginRecord> {
    let manifest_path = plugin_dir.join(MANIFEST_NAME);
    if !manifest_path.is_file() {
        // Not a plugin directory at all: no complaint.
        return None;
    }

    let raw = match fs::read_to_string(&manifest_path) {
        Ok(raw) => raw,
        Err(err) => {
            eprintln!(
                "[venu-plugins] cannot read {}: {err}",
                manifest_path.display()
            );
            return None;
        }
    };

    let mut manifest: PluginManifest = match serde_json::from_str(&raw) {
        Ok(manifest) => manifest,
        Err(err) => {
            eprintln!(
                "[venu-plugins] invalid manifest {}: {err}",
                manifest_path.display()
            );
            return None;
        }
    };

    if let Err(err) = manifest.validate() {
        eprintln!(
            "[venu-plugins] rejected manifest {}: {err}",
            manifest_path.display()
        );
        return None;
    }

    // The entry must be a real file inside the plugin's own directory. Both
    // sides are canonicalized so a symlink cannot walk the entry out of the
    // plugin (and `..` is already refused by the manifest validation).
    let entry_path = plugin_dir.join(&manifest.entry);
    let dir_canon = match fs::canonicalize(plugin_dir) {
        Ok(path) => path,
        Err(err) => {
            eprintln!(
                "[venu-plugins] cannot resolve {}: {err}",
                plugin_dir.display()
            );
            return None;
        }
    };
    let entry_canon = match fs::canonicalize(&entry_path) {
        Ok(path) => path,
        Err(err) => {
            eprintln!(
                "[venu-plugins] plugin `{}` entry {} is unusable: {err}",
                manifest.id,
                entry_path.display()
            );
            return None;
        }
    };
    if !entry_canon.starts_with(&dir_canon) {
        eprintln!(
            "[venu-plugins] plugin `{}` entry {} escapes its directory",
            manifest.id,
            entry_path.display()
        );
        return None;
    }
    if !entry_canon.is_file() {
        eprintln!(
            "[venu-plugins] plugin `{}` entry {} is not a file",
            manifest.id,
            entry_path.display()
        );
        return None;
    }

    let id = manifest.id.clone();
    let enabled = !disabled_ids.iter().any(|disabled| disabled == id.as_str());
    let mut record = PluginRecord::new(manifest, plugin_dir.to_path_buf());
    // Store the resolved file so the spawn never re-resolves a symlink.
    record.entry_path = entry_canon;
    record.enabled = enabled;
    Some(record)
}

/// Run `record`'s entry point once with `request` on stdin and read its reply.
///
/// The child gets a cleared environment plus [`SANITIZED_ENV`] variables, runs
/// with the plugin directory as its working directory, and is killed once the
/// manifest's `timeout_ms` elapses. Output over [`MAX_STDOUT_BYTES`] or
/// [`MAX_STDERR_BYTES`] is an error rather than something to parse.
pub fn execute_plugin_once(
    record: &PluginRecord,
    request: &PluginRequest,
) -> Result<PluginResponse, String> {
    let id = record.id().clone();
    let mut payload = serde_json::to_vec(request)
        .map_err(|err| format!("plugin `{id}`: request is not serializable: {err}"))?;
    payload.push(b'\n');

    let mut child = build_command(record, request)
        .spawn()
        .map_err(|err| format!("plugin `{id}` could not be started: {err}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        // A plugin that answers without reading stdin closes the pipe early;
        // that is its business, not a failure of the run.
        let _ = stdin.write_all(&payload);
    }

    let stdout_reader = child
        .stdout
        .take()
        .map(|out| CappedOutput::spawn(out, MAX_STDOUT_BYTES));
    let stderr_reader = child
        .stderr
        .take()
        .map(|err| CappedOutput::spawn(err, MAX_STDERR_BYTES));

    let timeout = Duration::from_millis(record.manifest.timeout_ms.max(1));
    let status = wait_with_deadline(&mut child, timeout);
    let stdout = stdout_reader
        .map(|reader| reader.finish(READER_GRACE))
        .unwrap_or_default();
    let stderr = stderr_reader
        .map(|reader| reader.finish(READER_GRACE))
        .unwrap_or_default();

    let Some(status) = status else {
        return Err(format!(
            "plugin `{id}` timed out after {} ms and was killed",
            record.manifest.timeout_ms
        ));
    };

    if stdout.len() > MAX_STDOUT_BYTES {
        return Err(format!(
            "plugin `{id}` wrote {} bytes to stdout, over the {MAX_STDOUT_BYTES}-byte limit",
            stdout.len()
        ));
    }
    if stderr.len() > MAX_STDERR_BYTES {
        return Err(format!(
            "plugin `{id}` wrote {} bytes to stderr, over the {MAX_STDERR_BYTES}-byte limit",
            stderr.len()
        ));
    }
    // A plugin that fails must not have its last words treated as a reply,
    // even when the failure output happens to parse as JSON.
    if !status.success() {
        return Err(format!(
            "plugin `{id}` exited with {status}{}",
            stderr_hint(&stderr)
        ));
    }

    let text = String::from_utf8(stdout)
        .map_err(|_| format!("plugin `{id}` wrote non-UTF-8 output to stdout"))?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(format!(
            "plugin `{id}` wrote nothing to stdout{}",
            stderr_hint(&stderr)
        ));
    }

    serde_json::from_str(trimmed).map_err(|err| {
        format!(
            "plugin `{id}` returned invalid JSON: {err}{}",
            stderr_hint(&stderr)
        )
    })
}

/// The environment a plugin is allowed to see. Everything else is dropped.
const SANITIZED_ENV: [&str; 3] = ["HOME", "XDG_CONFIG_HOME", "XDG_RUNTIME_DIR"];

fn build_command(record: &PluginRecord, request: &PluginRequest) -> Command {
    let mut command = Command::new(&record.entry_path);
    command
        .current_dir(&record.root_dir)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let path = std::env::var_os("PATH")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| OsString::from("/usr/local/bin:/usr/bin:/bin"));
    command.env("PATH", path);
    for key in SANITIZED_ENV {
        if let Some(value) = std::env::var_os(key).filter(|value| !value.is_empty()) {
            command.env(key, value);
        }
    }
    command
        .env("VENU_PLUGIN_ID", record.id().as_str())
        .env("VENU_PLUGIN_DIR", &record.root_dir)
        .env("VENU_LANG", request.lang.as_str());
    command
}

/// One of the child's output pipes, drained on its own thread.
///
/// The bytes land in a shared buffer as they arrive, so a plugin that leaks
/// its pipe into a background process can never wedge the runner: we stop
/// waiting after a short grace period and keep whatever was written.
struct CappedOutput {
    buffer: Arc<Mutex<Vec<u8>>>,
    reader: JoinHandle<()>,
}

impl CappedOutput {
    fn spawn<R: Read + Send + 'static>(reader: R, cap: usize) -> Self {
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&buffer);
        let reader = thread::spawn(move || {
            // One byte past the cap so an overrun is detectable.
            let mut reader = reader.take(cap as u64 + 1);
            let mut chunk = [0u8; 4096];
            loop {
                match reader.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let mut sink = sink.lock().unwrap_or_else(|err| err.into_inner());
                        sink.extend_from_slice(&chunk[..n]);
                    }
                }
            }
        });
        Self { buffer, reader }
    }

    /// Wait up to `grace` for the pipe to close, then take what arrived.
    fn finish(self, grace: Duration) -> Vec<u8> {
        let deadline = Instant::now() + grace;
        while !self.reader.is_finished() && Instant::now() < deadline {
            thread::sleep(WAIT_STEP);
        }
        let bytes = self
            .buffer
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone();
        // Detaching a reader still stuck on a leaked pipe is deliberate: the
        // thread ends by itself once the last writer goes away.
        drop(self.reader);
        bytes
    }
}

fn wait_with_deadline(child: &mut Child, timeout: Duration) -> Option<ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) => {}
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
        if Instant::now() >= deadline {
            // The child may have exited just as the deadline passed; reap it
            // instead of reporting a timeout for a finished run.
            if let Ok(Some(status)) = child.try_wait() {
                return Some(status);
            }
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        thread::sleep(WAIT_STEP);
    }
}

/// A short, single-line tail of stderr for the failure message.
fn stderr_hint(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let text = text.trim();
    if text.is_empty() {
        return String::new();
    }
    let snippet: String = text.chars().take(200).collect();
    format!(" (stderr: {snippet})")
}

/// Messages the worker thread handles. The filesystem watcher, the IPC server
/// and the Settings window all speak to the host through this channel, which
/// keeps every plugin run on one thread.
enum HostCommand {
    /// Re-scan the plugin directories.
    Reload,
    /// Nothing to do; used to interrupt the worker's wait.
    Wake,
    TriggerAction {
        id: PluginId,
        action_id: String,
    },
    /// Boxed to keep this channel message small; a response dwarfs the rest.
    ApplyPush {
        id: PluginId,
        response: Box<PluginResponse>,
    },
    UpdateConfig {
        disabled_ids: Vec<String>,
        settings: PluginSettings,
        lang: Language,
        theme: String,
    },
    Shutdown,
}

/// Everything the worker needs to build requests and rescan.
struct HostState {
    dirs: Vec<PathBuf>,
    disabled_ids: Vec<String>,
    settings: PluginSettings,
    lang: Language,
    theme: String,
}

impl HostState {
    fn request_for(&self, id: &PluginId) -> PluginRequest {
        PluginRequest::render(self.lang.code(), self.theme.clone())
            .with_settings(self.settings_for(id))
    }

    fn action_request(&self, id: &PluginId, action_id: &str) -> PluginRequest {
        PluginRequest::action(action_id, None, self.lang.code(), self.theme.clone())
            .with_settings(self.settings_for(id))
    }

    fn settings_for(&self, id: &PluginId) -> BTreeMap<String, serde_json::Value> {
        self.settings.get(id.as_str()).cloned().unwrap_or_default()
    }

    fn reload(&self, store: &RwLock<PluginStore>) {
        let discovered = discover_plugins(&self.dirs, &self.disabled_ids);
        let mut store = store.write();
        store.replace_discovered(discovered);
        // `replace_discovered` deliberately keeps the runtime `enabled` flag of
        // plugins that were already known, so the persisted disabled list has
        // to be applied again after every rescan.
        let disabled: BTreeSet<&str> = self
            .disabled_ids
            .iter()
            .map(std::string::String::as_str)
            .collect();
        let ids: Vec<PluginId> = store
            .list()
            .iter()
            .map(|record| record.id().clone())
            .collect();
        for id in ids {
            let _ = store.set_enabled(&id, !disabled.contains(id.as_str()));
        }
    }
}

/// Owns the plugin store and the single thread that runs plugins.
///
/// Polls, filesystem rescans and pushes all funnel through the worker, so two
/// runs of the same plugin can never overlap and the store is only mutated in
/// one place.
pub struct PluginHost {
    store: Arc<RwLock<PluginStore>>,
    paused: Arc<AtomicBool>,
    tx: Sender<HostCommand>,
    /// Kept alive for its side effect: dropping the watcher ends hot reload.
    _watcher: Option<RecommendedWatcher>,
    thread: Option<JoinHandle<()>>,
}

impl PluginHost {
    /// Scan `dirs` once, then keep them fresh in the background.
    ///
    /// `settings` is keyed by plugin id, `lang` and `theme` are passed to every
    /// plugin so it can answer in the user's language and colours.
    pub fn new(
        dirs: Vec<PathBuf>,
        disabled_ids: Vec<String>,
        settings: PluginSettings,
        lang: Language,
        theme: String,
    ) -> Self {
        let store = Arc::new(RwLock::new(PluginStore::new()));
        let state = HostState {
            dirs,
            disabled_ids,
            settings,
            lang,
            theme,
        };
        // Discover synchronously so `snapshot()` is already correct when the
        // caller gets the host back.
        state.reload(&store);

        let paused = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let watcher = spawn_watcher(&state.dirs, tx.clone());

        let thread = {
            let store = Arc::clone(&store);
            let paused = Arc::clone(&paused);
            thread::Builder::new()
                .name("venu-plugin-host".to_string())
                .spawn(move || worker_loop(store, paused, rx, state))
                .ok()
        };

        Self {
            store,
            paused,
            tx,
            _watcher: watcher,
            thread,
        }
    }

    /// The live store, for the notch, Settings and the webhook bridge.
    pub fn snapshot(&self) -> Arc<RwLock<PluginStore>> {
        Arc::clone(&self.store)
    }

    /// A counter that moves whenever the store changed.
    ///
    /// The frame loop reads this once per dispatch: a background poll, a push
    /// or a rescan all land on the worker thread, and comparing a counter is
    /// the cheapest way to notice one landed without diffing every record (or
    /// keeping the lock while a frame paints).
    pub fn revision(&self) -> u64 {
        self.store.read().revision()
    }

    /// Re-scan the plugin directories.
    pub fn reload(&self) {
        let _ = self.tx.send(HostCommand::Reload);
    }

    /// Stop (or resume) polling while the session is locked.
    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Release);
        let _ = self.tx.send(HostCommand::Wake);
    }

    /// Ask one plugin what `action_id` means.
    pub fn trigger_action(&self, id: &PluginId, action_id: &str) {
        let _ = self.tx.send(HostCommand::TriggerAction {
            id: id.clone(),
            action_id: action_id.to_string(),
        });
    }

    /// Accept a reply a plugin pushed through the webhook.
    pub fn apply_push(&self, id: &PluginId, response: PluginResponse) {
        let _ = self.tx.send(HostCommand::ApplyPush {
            id: id.clone(),
            response: Box::new(response),
        });
    }

    /// Apply changed settings without restarting the host.
    pub fn update_config(
        &self,
        disabled_ids: Vec<String>,
        settings: PluginSettings,
        lang: Language,
        theme: String,
    ) {
        let _ = self.tx.send(HostCommand::UpdateConfig {
            disabled_ids,
            settings,
            lang,
            theme,
        });
    }
}

impl Drop for PluginHost {
    fn drop(&mut self) {
        let _ = self.tx.send(HostCommand::Shutdown);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

/// Watch the user plugins directory (and any extra scan directory) for edits.
///
/// Every event asks the worker for a rescan; the worker coalesces bursts, so
/// an editor writing a file in five steps costs one scan.
fn spawn_watcher(dirs: &[PathBuf], tx: Sender<HostCommand>) -> Option<RecommendedWatcher> {
    let mut targets: Vec<PathBuf> = Vec::new();
    for dir in user_plugins_dir().into_iter().chain(dirs.iter().cloned()) {
        if dir.is_dir() && !targets.contains(&dir) {
            targets.push(dir);
        }
    }
    if targets.is_empty() {
        return None;
    }

    let mut watcher =
        ::notify::recommended_watcher(move |res: ::notify::Result<::notify::Event>| {
            if res.is_ok() {
                let _ = tx.send(HostCommand::Reload);
            }
        })
        .ok()?;

    let mut watching = false;
    for dir in &targets {
        if watcher.watch(dir, RecursiveMode::Recursive).is_ok() {
            watching = true;
        }
    }
    if watching {
        Some(watcher)
    } else {
        None
    }
}

fn worker_loop(
    store: Arc<RwLock<PluginStore>>,
    paused: Arc<AtomicBool>,
    rx: Receiver<HostCommand>,
    mut state: HostState,
) {
    loop {
        if !paused.load(Ordering::Relaxed) {
            poll_due(&store, &state);
        }

        let wait = if paused.load(Ordering::Relaxed) {
            IDLE_WAIT
        } else {
            next_poll_wait(&store.read(), Instant::now())
        };

        let first = match rx.recv_timeout(wait) {
            Ok(command) => command,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };

        // Drain whatever else is already queued and act on it in one pass, so
        // a burst of filesystem events costs a single rescan.
        let mut batch = vec![first];
        while let Ok(command) = rx.try_recv() {
            batch.push(command);
        }

        let mut reload = false;
        let mut stop = false;
        for command in batch {
            match command {
                HostCommand::Shutdown => stop = true,
                HostCommand::Wake => {}
                HostCommand::Reload => reload = true,
                HostCommand::TriggerAction { id, action_id } => {
                    run_action(&store, &state, &id, &action_id);
                }
                HostCommand::ApplyPush { id, response } => {
                    store
                        .write()
                        .update_snapshot(&id, *response, Instant::now());
                }
                HostCommand::UpdateConfig {
                    disabled_ids,
                    settings,
                    lang,
                    theme,
                } => {
                    state.disabled_ids = disabled_ids;
                    state.settings = settings;
                    state.lang = lang;
                    state.theme = theme;
                    reload = true;
                }
            }
        }
        if stop {
            break;
        }
        if reload {
            state.reload(&store);
        }
    }
}

fn poll_due(store: &Arc<RwLock<PluginStore>>, state: &HostState) {
    let due = store.read().due_for_poll(Instant::now());
    for id in due {
        let record = store.read().get(&id).cloned();
        let Some(record) = record else {
            continue;
        };
        if !record.enabled {
            continue;
        }
        let request = state.request_for(&id);
        match execute_plugin_once(&record, &request) {
            Ok(response) => {
                store.write().update_snapshot(&id, response, Instant::now());
            }
            Err(err) => {
                store.write().record_error(&id, err, Instant::now());
            }
        }
    }
}

fn run_action(store: &Arc<RwLock<PluginStore>>, state: &HostState, id: &PluginId, action_id: &str) {
    let record = store.read().get(id).cloned();
    let Some(record) = record else {
        return;
    };
    if !record.enabled {
        return;
    }
    let request = state.action_request(id, action_id);
    match execute_plugin_once(&record, &request) {
        Ok(response) => {
            store.write().update_snapshot(id, response, Instant::now());
        }
        Err(err) => {
            store.write().record_error(id, err, Instant::now());
        }
    }
}

/// How long the worker may sleep before a poll becomes due.
fn next_poll_wait(store: &PluginStore, now: Instant) -> Duration {
    let mut wait = IDLE_WAIT;
    for record in store.list() {
        if !record.enabled || record.manifest.mode != PluginMode::Poll {
            continue;
        }
        let due_in = match record.next_retry_after {
            Some(retry) => retry.saturating_duration_since(now),
            None => match record.last_updated {
                Some(at) => (at + Duration::from_secs(record.manifest.interval_secs))
                    .saturating_duration_since(now),
                None => Duration::ZERO,
            },
        };
        wait = wait.min(due_in);
    }
    wait
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::time::{SystemTime, UNIX_EPOCH};

    use venu_core::plugin::{LocalizedText, API_VERSION};

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new(label: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!(
                "venu-plugin-{label}-{}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn manifest(id: &str, mode: PluginMode, timeout_ms: u64) -> PluginManifest {
        PluginManifest {
            api_version: API_VERSION,
            id: PluginId::parse(id).unwrap(),
            name: LocalizedText::plain(id),
            version: "1.0.0".to_string(),
            description: None,
            icon: None,
            entry: "run.sh".to_string(),
            mode,
            interval_secs: 60,
            timeout_ms,
            capabilities: Vec::new(),
            preferred_width: None,
            preferred_height: None,
            settings_schema: Vec::new(),
        }
    }

    fn write_manifest(dir: &Path, manifest: &PluginManifest) {
        fs::create_dir_all(dir).unwrap();
        fs::write(
            dir.join(MANIFEST_NAME),
            serde_json::to_string(manifest).unwrap(),
        )
        .unwrap();
    }

    fn write_script(path: &Path, body: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn plugin(dir: &Path, id: &str, mode: PluginMode, body: &str) -> PathBuf {
        let root = dir.join(id);
        write_script(&root.join("run.sh"), body);
        write_manifest(&root, &manifest(id, mode, 3000));
        root
    }

    fn wait_until(mut cond: impl FnMut() -> bool, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if cond() {
                return true;
            }
            thread::sleep(Duration::from_millis(20));
        }
        cond()
    }

    #[test]
    fn discovers_valid_plugin_manifest_and_entry() {
        let temp = TestDir::new("discover-ok");
        let plugins = temp.path().join("plugins");
        let root = plugin(&plugins, "weather", PluginMode::Poll, "printf '{}'");

        let found = discover_plugins(std::slice::from_ref(&plugins), &[]);
        assert_eq!(found.len(), 1);
        let record = &found[0];
        assert_eq!(record.id().as_str(), "weather");
        assert!(record.enabled);
        assert_eq!(record.manifest.name.resolve(Language::En), "weather");
        assert_eq!(record.root_dir, root);
        assert_eq!(
            record.entry_path,
            fs::canonicalize(root.join("run.sh")).unwrap(),
            "the entry point is resolved once, at discovery time"
        );
        assert!(record.entry_path.is_file());

        // A disabled id is still discovered, just switched off.
        let disabled = discover_plugins(std::slice::from_ref(&plugins), &["weather".to_string()]);
        assert_eq!(disabled.len(), 1);
        assert!(!disabled[0].enabled);

        // A directory without a manifest is not a plugin.
        fs::create_dir_all(plugins.join("not-a-plugin")).unwrap();
        assert_eq!(discover_plugins(&[plugins], &[]).len(), 1);

        // Neither is a directory that does not exist.
        assert!(discover_plugins(&[temp.path().join("missing")], &[]).is_empty());
    }

    #[test]
    fn rejects_path_traversal_and_symlink_escape() {
        let temp = TestDir::new("escape");
        let plugins = temp.path().join("plugins");
        fs::create_dir_all(&plugins).unwrap();

        // 1. A manifest that climbs out with `..`.
        let traversal = plugins.join("traversal");
        write_script(&plugins.join("escape.sh"), "printf '{}'");
        let mut escaping = manifest("traversal", PluginMode::Poll, 3000);
        escaping.entry = "../escape.sh".to_string();
        write_manifest(&traversal, &escaping);

        // 2. An entry that is a symlink to a file outside the plugin.
        let outside = temp.path().join("outside.sh");
        write_script(&outside, "printf '{}'");
        let linked = plugins.join("linked");
        fs::create_dir_all(&linked).unwrap();
        std::os::unix::fs::symlink(&outside, linked.join("run.sh")).unwrap();
        write_manifest(&linked, &manifest("linked", PluginMode::Poll, 3000));

        // 3. An entry reached through a symlinked directory that leaves the
        //    plugin, which no amount of `..` checking would catch.
        let escaped_dir = plugins.join("escaped-dir");
        fs::create_dir_all(&escaped_dir).unwrap();
        std::os::unix::fs::symlink(temp.path(), escaped_dir.join("data")).unwrap();
        let mut through_link = manifest("escaped-dir", PluginMode::Poll, 3000);
        through_link.entry = "data/outside.sh".to_string();
        write_manifest(&escaped_dir, &through_link);

        // 4. A good plugin beside them, to prove the scan is not just empty.
        plugin(&plugins, "honest", PluginMode::Poll, "printf '{}'");

        let found = discover_plugins(&[plugins], &[]);
        let ids: Vec<&str> = found.iter().map(|record| record.id().as_str()).collect();
        assert_eq!(ids, ["honest"], "only the plugin that stays inside is kept");
    }

    #[test]
    fn executes_shell_plugin_and_parses_response() {
        let temp = TestDir::new("run-ok");
        let plugins = temp.path().join("plugins");
        let root = plugin(
            &plugins,
            "hello",
            PluginMode::Poll,
            r#"read -r line
case "$line" in
  *'"event":"render"'*) printf '{"pill":{"title":"Hello"},"status":"ok"}\n' ;;
  *) printf '{"status":{"error":"missing render event"}}\n' ;;
esac"#,
        );
        let record = &discover_plugins(&[plugins], &[])[0];
        assert_eq!(record.root_dir, root);

        let response =
            execute_plugin_once(record, &PluginRequest::render("en", "dark")).expect("a reply");
        assert_eq!(
            response.pill.as_ref().map(|pill| pill.title.as_str()),
            Some("Hello")
        );
        assert!(
            !response.is_error(),
            "the request should have arrived on stdin"
        );
    }

    #[test]
    fn a_plugin_that_exits_nonzero_is_not_trusted_even_with_json() {
        let temp = TestDir::new("exit-code");
        let root = temp.path().join("failing");
        write_script(
            &root.join("run.sh"),
            "printf '{\"pill\":{\"title\":\"stale\"}}\\n'\nexit 3",
        );
        let mut record = PluginRecord::new(manifest("failing", PluginMode::Poll, 3000), &root);
        record.entry_path = root.join("run.sh");

        let err = execute_plugin_once(&record, &PluginRequest::render("en", "dark")).unwrap_err();
        assert!(err.contains("exited with"), "unexpected error: {err}");
    }

    #[test]
    fn kills_plugin_exceeding_timeout() {
        let temp = TestDir::new("timeout");
        let root = temp.path().join("slow");
        write_script(&root.join("run.sh"), "sleep 30");
        let mut record = PluginRecord::new(manifest("slow", PluginMode::Poll, 150), &root);
        record.entry_path = root.join("run.sh");

        let started = Instant::now();
        let err = execute_plugin_once(&record, &PluginRequest::render("en", "dark")).unwrap_err();
        assert!(err.contains("timed out"), "unexpected error: {err}");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the child was not killed promptly: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn rejects_oversized_stdout() {
        let temp = TestDir::new("stdout-cap");
        let root = temp.path().join("chatty");
        // 257 KiB, one kilobyte past the cap.
        write_script(
            &root.join("run.sh"),
            "dd if=/dev/zero bs=1024 count=257 2>/dev/null",
        );
        let mut record = PluginRecord::new(manifest("chatty", PluginMode::Poll, 5000), &root);
        record.entry_path = root.join("run.sh");

        let err = execute_plugin_once(&record, &PluginRequest::render("en", "dark")).unwrap_err();
        assert!(err.contains("stdout"), "unexpected error: {err}");
        assert!(err.contains("limit"), "unexpected error: {err}");
    }

    #[test]
    fn reload_picks_up_added_and_removed_plugins() {
        let temp = TestDir::new("reload");
        let plugins = temp.path().join("plugins");
        // Push mode: nothing is ever spawned, this test is about discovery.
        plugin(&plugins, "alpha", PluginMode::Push, "printf '{}'");

        let host = PluginHost::new(
            vec![plugins.clone()],
            Vec::new(),
            PluginSettings::new(),
            Language::En,
            "dark".to_string(),
        );
        assert_eq!(host.snapshot().read().len(), 1);

        // A new plugin directory appears: the watcher must pick it up.
        let beta = plugins.join("beta");
        fs::create_dir_all(&beta).unwrap();
        // Give the watcher a beat to attach to the fresh directory.
        thread::sleep(Duration::from_millis(150));
        write_script(&beta.join("run.sh"), "printf '{}'");
        write_manifest(&beta, &manifest("beta", PluginMode::Push, 3000));
        assert!(
            wait_until(|| host.snapshot().read().len() == 2, Duration::from_secs(5)),
            "hot reload did not discover the new plugin"
        );

        // Removing it needs no event: an explicit reload is enough.
        fs::remove_dir_all(&beta).unwrap();
        host.reload();
        assert!(
            wait_until(|| host.snapshot().read().len() == 1, Duration::from_secs(5)),
            "reload did not drop the removed plugin"
        );
        assert_eq!(host.snapshot().read().list()[0].id().as_str(), "alpha");

        // Updating the config rescans and applies the new disabled list.
        host.update_config(
            vec!["alpha".to_string()],
            PluginSettings::new(),
            Language::Tr,
            "light".to_string(),
        );
        assert!(
            wait_until(
                || !host.snapshot().read().list()[0].enabled,
                Duration::from_secs(5)
            ),
            "update_config did not switch the plugin off"
        );

        // Pausing must not break the host: it just stops polling.
        host.set_paused(true);
        host.set_paused(false);
        let alpha = PluginId::parse("alpha").unwrap();
        host.apply_push(&alpha, PluginResponse::default());
        host.trigger_action(&alpha, "refresh");
    }

    #[test]
    fn a_push_moves_the_revision_the_overlay_watches() {
        let temp = TestDir::new("revision");
        let plugins = temp.path().join("plugins");
        // Push mode: the only reply this plugin ever sends is the one below.
        plugin(&plugins, "weather", PluginMode::Push, "printf '{}'");

        let host = PluginHost::new(
            vec![plugins],
            Vec::new(),
            PluginSettings::new(),
            Language::En,
            "dark".to_string(),
        );
        // Discovery itself is a change: the notch has to draw the new plugin.
        let discovered = host.revision();
        assert!(discovered > 0, "discovery is a change worth a frame");

        // A push is applied on the worker thread, so the overlay reads the
        // counter a beat later — the same path a frame loop takes.
        let id = PluginId::parse("weather").unwrap();
        host.apply_push(&id, PluginResponse::default());
        assert!(
            wait_until(|| host.revision() > discovered, Duration::from_secs(5)),
            "apply_push did not move the revision"
        );

        // A failure the worker records is a change too: the error card and the
        // failure count are both drawn from it.
        let pushed = host.revision();
        host.snapshot()
            .write()
            .record_error(&id, "boom", Instant::now());
        assert!(
            host.revision() > pushed,
            "an error did not move the revision"
        );
        assert_eq!(
            host.snapshot()
                .read()
                .get(&id)
                .unwrap()
                .last_error
                .as_deref(),
            Some("boom")
        );

        // Reading the counter never changes it, so a frame that repaints for
        // another reason cannot loop on this one.
        let settled = host.revision();
        for _ in 0..10 {
            assert_eq!(host.revision(), settled);
        }
    }
}
