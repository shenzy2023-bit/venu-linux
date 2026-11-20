//! Linux global keyboard shortcuts via `org.freedesktop.portal.GlobalShortcuts`
//! (v2), degrading gracefully with clear KDE Custom Shortcuts guidance when an
//! interactive portal session or pre-bound shortcuts are not available.
//!
//! Startup deliberately avoids calling `BindShortcuts`, because that would open
//! an unexpected interactive system modal dialog on headless or background
//! startup. Instead, Venu attaches to a portal session, inspects any shortcuts
//! already bound via `ListShortcuts`, and listens for `Activated` signals when
//! bindings exist.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use venu_core::config::Hotkey;
use venu_core::platform::GlobalHotkeys;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

const PORTAL_DEST: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PORTAL_IFACE: &str = "org.freedesktop.portal.GlobalShortcuts";
const REQUEST_IFACE: &str = "org.freedesktop.portal.Request";
const SESSION_IFACE: &str = "org.freedesktop.portal.Session";

const PORTAL_TIMEOUT: Duration = Duration::from_secs(1);
const SESSION_HANDLE_TOKEN: &str = "venu_shortcuts";

static TOKEN_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Global shortcut manager for Linux desktops using the XDG GlobalShortcuts portal.
#[derive(Default)]
pub struct LinuxGlobalHotkeys {
    registered: Arc<Mutex<HashMap<String, usize>>>,
    bound_shortcuts: HashSet<String>,
    pending: Arc<Mutex<VecDeque<usize>>>,
    session_handle: Option<String>,
    listener_conn: Option<Connection>,
    stop_flag: Option<Arc<AtomicBool>>,
    listener: Option<JoinHandle<()>>,
    portal_checked: bool,
    portal_version: Option<u32>,
    portal_error: Option<String>,
}

impl LinuxGlobalHotkeys {
    pub fn new() -> Self {
        Self::default()
    }

    fn action_name(id: usize) -> String {
        format!("venu_hotkey_{id}")
    }

    fn try_attach_portal(&mut self) -> Result<(), String> {
        let conn = zbus::blocking::connection::Builder::session()
            .and_then(|builder| builder.method_timeout(PORTAL_TIMEOUT).build())
            .map_err(|e| {
                portal_fallback_message(&format!("D-Bus session bus unavailable: {e}"), None)
            })?;

        let proxy = Proxy::new(&conn, PORTAL_DEST, PORTAL_PATH, PORTAL_IFACE).map_err(|e| {
            portal_fallback_message(&format!("GlobalShortcuts proxy error: {e}"), None)
        })?;

        let version: u32 = proxy.get_property("version").map_err(|e| {
            portal_fallback_message(
                &format!("org.freedesktop.portal.GlobalShortcuts unavailable: {e}"),
                None,
            )
        })?;
        self.portal_version = Some(version);

        if version == 0 {
            return Err(portal_fallback_message(
                "invalid portal interface version 0",
                Some(version),
            ));
        }

        let create_token = unique_token("create");
        let create_options = create_session_options(&create_token);
        let (create_code, mut create_results) = call_portal_request(&conn, &create_token, || {
            proxy
                .call::<_, _, OwnedObjectPath>("CreateSession", &(create_options,))
                .map_err(|e| format!("CreateSession failed: {e}"))
        })
        .map_err(|e| portal_fallback_message(&e, Some(version)))?;

        if create_code != 0 {
            return Err(portal_fallback_message(
                &format!("CreateSession failed or was cancelled (response {create_code})"),
                Some(version),
            ));
        }

        let session_handle = create_results
            .remove("session_handle")
            .and_then(|value| value_as_string(&value))
            .ok_or_else(|| {
                portal_fallback_message("CreateSession returned no session_handle", Some(version))
            })?;

        let list_token = unique_token("list");
        let list_options = list_shortcuts_options(&list_token);
        let session_path = ObjectPath::try_from(session_handle.as_str()).map_err(|e| {
            close_portal_session(&conn, &session_handle);
            portal_fallback_message(&format!("invalid session_handle: {e}"), Some(version))
        })?;

        let (list_code, mut list_results) = match call_portal_request(&conn, &list_token, || {
            proxy
                .call::<_, _, OwnedObjectPath>("ListShortcuts", &(session_path, list_options))
                .map_err(|e| format!("ListShortcuts failed: {e}"))
        }) {
            Ok(res) => res,
            Err(err) => {
                close_portal_session(&conn, &session_handle);
                return Err(portal_fallback_message(&err, Some(version)));
            }
        };

        if list_code != 0 {
            close_portal_session(&conn, &session_handle);
            return Err(portal_fallback_message(
                &format!("ListShortcuts returned response {list_code}"),
                Some(version),
            ));
        }

        let bound_ids: HashSet<String> = list_results
            .remove("shortcuts")
            .map(|value| extract_shortcut_ids(&value).into_iter().collect())
            .unwrap_or_default();

        if bound_ids.is_empty() {
            close_portal_session(&conn, &session_handle);
            return Err(portal_fallback_message(
                "no shortcuts bound in portal session (interactive BindShortcuts skipped at startup)",
                Some(version),
            ));
        }

        if let Err(err) = self.start_listener(conn.clone(), session_handle.clone(), version) {
            close_portal_session(&conn, &session_handle);
            return Err(err);
        }

        self.bound_shortcuts = bound_ids;
        self.session_handle = Some(session_handle);
        Ok(())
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
        self.listener_conn = Some(conn);
        self.listener = Some(handle);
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

        if let Some(err) = &self.portal_error {
            return Err(err.clone());
        }

        if !self.portal_checked {
            self.portal_checked = true;
            if let Err(err) = self.try_attach_portal() {
                self.portal_error = Some(err.clone());
                return Err(err);
            }
        }

        let action = Self::action_name(id);
        if !self.bound_shortcuts.contains(&action) {
            return Err(portal_fallback_message(
                &format!("shortcut '{action}' is not bound in the portal session"),
                self.portal_version,
            ));
        }

        self.registered
            .lock()
            .map_err(|_| "global hotkey registry lock poisoned".to_owned())?
            .insert(action, id);
        Ok(())
    }

    fn unregister_all(&mut self) {
        if let Some(stop) = self.stop_flag.take() {
            stop.store(true, Ordering::Release);
        }
        if let Some(conn) = self.listener_conn.take() {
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
            reg.clear();
        }
        self.bound_shortcuts.clear();
        if let Ok(mut queue) = self.pending.lock() {
            queue.clear();
        }
        self.portal_checked = false;
        self.portal_version = None;
        self.portal_error = None;
    }

    fn poll_triggered(&mut self) -> Option<usize> {
        self.pending.lock().ok()?.pop_front()
    }
}

impl Drop for LinuxGlobalHotkeys {
    fn drop(&mut self) {
        self.unregister_all();
    }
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

fn list_shortcuts_options<'a>(handle_token: &'a str) -> HashMap<&'a str, Value<'a>> {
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

fn spawn_response_watchdog(conn: Connection) -> Result<WatchdogGuard, String> {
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
                let Ok((next, wait_res)) = cvar.wait_timeout(done, PORTAL_TIMEOUT) else {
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

    let _watchdog = spawn_response_watchdog(conn.clone())?;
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
        let bare = Hotkey {
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
            key: "N".to_owned(),
        };
        let err = hk_mgr.register(0, &bare).unwrap_err();
        assert!(err.contains("modifier"));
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
