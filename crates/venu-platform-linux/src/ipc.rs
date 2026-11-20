//! Single-instance & control IPC over a Unix domain socket
//! (`$XDG_RUNTIME_DIR/venu-control.sock`, fallback `/tmp/venu-control-<uid>.sock`).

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
use std::time::Duration;

pub const CONTROL_SOCKET_NAME: &str = "venu-control.sock";
pub const MAX_IPC_QUEUE: usize = 64;
const MAX_CMD_BYTES: usize = 256;
const IO_TIMEOUT: Duration = Duration::from_millis(500);

/// Commands accepted by the Venu control IPC server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlCommand {
    Toggle,
    ClickThrough,
    Settings,
}

impl ControlCommand {
    /// Parses a wire command string (trimmed, case-sensitive).
    pub fn from_wire(raw: &str) -> Option<Self> {
        match raw.trim() {
            "toggle" => Some(Self::Toggle),
            "click-through" => Some(Self::ClickThrough),
            "settings" => Some(Self::Settings),
            _ => None,
        }
    }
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
/// `$HOME/.cache/venu/venu-control.sock`, or `/tmp/venu-control-<uid>.sock`.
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
    if let Some(dir) = xdg_runtime_dir.filter(|v| !v.is_empty()) {
        return PathBuf::from(dir).join(CONTROL_SOCKET_NAME);
    }
    if let Some(dir) = xdg_cache_home.filter(|v| !v.is_empty()) {
        return PathBuf::from(dir).join("venu").join(CONTROL_SOCKET_NAME);
    }
    if let Some(dir) = home.filter(|v| !v.is_empty()) {
        return PathBuf::from(dir)
            .join(".cache")
            .join("venu")
            .join(CONTROL_SOCKET_NAME);
    }
    PathBuf::from(format!("/tmp/venu-control-{uid}.sock"))
}

fn current_uid() -> u32 {
    std::fs::metadata("/proc/self")
        .map(|m| m.uid())
        .unwrap_or(0)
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
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    ControlBindError::Io(format!(
                        "failed to create socket parent dir {}: {e}",
                        parent.display()
                    ))
                })?;
                if parent.file_name() == Some(OsStr::new("venu")) {
                    std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))
                        .map_err(|e| {
                            ControlBindError::Io(format!(
                                "failed to set 0700 permissions on {}: {e}",
                                parent.display()
                            ))
                        })?;
                }
            }
        }

        let lock_path = lock_path_for(&path);
        let lock_file = OpenOptions::new()
            .create(true)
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
        Err(e)
            if matches!(
                e.kind(),
                ErrorKind::NotFound | ErrorKind::ConnectionRefused
            ) =>
        {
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
        assert_eq!(fallback, PathBuf::from("/tmp/venu-control-1042.sock"));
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
            PathBuf::from("/tmp/venu-control-4.sock")
        );
    }

    #[test]
    fn bind_sets_venu_parent_directory_to_0700() {
        let dir = std::env::temp_dir()
            .join(format!("venu-ipc-parent-{}", std::process::id()))
            .join("venu");
        let path = dir.join("control.sock");
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
        let server = ControlServer::bind_at(path, None).unwrap();
        assert_eq!(
            std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        drop(server);
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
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

        assert_eq!(send_control_command_at(&path, "ping").unwrap(), true);
        assert_eq!(send_control_command_at(&path, "toggle").unwrap(), true);
        assert_eq!(
            send_control_command_at(&path, "click-through").unwrap(),
            true
        );
        assert_eq!(send_control_command_at(&path, "settings").unwrap(), true);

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
        assert_eq!(send_control_command_at(&path, "ping").unwrap(), false);

        let server = ControlServer::bind_at(path.clone(), None)
            .expect("stale socket should be unlinked and rebound");
        assert_eq!(send_control_command_at(&path, "ping").unwrap(), true);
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
            assert_eq!(send_control_command_at(&path, "toggle").unwrap(), true);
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
