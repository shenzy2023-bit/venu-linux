//! Linux global keyboard shortcuts via `org.freedesktop.portal.GlobalShortcuts`
//! (v2), degrading gracefully with clear KDE Custom Shortcuts guidance when an
//! interactive portal session or pre-bound shortcuts are not available.
//!
//! Startup only *attaches*: it creates a portal session, reads whatever is
//! already bound with `ListShortcuts`, and listens for `Activated`. It never
//! calls `BindShortcuts`, because that opens an interactive system dialog and
//! nobody asked for one. Binding is an explicit act: the Bind button on
//! General › Controls raises a request through [`request_bind`], and
//! [`LinuxGlobalHotkeys::poll_triggered`] — the loop that owns the session —
//! serves it with [`LinuxGlobalHotkeys::bind_requested`]. That runs the dialog,
//! records the per-row [`HotkeyStatus`], and the listener attached at startup
//! then delivers the shortcut.
//!
//! A failed attach is never cached for good: [`LinuxGlobalHotkeys`] remembers
//! it for [`ATTACH_RETRY_AFTER`] so startup does not hammer the bus, then
//! retries on the next registration. Config reloads therefore pick up a portal
//! that appeared (or a shortcut bound in the meantime) without a restart.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use venu_core::config::{AppConfig, Hotkey, InputConfig};
use venu_core::notch::keys::{self, HotkeyStatus};
use venu_core::platform::GlobalHotkeys;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

const PORTAL_DEST: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PORTAL_IFACE: &str = "org.freedesktop.portal.GlobalShortcuts";
const REQUEST_IFACE: &str = "org.freedesktop.portal.Request";
const SESSION_IFACE: &str = "org.freedesktop.portal.Session";

const PORTAL_TIMEOUT: Duration = Duration::from_secs(1);
/// `BindShortcuts` waits for someone to answer a system dialog, so its
/// response may take a great deal longer than a session call.
const PORTAL_BIND_TIMEOUT: Duration = Duration::from_secs(120);
/// How long a failed attach is remembered before registration tries again.
const ATTACH_RETRY_AFTER: Duration = Duration::from_secs(5);
const SESSION_HANDLE_TOKEN: &str = "venu_shortcuts";

/// The portal methods a startup attach may call. `BindShortcuts` is absent on
/// purpose: it opens an interactive dialog, so only an explicit user action
/// (the Settings Bind button) may ask for it.
const STARTUP_PORTAL_METHODS: [&str; 2] = ["CreateSession", "ListShortcuts"];

const BIND_REQUEST_FILENAME: &str = "venu-hotkeys-bind.request";
const BIND_RESULT_FILENAME: &str = "venu-hotkeys-bind.result";

static TOKEN_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A Bind request raised by the Settings window, shared by the overlay process
/// and the `--settings` subprocess.
static BIND_REQUESTED: AtomicBool = AtomicBool::new(false);
static BIND_STATE: Mutex<Option<BindOutcome>> = Mutex::new(None);

/// What came of the last Bind request, for the page to show inline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindOutcome {
    /// Queued: the portal dialog is open, or about to be.
    Pending,
    /// Every configured shortcut was bound.
    Bound,
    /// The portal refused, or none of the shortcuts could be bound.
    Failed(String),
}

impl BindOutcome {
    fn to_wire(&self) -> String {
        match self {
            BindOutcome::Pending => "pending".to_owned(),
            BindOutcome::Bound => "bound".to_owned(),
            BindOutcome::Failed(err) => format!("failed:{err}"),
        }
    }

    fn from_wire(text: &str) -> Option<Self> {
        let text = text.trim();
        if text == "pending" {
            return Some(Self::Pending);
        }
        if text == "bound" {
            return Some(Self::Bound);
        }
        text.strip_prefix("failed:")
            .map(|err| Self::Failed(err.to_owned()))
    }
}

/// Ask the running Venu to bind the configured shortcuts.
///
/// Called by the Settings Bind button. Settings runs in its own `--settings`
/// process, so the request is both an in-process flag and a file in the
/// private runtime directory; the overlay loop picks either up through
/// [`LinuxGlobalHotkeys::service_bind_request`] and runs the portal dialog
/// there, where the session and the listener live.
pub fn request_bind() {
    BIND_REQUESTED.store(true, Ordering::Release);
    if let Ok(mut state) = BIND_STATE.lock() {
        *state = Some(BindOutcome::Pending);
    }
    let result = bind_result_path();
    let _ = std::fs::remove_file(result);
    write_private(&bind_request_path(), "1");
}

/// Whether a Bind request is waiting, consuming it.
pub fn consume_bind_request() -> bool {
    let mut requested = BIND_REQUESTED.swap(false, Ordering::AcqRel);
    let path = bind_request_path();
    if path.exists() {
        let _ = std::fs::remove_file(&path);
        requested = true;
    }
    requested
}

/// Whether the Settings Bind button has asked for a portal dialog, without
/// consuming the request.
fn bind_request_waiting() -> bool {
    BIND_REQUESTED.load(Ordering::Acquire) || bind_request_path().exists()
}

/// The last Bind outcome, for Settings to show inline. The result file wins:
/// after a cross-process Bind it is the only copy the Settings window has.
pub fn last_bind_outcome() -> Option<BindOutcome> {
    if let Ok(text) = std::fs::read_to_string(bind_result_path()) {
        if let Some(outcome) = BindOutcome::from_wire(&text) {
            return Some(outcome);
        }
    }
    BIND_STATE.lock().ok().and_then(|state| state.clone())
}

fn record_bind_outcome(outcome: &BindOutcome) {
    if let Ok(mut state) = BIND_STATE.lock() {
        *state = Some(outcome.clone());
    }
    write_private(&bind_result_path(), &outcome.to_wire());
}

fn bind_request_path() -> PathBuf {
    private_runtime_path(BIND_REQUEST_FILENAME)
}

fn bind_result_path() -> PathBuf {
    private_runtime_path(BIND_RESULT_FILENAME)
}

fn private_runtime_path(filename: &str) -> PathBuf {
    crate::runtime_dir::resolve_runtime_path(
        std::env::var_os("XDG_RUNTIME_DIR").as_deref(),
        std::env::var_os("XDG_CACHE_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
        filename,
        crate::runtime_dir::current_uid(),
    )
}

fn write_private(path: &Path, text: &str) {
    if crate::runtime_dir::ensure_private_parent_dir(path).is_err() {
        return;
    }
    let _ = std::fs::write(path, text);
}

/// Global shortcut manager for Linux desktops using the XDG GlobalShortcuts portal.
#[derive(Default)]
pub struct LinuxGlobalHotkeys {
    registered: Arc<Mutex<HashMap<String, usize>>>,
    bound_shortcuts: HashSet<String>,
    pending: Arc<Mutex<VecDeque<usize>>>,
    session_handle: Option<String>,
    portal_conn: Option<Connection>,
    stop_flag: Option<Arc<AtomicBool>>,
    listener: Option<JoinHandle<()>>,
    portal_version: Option<u32>,
    /// When the last attach failed, and what it said. Only used to pause
    /// retries, never as a permanent verdict.
    last_attach_failure: Option<Instant>,
    last_error: Option<String>,
}

impl LinuxGlobalHotkeys {
    pub fn new() -> Self {
        Self::default()
    }

    fn action_name(id: usize) -> String {
        format!("venu_hotkey_{id}")
    }

    /// Startup attach: open a session, read what is already bound and listen.
    /// Never calls `BindShortcuts`.
    fn try_attach_portal(&mut self) -> Result<(), String> {
        let conn = connect_portal()?;
        let version = portal_version(&conn)?;
        self.portal_version = Some(version);

        let session_handle = match create_session(&conn, version) {
            Ok(handle) => handle,
            Err(err) => {
                let _ = conn.close();
                return Err(err);
            }
        };

        // Best effort: a session this process just created has no bindings
        // yet, and the user may add them later with the Bind button.
        let bound = list_shortcuts(&conn, &session_handle, version).unwrap_or_default();

        if let Err(err) = self.start_listener(conn.clone(), session_handle.clone(), version) {
            close_portal_session(&conn, &session_handle);
            let _ = conn.close();
            return Err(err);
        }

        self.portal_conn = Some(conn);
        self.bound_shortcuts = bound;
        self.session_handle = Some(session_handle);
        Ok(())
    }

    /// Attach once, but never remember a failure for good: after
    /// [`ATTACH_RETRY_AFTER`] the next registration tries the portal again.
    fn ensure_portal(&mut self) -> Result<(), String> {
        if self.session_handle.is_some() {
            return Ok(());
        }
        let now = Instant::now();
        if !should_retry_attach(self.last_attach_failure, now) {
            return Err(self.last_error.clone().unwrap_or_else(|| {
                portal_fallback_message("the portal is being retried", self.portal_version)
            }));
        }
        match self.try_attach_portal() {
            Ok(()) => {
                self.last_attach_failure = None;
                self.last_error = None;
                Ok(())
            }
            Err(err) => {
                self.last_attach_failure = Some(now);
                self.last_error = Some(err.clone());
                Err(err)
            }
        }
    }

    fn start_listener(
        &mut self,
        conn: Connection,
        session_handle: String,
        version: u32,
    ) -> Result<(), String> {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop);
        let pending = Arc::clone(&self.pending);
        let registered = Arc::clone(&self.registered);
        let conn_clone = conn.clone();

        let handle = std::thread::Builder::new()
            .name("venu-hotkeys-portal".to_owned())
            .spawn(move || {
                let Ok(proxy) = Proxy::new(&conn_clone, PORTAL_DEST, PORTAL_PATH, PORTAL_IFACE)
                else {
                    return;
                };
                let Ok(signals) = proxy.receive_signal("Activated") else {
                    return;
                };
                for msg in signals {
                    if stop_clone.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok((session, shortcut_id, _ts, _options)) = msg.body().deserialize::<(
                        OwnedObjectPath,
                        String,
                        u64,
                        HashMap<String, OwnedValue>,
                    )>(
                    ) else {
                        continue;
                    };
                    if session.as_str() != session_handle {
                        continue;
                    }
                    let id = registered
                        .lock()
                        .ok()
                        .and_then(|map| map.get(&shortcut_id).copied());
                    if let Some(id) = id {
                        if let Ok(mut queue) = pending.lock() {
                            queue.push_back(id);
                        }
                    }
                }
            })
            .map_err(|e| {
                portal_fallback_message(
                    &format!("failed to start portal listener thread: {e}"),
                    Some(version),
                )
            })?;

        self.stop_flag = Some(stop);
        self.listener = Some(handle);
        Ok(())
    }

    /// Create a portal session and ask the desktop to bind `hotkeys`, in the
    /// order they are given: index `n` of the slice is shortcut id
    /// `venu_hotkey_n` and the [`HotkeyStatus`] row Settings shows.
    ///
    /// This opens an interactive system dialog, which is exactly why it is a
    /// separate, explicit call: startup never runs it. Calling it again edits
    /// the same session, so a second press re-binds rather than stacking.
    pub fn bind_requested(&mut self, hotkeys: &[Hotkey]) -> Result<(), String> {
        let requested: Vec<(usize, Hotkey)> = hotkeys.iter().cloned().enumerate().collect();
        self.bind_numbered(&requested)
    }

    /// Bind the shortcuts in [`InputConfig::hotkeys`] order, so the status
    /// rows in Settings line up even when one shortcut is unset.
    pub fn bind_configured(&mut self, input: &InputConfig) -> Result<(), String> {
        let requested: Vec<(usize, Hotkey)> = input
            .hotkeys()
            .into_iter()
            .enumerate()
            .filter_map(|(index, hotkey)| hotkey.map(|hotkey| (index, hotkey.clone())))
            .collect();
        self.bind_numbered(&requested)
    }

    /// Run a Bind request raised by the Settings window, if one is waiting.
    /// The overlay loop calls this once per iteration; the portal dialog only
    /// appears because someone pressed Bind.
    pub fn service_bind_request(&mut self, input: &InputConfig) -> Option<Result<(), String>> {
        if !consume_bind_request() {
            return None;
        }
        let result = self.bind_configured(input);
        record_bind_outcome(&match &result {
            Ok(()) => BindOutcome::Bound,
            Err(err) => BindOutcome::Failed(err.clone()),
        });
        Some(result)
    }

    fn bind_numbered(&mut self, requested: &[(usize, Hotkey)]) -> Result<(), String> {
        // Refuse before the dialog opens: a shortcut Linux cannot bind would
        // only make the portal show a row that can never work.
        let mut shortcuts: Vec<(String, HashMap<String, Value<'static>>)> = Vec::new();
        let mut index_of: HashMap<String, usize> = HashMap::new();
        for (index, hotkey) in requested {
            if keys::portal_trigger(hotkey).is_none() {
                continue;
            }
            let action = Self::action_name(*index);
            shortcuts.push((action.clone(), shortcut_properties(hotkey)));
            index_of.insert(action, *index);
        }
        if shortcuts.is_empty() {
            return Err(
                "none of the configured shortcuts can be bound: each needs a modifier (Ctrl, Alt, \
                 Shift or Super) and a key Linux knows"
                    .to_owned(),
            );
        }

        // An explicit request ignores the attach cool-down: the user is here.
        if self.session_handle.is_none() {
            self.try_attach_portal()?;
        }
        let conn = self.portal_conn.clone().ok_or_else(|| {
            portal_fallback_message("no portal connection to bind through", self.portal_version)
        })?;
        let session = self.session_handle.clone().ok_or_else(|| {
            portal_fallback_message("no portal session to bind in", self.portal_version)
        })?;
        let session_path = ObjectPath::try_from(session.as_str()).map_err(|e| {
            portal_fallback_message(&format!("invalid session_handle: {e}"), self.portal_version)
        })?;
        let proxy = Proxy::new(&conn, PORTAL_DEST, PORTAL_PATH, PORTAL_IFACE)
            .map_err(|e| portal_fallback_message(&format!("portal proxy error: {e}"), None))?;

        let bind_token = unique_token("bind");
        let options = handle_token_options(&bind_token);
        let (code, mut results) =
            call_portal_request(&conn, &bind_token, PORTAL_BIND_TIMEOUT, || {
                proxy
                    .call::<_, _, OwnedObjectPath>(
                        "BindShortcuts",
                        &(session_path.clone(), shortcuts, "", options),
                    )
                    .map_err(|e| format!("BindShortcuts failed: {e}"))
            })
            .map_err(|e| portal_fallback_message(&e, self.portal_version))?;

        if code != 0 {
            return Err(portal_fallback_message(
                &format!("BindShortcuts was cancelled or refused (response {code})"),
                self.portal_version,
            ));
        }

        let bound: HashSet<String> = results
            .remove("shortcuts")
            .map(|value| extract_shortcut_ids(&value).into_iter().collect())
            .unwrap_or_default();

        // The portal returns only what it agreed to bind. Anything missing was
        // refused, nearly always because another app already holds it, which is
        // the one case Settings can say something useful about.
        let mut registry = self
            .registered
            .lock()
            .map_err(|_| "global hotkey registry lock poisoned".to_owned())?;
        for (action, index) in &index_of {
            if bound.contains(action) {
                registry.insert(action.clone(), *index);
                keys::set_status(*index, HotkeyStatus::Active);
            } else {
                registry.remove(action);
                keys::set_status(*index, HotkeyStatus::InUse);
            }
        }
        // A shortcut that was bound by an earlier press and is gone from the
        // config must stop firing, and must stop claiming it is active.
        let dropped: Vec<String> = self.bound_shortcuts.difference(&bound).cloned().collect();
        for action in dropped {
            registry.remove(&action);
            if let Some(index) = action_index(&action) {
                keys::set_status(index, HotkeyStatus::Off);
            }
        }
        drop(registry);
        self.bound_shortcuts = bound.clone();

        if bound.is_empty() {
            return Err(portal_fallback_message(
                "the portal bound none of the shortcuts (another app may already use them)",
                self.portal_version,
            ));
        }
        Ok(())
    }
}

impl GlobalHotkeys for LinuxGlobalHotkeys {
    fn register(&mut self, id: usize, hotkey: &Hotkey) -> Result<(), String> {
        if !hotkey.has_modifier() || hotkey.key.trim().is_empty() {
            return Err(format!(
                "invalid global hotkey '{}': at least one modifier and a key are required",
                hotkey.label()
            ));
        }
        if keys::linux_registration(hotkey).is_none() {
            return Err(format!(
                "invalid global hotkey '{}': Linux cannot bind that key",
                hotkey.label()
            ));
        }

        self.ensure_portal()?;

        let action = Self::action_name(id);
        if !self.bound_shortcuts.contains(&action) {
            // Not bound yet: Off, so Settings never claims a shortcut works
            // before the portal has agreed to it.
            keys::set_status(id, HotkeyStatus::Off);
            return Err(portal_fallback_message(
                &format!(
                    "shortcut '{action}' is not bound in the portal session; press Bind in \
                     Settings › Controls, or use KDE Custom Shortcuts"
                ),
                self.portal_version,
            ));
        }

        self.registered
            .lock()
            .map_err(|_| "global hotkey registry lock poisoned".to_owned())?
            .insert(action, id);
        keys::set_status(id, HotkeyStatus::Active);
        Ok(())
    }

    fn unregister_all(&mut self) {
        if let Some(stop) = self.stop_flag.take() {
            stop.store(true, Ordering::Release);
        }
        if let Some(conn) = self.portal_conn.take() {
            if let Some(session_handle) = self.session_handle.take() {
                close_portal_session(&conn, &session_handle);
            }
            let _ = conn.close();
        } else {
            self.session_handle = None;
        }
        if let Some(handle) = self.listener.take() {
            let _ = handle.join();
        }

        if let Ok(mut reg) = self.registered.lock() {
            for id in reg.values() {
                keys::set_status(*id, HotkeyStatus::Off);
            }
            reg.clear();
        }
        self.bound_shortcuts.clear();
        if let Ok(mut queue) = self.pending.lock() {
            queue.clear();
        }
        self.portal_version = None;
        self.last_attach_failure = None;
        self.last_error = None;
    }

    fn poll_triggered(&mut self) -> Option<usize> {
        // Settings runs in its own process, so its Bind button cannot call into
        // this manager: it leaves a request behind, and the loop that owns the
        // portal session serves it here. Nothing runs unless the button was
        // pressed; startup reaches this with no request waiting.
        if bind_request_waiting() {
            let input = AppConfig::load().notch.input;
            let _ = self.service_bind_request(&input);
        }
        self.pending.lock().ok()?.pop_front()
    }
}

impl Drop for LinuxGlobalHotkeys {
    fn drop(&mut self) {
        self.unregister_all();
    }
}

/// Whether a failed attach may be tried again at `now`. A failure is a pause,
/// not a verdict: the desktop may start its portal a moment late, and the user
/// may bind a shortcut in System Settings between two registrations.
fn should_retry_attach(last_failure: Option<Instant>, now: Instant) -> bool {
    match last_failure {
        None => true,
        Some(at) => now.saturating_duration_since(at) >= ATTACH_RETRY_AFTER,
    }
}

/// The config index a portal action id was made from, for clearing its status.
fn action_index(action: &str) -> Option<usize> {
    action
        .strip_prefix("venu_hotkey_")
        .and_then(|n| n.parse().ok())
}

/// Formats a [`Hotkey`] into KDE/Qt `QKeySequence` string notation (e.g. `Ctrl+Alt+N`).
pub fn format_kde_shortcut(hotkey: &Hotkey) -> String {
    let mut parts: Vec<&str> = Vec::with_capacity(5);
    if hotkey.ctrl {
        parts.push("Ctrl");
    }
    if hotkey.alt {
        parts.push("Alt");
    }
    if hotkey.shift {
        parts.push("Shift");
    }
    if hotkey.win {
        parts.push("Meta");
    }
    parts.push(hotkey.key.trim());
    parts.join("+")
}

fn portal_fallback_message(detail: &str, version: Option<u32>) -> String {
    let portal = match version {
        Some(v) => format!("{PORTAL_IFACE} (v{v})"),
        None => PORTAL_IFACE.to_owned(),
    };
    format!(
        "global hotkeys unavailable ({portal}: {detail}). Configure KDE Custom Shortcuts in System Settings bound to `venu --toggle` and `venu --click-through`."
    )
}

fn connect_portal() -> Result<Connection, String> {
    zbus::blocking::connection::Builder::session()
        .and_then(|builder| builder.method_timeout(PORTAL_TIMEOUT).build())
        .map_err(|e| portal_fallback_message(&format!("D-Bus session bus unavailable: {e}"), None))
}

fn portal_version(conn: &Connection) -> Result<u32, String> {
    let proxy = Proxy::new(conn, PORTAL_DEST, PORTAL_PATH, PORTAL_IFACE)
        .map_err(|e| portal_fallback_message(&format!("GlobalShortcuts proxy error: {e}"), None))?;
    let version: u32 = proxy.get_property("version").map_err(|e| {
        portal_fallback_message(
            &format!("org.freedesktop.portal.GlobalShortcuts unavailable: {e}"),
            None,
        )
    })?;
    if version == 0 {
        return Err(portal_fallback_message(
            "invalid portal interface version 0",
            Some(version),
        ));
    }
    Ok(version)
}

fn create_session(conn: &Connection, version: u32) -> Result<String, String> {
    let proxy = Proxy::new(conn, PORTAL_DEST, PORTAL_PATH, PORTAL_IFACE)
        .map_err(|e| portal_fallback_message(&format!("GlobalShortcuts proxy error: {e}"), None))?;
    let create_token = unique_token("create");
    let create_options = create_session_options(&create_token);
    let (create_code, mut create_results) =
        call_portal_request(conn, &create_token, PORTAL_TIMEOUT, || {
            proxy
                .call::<_, _, OwnedObjectPath>(STARTUP_PORTAL_METHODS[0], &(create_options,))
                .map_err(|e| format!("CreateSession failed: {e}"))
        })
        .map_err(|e| portal_fallback_message(&e, Some(version)))?;

    if create_code != 0 {
        return Err(portal_fallback_message(
            &format!("CreateSession failed or was cancelled (response {create_code})"),
            Some(version),
        ));
    }

    create_results
        .remove("session_handle")
        .and_then(|value| value_as_string(&value))
        .ok_or_else(|| {
            portal_fallback_message("CreateSession returned no session_handle", Some(version))
        })
}

fn list_shortcuts(
    conn: &Connection,
    session_handle: &str,
    version: u32,
) -> Result<HashSet<String>, String> {
    let proxy = Proxy::new(conn, PORTAL_DEST, PORTAL_PATH, PORTAL_IFACE)
        .map_err(|e| portal_fallback_message(&format!("GlobalShortcuts proxy error: {e}"), None))?;
    let session_path = ObjectPath::try_from(session_handle).map_err(|e| {
        portal_fallback_message(&format!("invalid session_handle: {e}"), Some(version))
    })?;
    let list_token = unique_token("list");
    let list_options = handle_token_options(&list_token);
    let (list_code, mut list_results) =
        call_portal_request(conn, &list_token, PORTAL_TIMEOUT, || {
            proxy
                .call::<_, _, OwnedObjectPath>(
                    STARTUP_PORTAL_METHODS[1],
                    &(session_path, list_options),
                )
                .map_err(|e| format!("ListShortcuts failed: {e}"))
        })
        .map_err(|e| portal_fallback_message(&e, Some(version)))?;

    if list_code != 0 {
        return Err(portal_fallback_message(
            &format!("ListShortcuts returned response {list_code}"),
            Some(version),
        ));
    }

    Ok(list_results
        .remove("shortcuts")
        .map(|value| extract_shortcut_ids(&value).into_iter().collect())
        .unwrap_or_default())
}

/// The `BindShortcuts` properties for one shortcut: what Settings calls it,
/// and the keys to try to claim.
fn shortcut_properties(hotkey: &Hotkey) -> HashMap<String, Value<'static>> {
    let mut properties = HashMap::new();
    properties.insert(
        "description".to_owned(),
        Value::from(format!("Venu: {}", hotkey.label())),
    );
    if let Some(trigger) = keys::portal_trigger(hotkey) {
        properties.insert("preferred_trigger".to_owned(), Value::from(trigger));
    }
    properties
}

fn unique_token(prefix: &str) -> String {
    let seq = TOKEN_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("venu_{prefix}_{}_{}", std::process::id(), seq)
}

fn create_session_options<'a>(handle_token: &'a str) -> HashMap<&'a str, Value<'a>> {
    let mut options = HashMap::new();
    options.insert("handle_token", Value::from(handle_token));
    options.insert("session_handle_token", Value::from(SESSION_HANDLE_TOKEN));
    options
}

fn handle_token_options<'a>(handle_token: &'a str) -> HashMap<&'a str, Value<'a>> {
    let mut options = HashMap::new();
    options.insert("handle_token", Value::from(handle_token));
    options
}

fn sanitize_sender(unique_name: &str) -> String {
    unique_name.trim_start_matches(':').replace('.', "_")
}

fn expected_request_path(conn: &Connection, handle_token: &str) -> Result<String, String> {
    let unique_name = conn
        .unique_name()
        .ok_or_else(|| "D-Bus connection has no unique name".to_owned())?;
    Ok(format!(
        "/org/freedesktop/portal/desktop/request/{}/{}",
        sanitize_sender(unique_name.as_str()),
        handle_token
    ))
}

struct WatchdogGuard {
    state: Arc<(Mutex<bool>, Condvar)>,
    handle: Option<JoinHandle<()>>,
}

impl Drop for WatchdogGuard {
    fn drop(&mut self) {
        if let Ok(mut done) = self.state.0.lock() {
            *done = true;
        }
        self.state.1.notify_all();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn spawn_response_watchdog(conn: Connection, timeout: Duration) -> Result<WatchdogGuard, String> {
    let state = Arc::new((Mutex::new(false), Condvar::new()));
    let state_bg = Arc::clone(&state);

    let handle = std::thread::Builder::new()
        .name("venu-hotkeys-timeout".to_owned())
        .spawn(move || {
            let (lock, cvar) = &*state_bg;
            let Ok(mut done) = lock.lock() else {
                return;
            };
            while !*done {
                let Ok((next, wait_res)) = cvar.wait_timeout(done, timeout) else {
                    return;
                };
                done = next;
                if wait_res.timed_out() && !*done {
                    drop(done);
                    let _ = conn.close();
                    return;
                }
            }
        })
        .map_err(|e| format!("failed to spawn portal timeout watchdog: {e}"))?;

    Ok(WatchdogGuard {
        state,
        handle: Some(handle),
    })
}

fn call_portal_request<F>(
    conn: &Connection,
    handle_token: &str,
    timeout: Duration,
    call: F,
) -> Result<(u32, HashMap<String, OwnedValue>), String>
where
    F: FnOnce() -> Result<OwnedObjectPath, String>,
{
    let expected = expected_request_path(conn, handle_token)?;
    let request_proxy = Proxy::new(conn, PORTAL_DEST, expected.as_str(), REQUEST_IFACE)
        .map_err(|e| format!("portal Request proxy error: {e}"))?;
    let mut signals = request_proxy
        .receive_signal("Response")
        .map_err(|e| format!("portal Request.Response subscription failed: {e}"))?;

    let _watchdog = spawn_response_watchdog(conn.clone(), timeout)?;
    let actual = call()?;
    if actual.as_str() != expected {
        return Err(format!(
            "portal returned unexpected request handle '{}' (expected '{expected}')",
            actual.as_str()
        ));
    }

    let msg = signals
        .next()
        .ok_or_else(|| "portal Request.Response timed out or closed".to_owned())?;

    msg.body()
        .deserialize::<(u32, HashMap<String, OwnedValue>)>()
        .map_err(|e| format!("failed to decode portal Request.Response: {e}"))
}

fn close_portal_session(conn: &Connection, session_handle: &str) {
    if let Ok(proxy) = Proxy::new(conn, PORTAL_DEST, session_handle, SESSION_IFACE) {
        let _ = proxy.call_noreply("Close", &());
    }
}

fn unwrap_value<'a>(mut value: &'a Value<'a>) -> &'a Value<'a> {
    while let Value::Value(inner) = value {
        value = inner;
    }
    value
}

fn value_as_string(value: &OwnedValue) -> Option<String> {
    match unwrap_value(value) {
        Value::Str(s) => Some(s.as_str().to_owned()),
        Value::ObjectPath(p) => Some(p.as_str().to_owned()),
        _ => None,
    }
}

fn extract_shortcut_ids(value: &OwnedValue) -> Vec<String> {
    let Value::Array(items) = unwrap_value(value) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| match unwrap_value(item) {
            Value::Structure(fields) => match unwrap_value(fields.fields().first()?) {
                Value::Str(id) => Some(id.as_str().to_owned()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bare(key: &str) -> Hotkey {
        Hotkey {
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
            key: key.to_owned(),
        }
    }

    #[test]
    fn formats_kde_shortcuts() {
        let hk = Hotkey::ctrl_alt("N");
        assert_eq!(format_kde_shortcut(&hk), "Ctrl+Alt+N");

        let win_space = Hotkey {
            ctrl: false,
            alt: false,
            shift: true,
            win: true,
            key: "Space".to_owned(),
        };
        assert_eq!(format_kde_shortcut(&win_space), "Shift+Meta+Space");
    }

    #[test]
    fn rejects_bare_key_without_modifier() {
        let mut hk_mgr = LinuxGlobalHotkeys::new();
        let err = hk_mgr.register(0, &bare("N")).unwrap_err();
        assert!(err.contains("modifier"));
    }

    #[test]
    fn startup_never_binds_shortcuts() {
        // Binding opens an interactive dialog, so it must not be part of the
        // attach path: only `bind_requested` may call it.
        assert_eq!(STARTUP_PORTAL_METHODS, ["CreateSession", "ListShortcuts"]);
        assert!(!STARTUP_PORTAL_METHODS.contains(&"BindShortcuts"));
    }

    #[test]
    fn binding_unusable_shortcuts_fails_before_the_portal() {
        let mut hk_mgr = LinuxGlobalHotkeys::new();
        let err = hk_mgr.bind_requested(&[bare("N")]).unwrap_err();
        assert!(err.contains("modifier"), "unexpected error: {err}");
        // Refused up front, so no session was opened and no dialog appeared.
        assert!(hk_mgr.session_handle.is_none());
    }

    #[test]
    fn a_failed_portal_attach_is_a_pause_not_a_verdict() {
        let now = Instant::now();
        assert!(should_retry_attach(None, now));
        assert!(!should_retry_attach(Some(now), now));
        assert!(!should_retry_attach(
            Some(now),
            now + ATTACH_RETRY_AFTER / 2
        ));
        assert!(should_retry_attach(Some(now), now + ATTACH_RETRY_AFTER));
        // The error is never cached for good: much later it retries again.
        assert!(should_retry_attach(
            Some(now),
            now + ATTACH_RETRY_AFTER * 100
        ));
    }

    #[test]
    fn bind_outcomes_survive_the_result_file() {
        assert_eq!(
            BindOutcome::from_wire("pending"),
            Some(BindOutcome::Pending)
        );
        assert_eq!(BindOutcome::from_wire("bound"), Some(BindOutcome::Bound));
        let failed = BindOutcome::Failed("refused".to_owned());
        assert_eq!(BindOutcome::from_wire(&failed.to_wire()), Some(failed));
        assert_eq!(BindOutcome::from_wire("nonsense"), None);
    }

    #[test]
    fn portal_error_message_mentions_kde_custom_shortcuts() {
        let msg = portal_fallback_message("interactive session required", Some(2));
        assert!(msg.contains("org.freedesktop.portal.GlobalShortcuts"));
        assert!(msg.contains("v2"));
        assert!(msg.contains("KDE Custom Shortcuts"));
        assert!(msg.contains("venu --toggle"));
        assert!(msg.contains("venu --click-through"));
    }

    #[test]
    fn extracts_shortcut_ids_and_session_handles() {
        let str_val =
            OwnedValue::try_from(Value::from("/org/freedesktop/portal/desktop/session/1")).unwrap();
        assert_eq!(
            value_as_string(&str_val).as_deref(),
            Some("/org/freedesktop/portal/desktop/session/1")
        );

        let obj_val = OwnedValue::from(
            ObjectPath::try_from("/org/freedesktop/portal/desktop/session/2").unwrap(),
        );
        assert_eq!(
            value_as_string(&obj_val).as_deref(),
            Some("/org/freedesktop/portal/desktop/session/2")
        );

        let arr = zbus::zvariant::Array::from(vec![
            ("venu_hotkey_0", HashMap::<String, OwnedValue>::new()),
            ("venu_hotkey_1", HashMap::<String, OwnedValue>::new()),
        ]);
        let shortcuts_val = OwnedValue::try_from(arr).unwrap();

        assert_eq!(
            extract_shortcut_ids(&shortcuts_val),
            vec!["venu_hotkey_0".to_owned(), "venu_hotkey_1".to_owned()]
        );
    }

    #[test]
    fn request_path_sanitizes_sender() {
        assert_eq!(sanitize_sender(":1.42"), "1_42");
        assert_eq!(sanitize_sender(":1.105.7"), "1_105_7");
    }
}
