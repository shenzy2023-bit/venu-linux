//! Single-instance & control IPC over a Unix domain socket
//! (`$XDG_RUNTIME_DIR/venu-control.sock`, fallback `$XDG_CACHE_HOME/venu/venu-control.sock`,
//! `$HOME/.cache/venu/venu-control.sock`, or `/tmp/venu-<uid>/venu-control.sock`).

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::fmt;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use venu_core::notch::notify::{NotificationCenter, NotificationLevel};
use venu_core::Language;

use crate::runtime_dir::{current_uid, ensure_private_parent_dir, resolve_runtime_path};

pub const CONTROL_SOCKET_NAME: &str = "venu-control.sock";
pub const MAX_IPC_QUEUE: usize = 64;
const MAX_CMD_BYTES: usize = 256;
const IO_TIMEOUT: Duration = Duration::from_millis(500);

/// Wire strings the control socket accepts. Shared with the Settings window so
/// a button and the overlay can never drift apart.
pub const CMD_TOGGLE: &str = "toggle";
pub const CMD_CLICK_THROUGH: &str = "click-through";
pub const CMD_SETTINGS: &str = "settings";
pub const CMD_REFRESH_USAGE: &str = "refresh-usage";
/// Raises Venu's own test notification in the running overlay.
pub const CMD_NOTIFY_TEST: &str = "notify-test";
/// Clears every notification in the running overlay.
pub const CMD_NOTIFY_CLEAR: &str = "notify-clear";
/// Asks the running overlay to republish [`NOTIFY_STATUS_NAME`] for Settings.
pub const CMD_NOTIFY_STATUS: &str = "notify-status";
/// Asks the running overlay to re-scan the plugin directories.
pub const CMD_PLUGINS_RELOAD: &str = "plugins-reload";

/// Commands accepted by the Venu control IPC server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlCommand {
    Toggle,
    ClickThrough,
    Settings,
    RefreshUsage,
    /// Push a test notification through the overlay's own store.
    NotifyTest,
    /// Drop every notification and reset the unread state.
    NotifyClear,
    /// Republish the desktop-notification monitor status for Settings.
    NotifyStatus,
    /// Re-discover plugins from disk (after installing or editing one).
    PluginsReload,
}

impl ControlCommand {
    /// Parses a wire command string (trimmed, case-sensitive).
    pub fn from_wire(raw: &str) -> Option<Self> {
        match raw.trim() {
            CMD_TOGGLE => Some(Self::Toggle),
            CMD_CLICK_THROUGH => Some(Self::ClickThrough),
            CMD_SETTINGS => Some(Self::Settings),
            CMD_REFRESH_USAGE => Some(Self::RefreshUsage),
            CMD_NOTIFY_TEST => Some(Self::NotifyTest),
            CMD_NOTIFY_CLEAR => Some(Self::NotifyClear),
            CMD_NOTIFY_STATUS => Some(Self::NotifyStatus),
            CMD_PLUGINS_RELOAD => Some(Self::PluginsReload),
            _ => None,
        }
    }

    /// The wire string for this command, the inverse of [`Self::from_wire`].
    pub const fn wire(self) -> &'static str {
        match self {
            Self::Toggle => CMD_TOGGLE,
            Self::ClickThrough => CMD_CLICK_THROUGH,
            Self::Settings => CMD_SETTINGS,
            Self::RefreshUsage => CMD_REFRESH_USAGE,
            Self::NotifyTest => CMD_NOTIFY_TEST,
            Self::NotifyClear => CMD_NOTIFY_CLEAR,
            Self::NotifyStatus => CMD_NOTIFY_STATUS,
            Self::PluginsReload => CMD_PLUGINS_RELOAD,
        }
    }
}

// -- notifications -------------------------------------------------------
//
// The Settings window is a separate process (`VENU_SETTINGS_CHILD=1`), so its
// buttons cannot touch the overlay's notification store: the store is a
// per-process static. Everything below runs in the overlay's process and is
// reached over the control socket.

/// Runtime file where the overlay publishes its monitor state for Settings.
pub const NOTIFY_STATUS_NAME: &str = "venu-notify-status.json";
/// A published snapshot older than this means the overlay is not running.
pub const NOTIFY_STATUS_MAX_AGE_SECS: u64 = 6;

/// What the Settings window needs to know about the overlay's desktop
/// notification monitor. Written by the overlay (on `notify-status`), read by
/// the Settings process.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NotifyStatus {
    /// Whether the session-bus monitor attached. On Linux this is
    /// `NotificationProvider::is_supported()` — a session bus exists and
    /// `BecomeMonitor` was accepted.
    pub monitor_connected: bool,
    /// Whether "Show notifications in the notch" is switched on.
    pub notifications_enabled: bool,
    /// Notifications the overlay currently holds.
    pub item_count: usize,
    /// Unix seconds the overlay wrote this snapshot.
    pub written_at_secs: u64,
}

impl NotifyStatus {
    /// A snapshot stamped with the current time.
    pub fn now(monitor_connected: bool, notifications_enabled: bool, item_count: usize) -> Self {
        Self {
            monitor_connected,
            notifications_enabled,
            item_count,
            written_at_secs: now_unix_secs(),
        }
    }
}

/// Unix seconds, or 0 before the epoch.
pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// The default status file path, resolved like the control socket.
pub fn default_notify_status_path() -> PathBuf {
    resolve_runtime_path(
        std::env::var_os("XDG_RUNTIME_DIR").as_deref(),
        std::env::var_os("XDG_CACHE_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
        NOTIFY_STATUS_NAME,
        current_uid(),
    )
}

/// Publishes `status` at the default status path.
pub fn write_notify_status(status: &NotifyStatus) -> Result<(), String> {
    write_notify_status_at(&default_notify_status_path(), status)
}

/// Publishes `status` at `path`, `0600`, via a temp file + rename so a
/// concurrent reader never sees half a document.
pub fn write_notify_status_at(path: &Path, status: &NotifyStatus) -> Result<(), String> {
    ensure_private_parent_dir(path)
        .map_err(|e| format!("failed to prepare {}: {e}", path.display()))?;

    let body = serde_json::json!({
        "monitor_connected": status.monitor_connected,
        "notifications_enabled": status.notifications_enabled,
        "item_count": status.item_count,
        "written_at_secs": status.written_at_secs,
    })
    .to_string();

    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);

    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|e| format!("failed to write {}: {e}", tmp.display()))?;
    file.write_all(body.as_bytes())
        .and_then(|()| file.flush())
        .map_err(|e| format!("failed to write {}: {e}", tmp.display()))?;
    drop(file);

    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("failed to publish {}: {e}", path.display())
    })
}

/// Reads the status snapshot from the default path, treating anything older
/// than [`NOTIFY_STATUS_MAX_AGE_SECS`] (or unreadable) as "no running instance".
pub fn read_notify_status() -> Option<NotifyStatus> {
    read_notify_status_at(&default_notify_status_path(), NOTIFY_STATUS_MAX_AGE_SECS)
}

/// Reads a status snapshot written no more than `max_age_secs` ago.
pub fn read_notify_status_at(path: &Path, max_age_secs: u64) -> Option<NotifyStatus> {
    let text = std::fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let written_at_secs = value.get("written_at_secs")?.as_u64()?;
    if written_at_secs.saturating_add(max_age_secs) < now_unix_secs() {
        return None;
    }
    Some(NotifyStatus {
        monitor_connected: value.get("monitor_connected")?.as_bool()?,
        notifications_enabled: value.get("notifications_enabled")?.as_bool()?,
        item_count: value
            .get("item_count")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize,
        written_at_secs,
    })
}

/// Raises Venu's own test notification in `store`, in the user's language.
/// Returns whether it produced a toast.
pub fn push_test_notification(
    store: &mut NotificationCenter,
    lang: Language,
    duration_secs: f32,
) -> bool {
    store.push(
        "Venu",
        lang.pick("This is a test", "Bu bir test bildirimi"),
        lang.pick(
            "Alerts from your allowed apps will look like this.",
            "\u{0130}zinli uygulamalardan gelen uyar\u{0131}lar b\u{00f6}yle g\u{00f6}r\u{00fc}n\u{00fc}r.",
        ),
        NotificationLevel::Info,
        duration_secs,
        &[],
    )
}

/// Clears every notification and resets the unread state: rows are marked read
/// before they are dropped, so no unread badge can survive the clear. Returns
/// how many notifications were removed.
pub fn clear_notifications(store: &mut NotificationCenter) -> usize {
    store.mark_all_read();
    let cleared = store.items.len();
    store.clear_all();
    cleared
}

/// Errors returned when binding [`ControlServer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlBindError {
    AlreadyRunning,
    Io(String),
}

impl fmt::Display for ControlBindError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyRunning => write!(f, "another venu instance is already running"),
            Self::Io(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for ControlBindError {}

/// Returns the default control socket path:
/// `$XDG_RUNTIME_DIR/venu-control.sock`, `$XDG_CACHE_HOME/venu/venu-control.sock`,
/// `$HOME/.cache/venu/venu-control.sock`, or `/tmp/venu-<uid>/venu-control.sock`.
pub fn default_control_socket_path() -> PathBuf {
    resolve_control_socket_path_with_cache(
        std::env::var_os("XDG_RUNTIME_DIR").as_deref(),
        std::env::var_os("XDG_CACHE_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
        current_uid(),
    )
}

/// Resolves a control socket path from an optional `XDG_RUNTIME_DIR` and UID.
pub fn resolve_control_socket_path(xdg_runtime_dir: Option<&OsStr>, uid: u32) -> PathBuf {
    resolve_control_socket_path_with_cache(xdg_runtime_dir, None, None, uid)
}

/// Resolves a control socket path across XDG runtime, cache, home, and UID fallback locations.
pub fn resolve_control_socket_path_with_cache(
    xdg_runtime_dir: Option<&OsStr>,
    xdg_cache_home: Option<&OsStr>,
    home: Option<&OsStr>,
    uid: u32,
) -> PathBuf {
    resolve_runtime_path(
        xdg_runtime_dir,
        xdg_cache_home,
        home,
        CONTROL_SOCKET_NAME,
        uid,
    )
}

fn lock_path_for(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".lock");
    PathBuf::from(os)
}

/// Single-instance Unix-socket control server for Venu.
pub struct ControlServer {
    path: PathBuf,
    socket_id: (u64, u64),
    _lock_file: File,
    queue: Arc<Mutex<VecDeque<ControlCommand>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl ControlServer {
    /// Binds the default control socket path without a wake callback.
    pub fn bind() -> Result<Self, ControlBindError> {
        Self::bind_at(default_control_socket_path(), None)
    }

    /// Binds the default control socket path with an optional event-loop wake callback.
    pub fn bind_with_wake(
        wake: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Result<Self, ControlBindError> {
        Self::bind_at(default_control_socket_path(), wake)
    }

    /// Binds a control socket at `path`.
    ///
    /// If an active instance responds to `ping`, returns [`ControlBindError::AlreadyRunning`]
    /// without clobbering the existing socket. Stale socket files are unlinked and rebound.
    pub fn bind_at(
        path: PathBuf,
        wake: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Result<Self, ControlBindError> {
        ensure_private_parent_dir(&path).map_err(|e| {
            ControlBindError::Io(format!(
                "failed to prepare control socket parent {}: {e}",
                path.display()
            ))
        })?;

        let lock_path = lock_path_for(&path);
        let lock_file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(&lock_path)
            .map_err(|e| {
                ControlBindError::Io(format!(
                    "failed to open control lock {}: {e}",
                    lock_path.display()
                ))
            })?;

        match lock_file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(ControlBindError::AlreadyRunning),
            Err(TryLockError::Error(e)) => {
                return Err(ControlBindError::Io(format!(
                    "failed to lock control lock {}: {e}",
                    lock_path.display()
                )));
            }
        }

        if std::fs::symlink_metadata(&path).is_ok() {
            if matches!(send_control_command_at(&path, "ping"), Ok(true)) {
                return Err(ControlBindError::AlreadyRunning);
            }
            if let Err(e) = std::fs::remove_file(&path) {
                if e.kind() != ErrorKind::NotFound {
                    return Err(ControlBindError::Io(format!(
                        "failed to remove stale control socket {}: {e}",
                        path.display()
                    )));
                }
            }
        }

        let listener = UnixListener::bind(&path).map_err(|e| {
            ControlBindError::Io(format!(
                "failed to bind control socket {}: {e}",
                path.display()
            ))
        })?;

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).map_err(|e| {
            let _ = std::fs::remove_file(&path);
            ControlBindError::Io(format!(
                "failed to set 0600 permissions on {}: {e}",
                path.display()
            ))
        })?;

        let socket_meta = std::fs::symlink_metadata(&path).map_err(|e| {
            let _ = std::fs::remove_file(&path);
            ControlBindError::Io(format!(
                "failed to stat control socket {}: {e}",
                path.display()
            ))
        })?;
        let socket_id = (socket_meta.dev(), socket_meta.ino());

        listener.set_nonblocking(true).map_err(|e| {
            let _ = std::fs::remove_file(&path);
            ControlBindError::Io(format!(
                "failed to set nonblocking mode on {}: {e}",
                path.display()
            ))
        })?;

        let queue = Arc::new(Mutex::new(VecDeque::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let queue_bg = Arc::clone(&queue);
        let stop_bg = Arc::clone(&stop);

        let thread = std::thread::Builder::new()
            .name("venu-control-ipc".to_owned())
            .spawn(move || {
                while !stop_bg.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            handle_client(stream, &queue_bg, wake.as_deref());
                        }
                        Err(e) if e.kind() == ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(35));
                        }
                        Err(_) => break,
                    }
                }
            })
            .map_err(|e| {
                let _ = std::fs::remove_file(&path);
                ControlBindError::Io(format!("failed to spawn control IPC thread: {e}"))
            })?;

        Ok(Self {
            path,
            socket_id,
            _lock_file: lock_file,
            queue,
            stop,
            thread: Some(thread),
        })
    }

    /// Pops the next queued control command, if any.
    pub fn poll_command(&mut self) -> Option<ControlCommand> {
        self.queue.lock().ok()?.pop_front()
    }

    /// Returns the bound Unix socket path.
    pub fn socket_path(&self) -> &Path {
        &self.path
    }
}

impl Drop for ControlServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        if let Ok(meta) = std::fs::symlink_metadata(&self.path) {
            if (meta.dev(), meta.ino()) == self.socket_id {
                let _ = std::fs::remove_file(&self.path);
            }
        }
    }
}

fn handle_client(
    mut stream: UnixStream,
    queue: &Arc<Mutex<VecDeque<ControlCommand>>>,
    wake: Option<&(dyn Fn() + Send + Sync)>,
) {
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

    let mut buf = [0u8; MAX_CMD_BYTES];
    let n = match stream.read(&mut buf) {
        Ok(0) | Err(_) => return,
        Ok(n) => n,
    };
    let raw = String::from_utf8_lossy(&buf[..n]);
    let cmd = raw.lines().next().unwrap_or("").trim();

    if cmd == "ping" {
        let _ = stream.write_all(b"ok\n");
        let _ = stream.flush();
        return;
    }

    if let Some(parsed) = ControlCommand::from_wire(cmd) {
        let accepted = if let Ok(mut q) = queue.lock() {
            if q.len() < MAX_IPC_QUEUE {
                q.push_back(parsed);
                true
            } else {
                false
            }
        } else {
            false
        };
        if accepted {
            if let Some(wake_fn) = wake {
                wake_fn();
            }
            let _ = stream.write_all(b"ok\n");
            let _ = stream.flush();
        } else {
            let _ = stream.write_all(b"err\n");
            let _ = stream.flush();
        }
    } else {
        let _ = stream.write_all(b"err\n");
        let _ = stream.flush();
    }
}

/// Sends a control command to the running Venu instance at the default socket path.
///
/// Returns `Ok(true)` if an active instance received and acknowledged the command,
/// or `Ok(false)` if no instance is running.
pub fn send_control_command(cmd: &str) -> Result<bool, String> {
    send_control_command_at(&default_control_socket_path(), cmd)
}

/// Sends a control command to a specific Unix socket path.
pub fn send_control_command_at(path: &Path, cmd: &str) -> Result<bool, String> {
    let mut stream = match UnixStream::connect(path) {
        Ok(s) => s,
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => {
            return Ok(false);
        }
        Err(e) => {
            return Err(format!(
                "failed to connect to control socket {}: {e}",
                path.display()
            ));
        }
    };

    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

    let payload = format!("{}\n", cmd.trim());
    stream
        .write_all(payload.as_bytes())
        .map_err(|e| format!("failed to write control command: {e}"))?;
    stream
        .flush()
        .map_err(|e| format!("failed to flush control command: {e}"))?;

    let mut resp = [0u8; 64];
    let n = stream
        .read(&mut resp)
        .map_err(|e| format!("failed to read control response: {e}"))?;
    let reply = String::from_utf8_lossy(&resp[..n]);
    match reply.trim() {
        "ok" => Ok(true),
        other => Err(format!("unexpected control IPC response: '{other}'")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn temp_socket_path(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "venu-ipc-test-{label}-{}-{nanos}.sock",
            std::process::id()
        ))
    }

    #[test]
    fn resolves_xdg_and_uid_fallback_paths() {
        let with_xdg = resolve_control_socket_path(Some(OsStr::new("/run/user/1000")), 1000);
        assert_eq!(with_xdg, PathBuf::from("/run/user/1000/venu-control.sock"));

        let fallback = resolve_control_socket_path(None, 1042);
        assert_eq!(fallback, PathBuf::from("/tmp/venu-1042/venu-control.sock"));
    }

    #[test]
    fn resolves_control_socket_cache_home_and_home_fallbacks() {
        assert_eq!(
            resolve_control_socket_path_with_cache(None, Some(OsStr::new("/cache")), None, 4),
            PathBuf::from("/cache/venu/venu-control.sock")
        );
        assert_eq!(
            resolve_control_socket_path_with_cache(None, None, Some(OsStr::new("/home/u")), 4),
            PathBuf::from("/home/u/.cache/venu/venu-control.sock")
        );
        assert_eq!(
            resolve_control_socket_path_with_cache(
                Some(OsStr::new("")),
                Some(OsStr::new("")),
                Some(OsStr::new("")),
                4
            ),
            PathBuf::from("/tmp/venu-4/venu-control.sock")
        );
    }

    #[test]
    fn bind_sets_venu_parent_directory_to_0700_and_rejects_symlinks() {
        let base = std::env::temp_dir().join(format!("venu-ipc-parent-{}", std::process::id()));
        let dir = base.join("venu");
        let path = dir.join("control.sock");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();

        let server = ControlServer::bind_at(path, None).unwrap();
        assert_eq!(
            std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        drop(server);

        let sym_dir = base.join("venu-42");
        std::os::unix::fs::symlink(&dir, &sym_dir).unwrap();
        let err = ControlServer::bind_at(sym_dir.join("venu-control.sock"), None)
            .err()
            .unwrap();
        assert!(matches!(err, ControlBindError::Io(_)), "got: {err:?}");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn parses_refresh_usage_wire_command() {
        assert_eq!(
            ControlCommand::from_wire("refresh-usage"),
            Some(ControlCommand::RefreshUsage)
        );
        assert_eq!(
            ControlCommand::from_wire("  refresh-usage\n"),
            Some(ControlCommand::RefreshUsage)
        );
        assert_eq!(ControlCommand::from_wire("refresh"), None);
    }

    #[test]
    fn parses_notification_wire_commands_and_round_trips() {
        assert_eq!(
            ControlCommand::from_wire("notify-test"),
            Some(ControlCommand::NotifyTest)
        );
        assert_eq!(
            ControlCommand::from_wire("  notify-clear\n"),
            Some(ControlCommand::NotifyClear)
        );
        assert_eq!(
            ControlCommand::from_wire("notify-status"),
            Some(ControlCommand::NotifyStatus)
        );
        assert_eq!(ControlCommand::from_wire("notify"), None);

        for cmd in [
            ControlCommand::Toggle,
            ControlCommand::ClickThrough,
            ControlCommand::Settings,
            ControlCommand::RefreshUsage,
            ControlCommand::NotifyTest,
            ControlCommand::NotifyClear,
            ControlCommand::NotifyStatus,
            ControlCommand::PluginsReload,
        ] {
            assert_eq!(ControlCommand::from_wire(cmd.wire()), Some(cmd));
        }
    }

    #[test]
    fn parses_plugins_reload_wire_command() {
        assert_eq!(
            ControlCommand::from_wire("plugins-reload"),
            Some(ControlCommand::PluginsReload)
        );
        assert_eq!(
            ControlCommand::from_wire("  plugins-reload\n"),
            Some(ControlCommand::PluginsReload)
        );
        assert_eq!(ControlCommand::from_wire("plugins"), None);
        assert_eq!(ControlCommand::from_wire("plugin-reload"), None);
        assert_eq!(
            ControlCommand::PluginsReload.wire(),
            "plugins-reload",
            "the wire string and the parser must not drift"
        );
    }

    #[test]
    fn dispatches_notification_commands_over_the_socket() {
        let path = temp_socket_path("notify-commands");
        let mut server = ControlServer::bind_at(path.clone(), None).expect("bind_at");

        assert!(send_control_command_at(&path, CMD_NOTIFY_TEST).unwrap());
        assert!(send_control_command_at(&path, CMD_NOTIFY_CLEAR).unwrap());
        assert!(send_control_command_at(&path, CMD_NOTIFY_STATUS).unwrap());

        assert_eq!(server.poll_command(), Some(ControlCommand::NotifyTest));
        assert_eq!(server.poll_command(), Some(ControlCommand::NotifyClear));
        assert_eq!(server.poll_command(), Some(ControlCommand::NotifyStatus));
        assert_eq!(server.poll_command(), None);

        drop(server);
        let _ = std::fs::remove_file(lock_path_for(&path));
    }

    #[test]
    fn clear_notifications_empties_the_store_and_resets_unread() {
        let mut store = NotificationCenter::default();
        push_test_notification(&mut store, Language::En, 4.5);
        store.push(
            "Build",
            "Done",
            "All tests passed",
            NotificationLevel::Success,
            4.0,
            &[],
        );
        assert_eq!(store.items.len(), 2);
        assert_eq!(store.unread_count(), 2);
        assert!(store.active_toast.is_some());

        assert_eq!(clear_notifications(&mut store), 2);
        assert!(store.items.is_empty());
        assert_eq!(store.unread_count(), 0);
        assert!(store.active_toast.is_none());
    }

    #[test]
    fn test_notification_is_attributed_to_venu_in_both_languages() {
        for lang in Language::ALL {
            let mut store = NotificationCenter::default();
            assert!(push_test_notification(&mut store, lang, 3.0));
            let item = &store.items[0];
            assert_eq!(item.app, "Venu");
            assert!(!item.title.is_empty());
            assert!(!item.body.is_empty());
            assert!(!item.read);
        }
    }

    #[test]
    fn status_snapshot_round_trips_and_expires() {
        let path = temp_socket_path("status")
            .with_file_name(format!("venu-notify-status-{}.json", std::process::id()));

        let status = NotifyStatus::now(true, false, 3);
        write_notify_status_at(&path, &status).expect("write status");
        assert_eq!(read_notify_status_at(&path, 6), Some(status));

        let stale = NotifyStatus {
            written_at_secs: now_unix_secs().saturating_sub(120),
            ..status
        };
        write_notify_status_at(&path, &stale).expect("write stale status");
        assert_eq!(read_notify_status_at(&path, 6), None);

        let _ = std::fs::remove_file(&path);
        assert_eq!(read_notify_status_at(&path, 6), None);
    }

    #[test]
    fn bind_sets_0600_permissions_and_handles_commands() {
        let path = temp_socket_path("commands");
        let wakes = Arc::new(AtomicUsize::new(0));
        let wakes_cb = Arc::clone(&wakes);
        let mut server = ControlServer::bind_at(
            path.clone(),
            Some(Arc::new(move || {
                wakes_cb.fetch_add(1, Ordering::Relaxed);
            })),
        )
        .expect("bind_at should succeed");

        let mode = std::fs::metadata(&path)
            .expect("socket metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);

        assert!(send_control_command_at(&path, "ping").unwrap());
        assert!(send_control_command_at(&path, "toggle").unwrap());
        assert!(send_control_command_at(&path, "click-through").unwrap());
        assert!(send_control_command_at(&path, "settings").unwrap());

        // Second bind on active server must fail with AlreadyRunning.
        assert_eq!(
            ControlServer::bind_at(path.clone(), None).err(),
            Some(ControlBindError::AlreadyRunning)
        );

        assert_eq!(server.poll_command(), Some(ControlCommand::Toggle));
        assert_eq!(server.poll_command(), Some(ControlCommand::ClickThrough));
        assert_eq!(server.poll_command(), Some(ControlCommand::Settings));
        assert_eq!(server.poll_command(), None);
        assert_eq!(wakes.load(Ordering::Relaxed), 3);

        drop(server);
        assert!(!path.exists());
    }

    #[test]
    fn recovers_stale_socket_file() {
        let path = temp_socket_path("stale");
        {
            // Create a bound listener and drop it without removing the socket file.
            let _listener = UnixListener::bind(&path).expect("bind stale listener");
        }
        assert!(path.exists());
        assert!(!send_control_command_at(&path, "ping").unwrap());

        let server = ControlServer::bind_at(path.clone(), None)
            .expect("stale socket should be unlinked and rebound");
        assert!(send_control_command_at(&path, "ping").unwrap());
        drop(server);
        let _ = std::fs::remove_file(lock_path_for(&path));
    }

    #[test]
    fn bounds_command_queue_at_max_ipc_queue() {
        let path = temp_socket_path("queue-bound");
        let wakes = Arc::new(AtomicUsize::new(0));
        let wakes_cb = Arc::clone(&wakes);
        let mut server = ControlServer::bind_at(
            path.clone(),
            Some(Arc::new(move || {
                wakes_cb.fetch_add(1, Ordering::Relaxed);
            })),
        )
        .expect("bind_at should succeed");

        for _ in 0..MAX_IPC_QUEUE {
            assert!(send_control_command_at(&path, "toggle").unwrap());
        }
        // Commands beyond MAX_IPC_QUEUE must be rejected without growing the queue.
        for _ in 0..5 {
            assert!(send_control_command_at(&path, "settings").is_err());
        }

        let mut drained = 0;
        while let Some(cmd) = server.poll_command() {
            assert_eq!(cmd, ControlCommand::Toggle);
            drained += 1;
        }
        assert_eq!(drained, MAX_IPC_QUEUE);
        assert_eq!(wakes.load(Ordering::Relaxed), MAX_IPC_QUEUE);

        drop(server);
        let _ = std::fs::remove_file(lock_path_for(&path));
    }
}
