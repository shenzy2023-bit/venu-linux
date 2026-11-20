//! Linux global keyboard shortcut registration via `org.kde.kglobalaccel`
//! or `org.freedesktop.portal.GlobalShortcuts` over D-Bus, degrading
//! gracefully with a clear error message when unavailable.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use venu_core::config::Hotkey;
use venu_core::platform::GlobalHotkeys;
use zbus::blocking::{Connection, Proxy};

const COMPONENT_NAME: &str = "venu";
const COMPONENT_FRIENDLY: &str = "Venu";

const KGLOBALACCEL_DEST: &str = "org.kde.kglobalaccel";
const KGLOBALACCEL_PATH: &str = "/kglobalaccel";
const KGLOBALACCEL_IFACE: &str = "org.kde.KGlobalAccel";

const PORTAL_DEST: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PORTAL_IFACE: &str = "org.freedesktop.portal.GlobalShortcuts";

/// Global shortcut manager for Linux desktops (KDE KGlobalAccel / XDG Portal).
#[derive(Default)]
pub struct LinuxGlobalHotkeys {
    registered: HashMap<String, usize>,
    pending: Arc<Mutex<VecDeque<usize>>>,
    stop_flag: Option<Arc<AtomicBool>>,
    listener_conn: Option<Connection>,
    listener: Option<JoinHandle<()>>,
}

impl LinuxGlobalHotkeys {
    pub fn new() -> Self {
        Self::default()
    }

    fn action_name(id: usize) -> String {
        format!("venu_hotkey_{id}")
    }

    fn try_register_kglobalaccel(
        &mut self,
        conn: &Connection,
        id: usize,
        hotkey: &Hotkey,
    ) -> Result<(), String> {
        let proxy = Proxy::new(conn, KGLOBALACCEL_DEST, KGLOBALACCEL_PATH, KGLOBALACCEL_IFACE)
            .map_err(|e| format!("KGlobalAccel proxy error: {e}"))?;

        let action = Self::action_name(id);
        let action_id = [
            COMPONENT_NAME.to_owned(),
            action.clone(),
            COMPONENT_FRIENDLY.to_owned(),
            format!("Venu Shortcut {id}"),
        ];

        // Register the action with KGlobalAccel and attempt to bind the shortcut.
        proxy
            .call::<_, _, ()>("doRegister", &(action_id.clone(),))
            .map_err(|e| format!("KGlobalAccel.doRegister unavailable: {e}"))?;

        let shortcut_str = format_kde_shortcut(hotkey);
        let _: bool = proxy
            .call("setForeignShortcut", &(action_id, vec![shortcut_str.as_str()]))
            .map_err(|e| format!("KGlobalAccel.setForeignShortcut failed: {e}"))?;

        self.registered.insert(action, id);
        self.ensure_kglobalaccel_listener();
        Ok(())
    }

    fn ensure_kglobalaccel_listener(&mut self) {
        if self.listener.is_some() {
            return;
        }
        // Use a dedicated session connection for the listener so unregister_all / Drop
        // can close it to unblock the signal iterator without affecting the shared session bus.
        let Ok(listener_conn) = zbus::blocking::connection::Builder::session()
            .and_then(|b| b.build())
        else {
            return;
        };

        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop);
        let pending = Arc::clone(&self.pending);
        let conn_clone = listener_conn.clone();
        let registered_snapshot = self.registered.clone();

        match std::thread::Builder::new()
            .name("venu-hotkeys-dbus".to_owned())
            .spawn(move || {
                let Ok(proxy) = Proxy::new(
                    &conn_clone,
                    KGLOBALACCEL_DEST,
                    KGLOBALACCEL_PATH,
                    KGLOBALACCEL_IFACE,
                ) else {
                    return;
                };
                let Ok(signals) = proxy.receive_signal("globalShortcutPressed") else {
                    return;
                };
                for msg in signals {
                    if stop_clone.load(Ordering::Acquire) {
                        break;
                    }
                    if let Ok((component, action, _ts)) =
                        msg.body().deserialize::<(String, String, i64)>()
                    {
                        if component == COMPONENT_NAME {
                            if let Some(&id) = registered_snapshot.get(&action) {
                                if let Ok(mut queue) = pending.lock() {
                                    queue.push_back(id);
                                }
                            }
                        }
                    }
                }
            }) {
            Ok(handle) => {
                self.stop_flag = Some(stop);
                self.listener_conn = Some(listener_conn);
                self.listener = Some(handle);
            }
            Err(_) => {
                let _ = listener_conn.close();
            }
        }
    }

    fn check_portal_available(conn: &Connection) -> Result<(), String> {
        let proxy = Proxy::new(conn, PORTAL_DEST, PORTAL_PATH, PORTAL_IFACE)
            .map_err(|e| format!("GlobalShortcuts portal proxy error: {e}"))?;
        let version: u32 = proxy
            .get_property("version")
            .map_err(|e| format!("org.freedesktop.portal.GlobalShortcuts unavailable: {e}"))?;
        Err(format!(
            "org.freedesktop.portal.GlobalShortcuts (v{version}) requires an interactive portal session; \
             configure shortcuts in your desktop environment or run under KDE KGlobalAccel"
        ))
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

        let conn = Connection::session()
            .map_err(|e| format!("global hotkeys unavailable: D-Bus session bus error: {e}"))?;

        match self.try_register_kglobalaccel(&conn, id, hotkey) {
            Ok(()) => Ok(()),
            Err(kde_err) => match Self::check_portal_available(&conn) {
                Ok(()) => Ok(()),
                Err(portal_err) => Err(format!(
                    "global hotkeys unavailable ({kde_err}; {portal_err})"
                )),
            },
        }
    }

    fn unregister_all(&mut self) {
        if let Some(stop) = self.stop_flag.take() {
            stop.store(true, Ordering::Release);
        }
        if let Some(conn) = self.listener_conn.take() {
            let _ = conn.close();
        }
        if let Some(handle) = self.listener.take() {
            let _ = handle.join();
        }

        if !self.registered.is_empty() {
            if let Ok(conn) = Connection::session() {
                if let Ok(proxy) = Proxy::new(
                    &conn,
                    KGLOBALACCEL_DEST,
                    KGLOBALACCEL_PATH,
                    KGLOBALACCEL_IFACE,
                ) {
                    for action in self.registered.keys() {
                        let _ = proxy.call::<_, _, bool>(
                            "unregister",
                            &(COMPONENT_NAME, action.as_str()),
                        );
                    }
                }
            }
            self.registered.clear();
        }

        if let Ok(mut queue) = self.pending.lock() {
            queue.clear();
        }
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
}
