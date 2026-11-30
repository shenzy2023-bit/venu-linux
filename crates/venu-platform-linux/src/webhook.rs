//! Local HTTP (and optional Unix socket) webhook server for Venu on Linux.
//!
//! Matches Venu's Windows webhook protocol (`127.0.0.1:18923` by default) with
//! zero external dependencies:
//! - `OPTIONS *` -> `204 No Content`
//! - `GET *` -> `200 OK` `{"status":"running","service":"Venu Dynamic Notch","auth_required":true|false}`
//! - `POST /activity` -> `{"app": "...", "state": "start"|"stop"}`
//! - `POST /usage` -> Claude Code `statusLine` usage snapshot
//! - `POST /plugin/<id>` -> a push-mode plugin's own `PluginResponse`
//! - `POST /` (or any other POST path) -> notification alert payload
//!
//! Incoming alerts and agent events are pushed into a thread-safe queue
//! drained by the UI/platform loop via [`WebhookServer::drain_events`].

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use venu_core::notch::notify::NotificationLevel;
use venu_core::plugin::{PluginId, PluginResponse};

use crate::runtime_dir::{current_uid, ensure_private_parent_dir, resolve_runtime_path};

/// Default local HTTP webhook port (matches `venu-core` & Windows Venu).
pub const DEFAULT_WEBHOOK_PORT: u16 = 18923;
const UNIX_SOCKET_NAME: &str = "venu-agent.sock";
/// Filename for the local webhook authentication token.
pub const WEBHOOK_TOKEN_NAME: &str = "venu-webhook.token";

const MAX_REQUEST_BYTES: usize = 64 * 1024;
const MAX_EVENT_QUEUE: usize = 128;
const SOCKET_ACCEPT_POLL: Duration = Duration::from_millis(100);
const SOCKET_IO_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_REQUEST_DURATION: Duration = Duration::from_secs(5);
/// A slow or stuck client must never stop other hooks from being delivered, so
/// each accepted connection gets its own worker — but only up to this many at
/// once. Beyond that, connections are refused instead of growing the thread
/// count without bound.
const MAX_CONCURRENT_CONNS: usize = 8;

/// Returns the preferred Unix domain socket path for local CLI/agent hooks:
/// `$XDG_RUNTIME_DIR/venu-agent.sock`, `$XDG_CACHE_HOME/venu/venu-agent.sock`,
/// `$HOME/.cache/venu/venu-agent.sock`, or `/tmp/venu-<uid>/venu-agent.sock`.
pub fn default_unix_socket_path() -> PathBuf {
    resolve_unix_socket_path(
        std::env::var_os("XDG_RUNTIME_DIR").as_deref(),
        std::env::var_os("XDG_CACHE_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
        current_uid(),
    )
}

/// Resolves the agent Unix socket path across XDG runtime, cache, home, and UID fallback locations.
pub fn resolve_unix_socket_path(
    xdg_runtime_dir: Option<&OsStr>,
    xdg_cache_home: Option<&OsStr>,
    home: Option<&OsStr>,
    uid: u32,
) -> PathBuf {
    resolve_runtime_path(xdg_runtime_dir, xdg_cache_home, home, UNIX_SOCKET_NAME, uid)
}

/// Returns the preferred path for the local webhook authentication token file.
pub fn default_webhook_token_path() -> PathBuf {
    resolve_runtime_path(
        std::env::var_os("XDG_RUNTIME_DIR").as_deref(),
        std::env::var_os("XDG_CACHE_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
        WEBHOOK_TOKEN_NAME,
        current_uid(),
    )
}

/// Reads an existing valid webhook token at `path` (enforcing `0o600` permissions),
/// or generates and atomically installs a fresh 64-character lowercase hex token from `/dev/urandom`.
pub fn ensure_webhook_token_at(path: &Path) -> std::io::Result<String> {
    ensure_private_parent_dir(path)?;
    let uid = current_uid();
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "webhook token path must not be a symlink",
            ));
        }
        if meta.is_file() && meta.uid() == uid {
            if let Ok(contents) = std::fs::read_to_string(path) {
                let token = contents.trim();
                if token.len() >= 32 && token.bytes().all(|b| b.is_ascii_hexdigit()) {
                    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
                    return Ok(token.to_string());
                }
            }
        }
    }

    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();

    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp_path = parent.join(format!(".venu-token.{}.{nanos}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp_path)?;
    if let Err(err) = file
        .write_all(token.as_bytes())
        .and_then(|()| file.sync_all())
        .and_then(|()| std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o600)))
        .and_then(|()| std::fs::rename(&tmp_path, path))
    {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(token)
}

/// Ensures the default webhook token file exists and returns its token.
pub fn ensure_default_webhook_token() -> std::io::Result<String> {
    ensure_webhook_token_at(&default_webhook_token_path())
}

/// Reads an existing token without creating one.
///
/// Settings uses this for its token preview and its Copy token button.
/// [`ensure_webhook_token_at`] would mint a secret before the server is up and
/// would hide the "server not started yet" state the page has to report.
pub fn read_webhook_token_at(path: &Path) -> std::io::Result<String> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "webhook token path must be a regular file",
        ));
    }
    if meta.uid() != current_uid() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "webhook token file is owned by another user",
        ));
    }
    let contents = std::fs::read_to_string(path)?;
    let token = contents.trim();
    if token.len() < 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "webhook token file does not contain a valid token",
        ));
    }
    Ok(token.to_string())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        let ab = a.get(i).copied().unwrap_or(0);
        let bb = b.get(i).copied().unwrap_or(0);
        diff |= usize::from(ab ^ bb);
    }
    diff == 0
}

fn split_http_head_body(req: &str) -> (&str, Option<&str>) {
    match (req.find("\r\n\r\n"), req.find("\n\n")) {
        (Some(a), Some(b)) if b < a => (&req[..b], Some(&req[b + 2..])),
        (Some(a), _) => (&req[..a], Some(&req[a + 4..])),
        (None, Some(b)) => (&req[..b], Some(&req[b + 2..])),
        (None, None) => (req, None),
    }
}

fn extract_auth_token(req: &str) -> Option<&str> {
    let (head, _) = split_http_head_body(req);
    for line in head.lines().skip(1) {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim();
        if name.eq_ignore_ascii_case("authorization") {
            let value = value.trim();
            if value
                .get(..7)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("Bearer "))
            {
                let token = value[7..].trim();
                if !token.is_empty() {
                    return Some(token);
                }
            }
        } else if name.eq_ignore_ascii_case("x-venu-token") {
            let token = value.trim();
            if !token.is_empty() {
                return Some(token);
            }
        }
    }
    None
}

/// Normalized activity state from `/activity`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityState {
    Start,
    Stop,
}

/// An event received by the local webhook server.
#[derive(Debug, Clone, PartialEq)]
pub enum WebhookEvent {
    Notification {
        app: String,
        title: String,
        body: String,
        level: NotificationLevel,
        duration: f32,
        allowed: bool,
        timestamp_secs: u64,
    },
    Activity {
        app: String,
        state: ActivityState,
        allowed: bool,
        timestamp_secs: u64,
    },
    Usage {
        provider: Option<String>,
        context_used_pct: Option<f32>,
        cost_usd: Option<f64>,
        rate_5h_pct: Option<f32>,
        rate_5h_resets_at: Option<String>,
        rate_7d_pct: Option<f32>,
        rate_7d_resets_at: Option<String>,
        updated_at_secs: u64,
    },
    /// A `Push`-mode plugin posting a fresh [`PluginResponse`] itself instead
    /// of waiting to be polled.
    PluginPush {
        /// The plugin id from the path, already validated by
        /// [`PluginId::parse`].
        id: String,
        /// Boxed because a full response is several times larger than any
        /// other event; without indirection every queued notification would
        /// pay for it.
        response: Box<PluginResponse>,
    },
}

/// Configuration for [`WebhookServer`].
#[derive(Debug, Clone)]
pub struct WebhookConfig {
    pub port: u16,
    pub unix_socket: Option<PathBuf>,
    pub allowed_apps: Vec<String>,
    pub auth_token: Option<String>,
}

impl Default for WebhookConfig {
    fn default() -> Self {
        Self {
            port: DEFAULT_WEBHOOK_PORT,
            unix_socket: Some(default_unix_socket_path()),
            allowed_apps: Vec::new(),
            auth_token: None,
        }
    }
}

/// Background local HTTP + optional Unix socket webhook server.
pub struct WebhookServer {
    port: u16,
    unix_socket: Option<PathBuf>,
    events: Arc<Mutex<Vec<WebhookEvent>>>,
    allowed_apps: Arc<RwLock<Vec<String>>>,
    stop: Arc<AtomicBool>,
    tcp_handle: Option<JoinHandle<()>>,
    unix_handle: Option<JoinHandle<()>>,
}

impl WebhookServer {
    /// Starts the webhook server on `127.0.0.1:<port>` (and optional Unix socket).
    ///
    /// Pass `port: 0` in tests to bind an ephemeral port.
    pub fn start(config: WebhookConfig) -> std::io::Result<Self> {
        let addr = format!("127.0.0.1:{}", config.port);
        let listener = TcpListener::bind(&addr)?;
        let bound_port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;

        let events = Arc::new(Mutex::new(Vec::new()));
        let allowed_apps = Arc::new(RwLock::new(config.allowed_apps));
        let auth_token = Arc::new(config.auth_token);
        let stop = Arc::new(AtomicBool::new(false));

        let tcp_handle = {
            let events = Arc::clone(&events);
            let allowed = Arc::clone(&allowed_apps);
            let auth = Arc::clone(&auth_token);
            let stop = Arc::clone(&stop);
            thread::Builder::new()
                .name("venu-webhook-tcp".to_string())
                .spawn(move || accept_tcp_loop(listener, events, allowed, auth, stop))?
        };

        let mut unix_socket_bound = None;
        let mut unix_handle = None;
        if let Some(sock_path) = config.unix_socket {
            match bind_unix_listener(&sock_path) {
                Ok(u_listener) => {
                    unix_socket_bound = Some(sock_path);
                    let events = Arc::clone(&events);
                    let allowed = Arc::clone(&allowed_apps);
                    let auth = Arc::clone(&auth_token);
                    let stop = Arc::clone(&stop);
                    unix_handle = thread::Builder::new()
                        .name("venu-webhook-unix".to_string())
                        .spawn(move || accept_unix_loop(u_listener, events, allowed, auth, stop))
                        .ok();
                }
                Err(err) => {
                    eprintln!(
                        "[venu-webhook] could not bind unix socket {}: {err}",
                        sock_path.display()
                    );
                }
            }
        }

        Ok(Self {
            port: bound_port,
            unix_socket: unix_socket_bound,
            events,
            allowed_apps,
            stop,
            tcp_handle: Some(tcp_handle),
            unix_handle,
        })
    }

    /// Returns the TCP port the HTTP server is listening on.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Updates the allowed-apps whitelist checked for incoming events.
    pub fn update_allowed_apps(&self, apps: Vec<String>) {
        if let Ok(mut guard) = self.allowed_apps.write() {
            *guard = apps;
        }
    }

    /// Drains all queued webhook events since the last call.
    pub fn drain_events(&self) -> Vec<WebhookEvent> {
        let mut guard = self.events.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *guard)
    }

    /// Signals the background listener threads to stop.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.tcp_handle.take() {
            let _ = h.join();
        }
        if let Some(h) = self.unix_handle.take() {
            let _ = h.join();
        }
        if let Some(path) = self.unix_socket.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

impl Drop for WebhookServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn bind_unix_listener(path: &Path) -> std::io::Result<UnixListener> {
    ensure_private_parent_dir(path)?;
    if std::fs::symlink_metadata(path).is_ok() {
        let _ = std::fs::remove_file(path);
    }
    let listener = UnixListener::bind(path)?;
    if let Err(err) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)) {
        let _ = std::fs::remove_file(path);
        return Err(err);
    }
    listener.set_nonblocking(true)?;
    Ok(listener)
}

/// Decrements the live worker count when a connection handler finishes, even
/// if the handler panics.
struct ActiveConnGuard(Arc<AtomicUsize>);

impl Drop for ActiveConnGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Reserves one of the [`MAX_CONCURRENT_CONNS`] worker slots, or `None` when the
/// server is already saturated.
fn try_reserve_slot(active: &Arc<AtomicUsize>) -> Option<ActiveConnGuard> {
    if active.fetch_add(1, Ordering::AcqRel) >= MAX_CONCURRENT_CONNS {
        active.fetch_sub(1, Ordering::AcqRel);
        return None;
    }
    Some(ActiveConnGuard(Arc::clone(active)))
}

fn accept_tcp_loop(
    listener: TcpListener,
    events: Arc<Mutex<Vec<WebhookEvent>>>,
    allowed_apps: Arc<RwLock<Vec<String>>>,
    auth_token: Arc<Option<String>>,
    stop: Arc<AtomicBool>,
) {
    let active = Arc::new(AtomicUsize::new(0));
    while !stop.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(SOCKET_IO_TIMEOUT));
                let _ = stream.set_write_timeout(Some(SOCKET_IO_TIMEOUT));
                let Some(guard) = try_reserve_slot(&active) else {
                    let reject = http_response(
                        "503 Service Unavailable",
                        r#"{"status":"error","message":"Too many concurrent connections"}"#,
                    );
                    let _ = stream.write_all(reject.as_bytes());
                    continue;
                };
                let events = Arc::clone(&events);
                let allowed_apps = Arc::clone(&allowed_apps);
                let auth_token = Arc::clone(&auth_token);
                let spawned = thread::Builder::new()
                    .name("venu-webhook-tcp-conn".to_string())
                    .spawn(move || {
                        let _guard = guard;
                        handle_stream(stream, &events, &allowed_apps, auth_token.as_deref());
                    });
                if let Err(err) = spawned {
                    eprintln!("[venu-webhook] could not spawn TCP worker: {err}");
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(SOCKET_ACCEPT_POLL);
            }
            Err(err) => {
                eprintln!("[venu-webhook] TCP accept error: {err}");
                break;
            }
        }
    }
}

fn accept_unix_loop(
    listener: UnixListener,
    events: Arc<Mutex<Vec<WebhookEvent>>>,
    allowed_apps: Arc<RwLock<Vec<String>>>,
    auth_token: Arc<Option<String>>,
    stop: Arc<AtomicBool>,
) {
    let active = Arc::new(AtomicUsize::new(0));
    while !stop.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(SOCKET_IO_TIMEOUT));
                let _ = stream.set_write_timeout(Some(SOCKET_IO_TIMEOUT));
                let Some(guard) = try_reserve_slot(&active) else {
                    let _ = stream.write_all(
                        b"{\"status\":\"error\",\"message\":\"Too many concurrent connections\"}\n",
                    );
                    continue;
                };
                let events = Arc::clone(&events);
                let allowed_apps = Arc::clone(&allowed_apps);
                let auth_token = Arc::clone(&auth_token);
                let spawned = thread::Builder::new()
                    .name("venu-webhook-unix-conn".to_string())
                    .spawn(move || {
                        let _guard = guard;
                        handle_unix_stream(stream, &events, &allowed_apps, auth_token.as_deref());
                    });
                if let Err(err) = spawned {
                    eprintln!("[venu-webhook] could not spawn Unix worker: {err}");
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(SOCKET_ACCEPT_POLL);
            }
            Err(err) => {
                eprintln!("[venu-webhook] Unix accept error: {err}");
                break;
            }
        }
    }
}

enum ReadRequest {
    Ok(String),
    TooLarge { is_raw_json: bool },
    EmptyOrError,
}

fn read_http_request<R: Read>(stream: &mut R) -> ReadRequest {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 2048];
    let mut header_end: Option<(usize, usize)> = None;
    let mut content_length: Option<usize> = None;
    let deadline = Instant::now() + MAX_REQUEST_DURATION;

    loop {
        if Instant::now() >= deadline {
            break;
        }

        let n = match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err)
                if err.kind() == std::io::ErrorKind::WouldBlock
                    || err.kind() == std::io::ErrorKind::TimedOut =>
            {
                break;
            }
            Err(_) => return ReadRequest::EmptyOrError,
        };

        // Allow reading up to MAX_REQUEST_BYTES + 1 bytes so we can detect
        // payloads without Content-Length that exceed the 64 KiB cap.
        let limit = MAX_REQUEST_BYTES + 1;
        let remaining = limit.saturating_sub(buf.len());
        buf.extend_from_slice(&chunk[..n.min(remaining)]);

        if buf.len() > MAX_REQUEST_BYTES {
            let is_raw_json = buf
                .iter()
                .find(|b| !b.is_ascii_whitespace())
                .is_some_and(|&b| b == b'{');
            return ReadRequest::TooLarge { is_raw_json };
        }

        if header_end.is_none() {
            let text = String::from_utf8_lossy(&buf);
            let chosen = match (text.find("\r\n\r\n"), text.find("\n\n")) {
                (Some(a), Some(b)) if b < a => Some((b, 2)),
                (Some(a), _) => Some((a, 4)),
                (None, Some(b)) => Some((b, 2)),
                (None, None) => None,
            };
            if let Some((pos, sep_len)) = chosen {
                header_end = Some((pos, sep_len));
                content_length = parse_content_length(&text[..pos]);
            }
        }

        if let Some((pos, sep_len)) = header_end {
            if let Some(cl) = content_length {
                let total_expected = pos.saturating_add(sep_len).saturating_add(cl);
                if total_expected > MAX_REQUEST_BYTES {
                    return ReadRequest::TooLarge { is_raw_json: false };
                }
                let body_len = buf.len().saturating_sub(pos + sep_len);
                if body_len >= cl {
                    break;
                }
            }
        }
    }

    if buf.is_empty() {
        return ReadRequest::EmptyOrError;
    }
    ReadRequest::Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn parse_content_length(headers: &str) -> Option<usize> {
    for line in headers.lines() {
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                if let Ok(len) = value.trim().parse::<usize>() {
                    return Some(len);
                }
            }
        }
    }
    None
}

fn handle_stream(
    mut stream: TcpStream,
    events: &Arc<Mutex<Vec<WebhookEvent>>>,
    allowed_apps: &Arc<RwLock<Vec<String>>>,
    auth_token: Option<&str>,
) {
    let resp = match read_http_request(&mut stream) {
        ReadRequest::Ok(req_str) => {
            process_http_request(&req_str, events, allowed_apps, auth_token, true)
        }
        ReadRequest::TooLarge { .. } => http_response(
            "413 Payload Too Large",
            r#"{"status":"error","message":"Payload too large"}"#,
        ),
        ReadRequest::EmptyOrError => return,
    };
    let _ = stream.write_all(resp.as_bytes());
}

fn handle_unix_stream(
    mut stream: UnixStream,
    events: &Arc<Mutex<Vec<WebhookEvent>>>,
    allowed_apps: &Arc<RwLock<Vec<String>>>,
    auth_token: Option<&str>,
) {
    let resp = match read_http_request(&mut stream) {
        ReadRequest::Ok(req_str) => {
            let trimmed = req_str.trim_start();
            if trimmed.starts_with('{') {
                // Allow raw JSON payloads directly over the Unix socket (e.g. via `nc -U`).
                if let Some(body) = process_post_payload("/", trimmed, events, allowed_apps) {
                    format!("{body}\n")
                } else {
                    r#"{"status":"error","message":"Invalid request"}"#.to_string() + "\n"
                }
            } else {
                process_http_request(&req_str, events, allowed_apps, auth_token, false)
            }
        }
        ReadRequest::TooLarge { is_raw_json } => {
            if is_raw_json {
                r#"{"status":"error","message":"Payload too large"}"#.to_string() + "\n"
            } else {
                http_response(
                    "413 Payload Too Large",
                    r#"{"status":"error","message":"Payload too large"}"#,
                )
            }
        }
        ReadRequest::EmptyOrError => return,
    };
    let _ = stream.write_all(resp.as_bytes());
}

fn http_response(status: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\r\n{}",
        body.len(),
        body
    )
}

fn process_http_request(
    req_str: &str,
    events: &Arc<Mutex<Vec<WebhookEvent>>>,
    allowed_apps: &Arc<RwLock<Vec<String>>>,
    auth_token: Option<&str>,
    enforce_auth: bool,
) -> String {
    let first_line = req_str.lines().next().unwrap_or("");
    let path = first_line
        .split_whitespace()
        .nth(1)
        .unwrap_or("/")
        .split('?')
        .next()
        .unwrap_or("/");

    if first_line.starts_with("OPTIONS") {
        return "HTTP/1.1 204 No Content\r\n\
                Access-Control-Allow-Methods: POST, GET, OPTIONS\r\n\
                Access-Control-Allow-Headers: Content-Type\r\n\
                Content-Length: 0\r\n\r\n"
            .to_string();
    }

    if first_line.starts_with("GET") {
        return http_response(
            "200 OK",
            &format!(
                r#"{{"status":"running","service":"Venu Dynamic Notch","auth_required":{}}}"#,
                auth_token.is_some()
            ),
        );
    }

    if first_line.starts_with("POST") {
        if enforce_auth
            && auth_token.is_some_and(|expected| {
                !extract_auth_token(req_str)
                    .is_some_and(|got| constant_time_eq(expected.as_bytes(), got.as_bytes()))
            })
        {
            return http_response(
                "401 Unauthorized",
                r#"{"status":"error","message":"Unauthorized"}"#,
            );
        }
        let (_, body_opt) = split_http_head_body(req_str);

        if let Some(body_str) = body_opt {
            if let Some(resp_body) =
                process_post_payload(path, body_str.trim(), events, allowed_apps)
            {
                return http_response("200 OK", &resp_body);
            }
        }
    }

    http_response(
        "400 Bad Request",
        r#"{"status":"error","message":"Invalid request"}"#,
    )
}

fn is_app_allowed(allowed_apps: &Arc<RwLock<Vec<String>>>, app: &str) -> bool {
    // Fail closed: a poisoned whitelist must never turn into "allow everything".
    let Ok(list) = allowed_apps.read() else {
        return false;
    };
    list.is_empty() || list.iter().any(|a| a.eq_ignore_ascii_case(app))
}

fn push_event(events: &Arc<Mutex<Vec<WebhookEvent>>>, event: WebhookEvent) {
    let mut guard = events.lock().unwrap_or_else(|e| e.into_inner());
    if guard.len() >= MAX_EVENT_QUEUE {
        let excess = guard.len() + 1 - MAX_EVENT_QUEUE;
        guard.drain(..excess);
    }
    guard.push(event);
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn process_post_payload(
    path: &str,
    body_str: &str,
    events: &Arc<Mutex<Vec<WebhookEvent>>>,
    allowed_apps: &Arc<RwLock<Vec<String>>>,
) -> Option<String> {
    // A push-mode plugin posts its own reply. The id has to survive the same
    // validation as a manifest id, so `/plugin/../../etc` can never become a
    // store key.
    if let Some(raw_id) = path.strip_prefix("/plugin/") {
        let id = PluginId::parse(raw_id).ok()?;
        let response: PluginResponse = serde_json::from_str(body_str).ok()?;
        push_event(
            events,
            WebhookEvent::PluginPush {
                id: id.into_string(),
                response: Box::new(response),
            },
        );
        return Some(r#"{"status":"ok","delivered":true}"#.to_string());
    }

    let obj = parse_json_object(body_str)?;
    let ts = now_epoch_secs();

    if path == "/activity" {
        let state_raw = json_str(&obj, "state")?;
        let state = match state_raw.trim().to_ascii_lowercase().as_str() {
            "start" | "running" => ActivityState::Start,
            "stop" | "done" | "idle" => ActivityState::Stop,
            _ => return None,
        };
        let app = json_str(&obj, "app").unwrap_or("System").trim().to_string();
        let allowed = is_app_allowed(allowed_apps, &app);
        push_event(
            events,
            WebhookEvent::Activity {
                app,
                state,
                allowed,
                timestamp_secs: ts,
            },
        );
        return Some(format!(r#"{{"status":"ok","tracked":{allowed}}}"#));
    }

    if path == "/usage" {
        let event = WebhookEvent::Usage {
            provider: json_str(&obj, "provider").map(str::to_string),
            context_used_pct: json_f64(&obj, "context_used_pct").map(|v| v as f32),
            cost_usd: json_f64(&obj, "cost_usd"),
            rate_5h_pct: json_f64(&obj, "rate_5h_pct").map(|v| v as f32),
            rate_5h_resets_at: json_str(&obj, "rate_5h_resets_at").map(str::to_string),
            rate_7d_pct: json_f64(&obj, "rate_7d_pct").map(|v| v as f32),
            rate_7d_resets_at: json_str(&obj, "rate_7d_resets_at").map(str::to_string),
            updated_at_secs: ts,
        };
        push_event(events, event);
        return Some(r#"{"status":"ok","delivered":true}"#.to_string());
    }

    let app = json_str(&obj, "app").unwrap_or("System").trim().to_string();
    let title = json_str(&obj, "title")
        .unwrap_or("Alert")
        .trim()
        .to_string();
    let body = json_str(&obj, "body")
        .or_else(|| json_str(&obj, "message"))
        .unwrap_or("")
        .trim()
        .to_string();
    let level = match json_str(&obj, "level")
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("success") => NotificationLevel::Success,
        Some("warning") => NotificationLevel::Warning,
        Some("action") => NotificationLevel::Action,
        Some("info") | None => NotificationLevel::Info,
        Some(_) => return None,
    };
    let duration = json_f64(&obj, "duration").unwrap_or(4.5) as f32;
    let allowed = is_app_allowed(allowed_apps, &app);

    push_event(
        events,
        WebhookEvent::Notification {
            app,
            title,
            body,
            level,
            duration,
            allowed,
            timestamp_secs: ts,
        },
    );

    Some(r#"{"status":"ok","delivered":true}"#.to_string())
}

// ---------------------------------------------------------------------------
// Minimal dependency-free JSON object parser
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum JsonVal {
    Null,
    Bool(bool),
    Number(f64),
    Str(String),
    Other,
}

fn json_str<'a>(map: &'a HashMap<String, JsonVal>, key: &str) -> Option<&'a str> {
    match map.get(key) {
        Some(JsonVal::Str(s)) => Some(s.as_str()),
        _ => None,
    }
}

fn json_f64(map: &HashMap<String, JsonVal>, key: &str) -> Option<f64> {
    match map.get(key) {
        Some(JsonVal::Number(n)) => Some(*n),
        _ => None,
    }
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn next_byte(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        Some(b)
    }

    fn parse_object(&mut self) -> Option<HashMap<String, JsonVal>> {
        self.skip_ws();
        if self.next_byte()? != b'{' {
            return None;
        }
        let mut map = HashMap::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Some(map);
        }

        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            if self.next_byte()? != b':' {
                return None;
            }
            self.skip_ws();
            let val = self.parse_value()?;
            map.insert(key, val);

            self.skip_ws();
            match self.next_byte()? {
                b',' => continue,
                b'}' => break,
                _ => return None,
            }
        }
        Some(map)
    }

    fn parse_value(&mut self) -> Option<JsonVal> {
        self.skip_ws();
        match self.peek()? {
            b'"' => self.parse_string().map(JsonVal::Str),
            b'n' => {
                self.expect_bytes(b"null")?;
                Some(JsonVal::Null)
            }
            b't' => {
                self.expect_bytes(b"true")?;
                Some(JsonVal::Bool(true))
            }
            b'f' => {
                self.expect_bytes(b"false")?;
                Some(JsonVal::Bool(false))
            }
            b'{' | b'[' => {
                self.skip_compound()?;
                Some(JsonVal::Other)
            }
            b'-' | b'0'..=b'9' => self.parse_number().map(JsonVal::Number),
            _ => None,
        }
    }

    fn expect_bytes(&mut self, expected: &[u8]) -> Option<()> {
        if self.bytes.get(self.pos..self.pos + expected.len())? == expected {
            self.pos += expected.len();
            Some(())
        } else {
            None
        }
    }

    fn parse_string(&mut self) -> Option<String> {
        if self.next_byte()? != b'"' {
            return None;
        }
        let mut out = String::new();
        while let Some(b) = self.next_byte() {
            match b {
                b'"' => return Some(out),
                b'\\' => {
                    let esc = self.next_byte()?;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hex = std::str::from_utf8(self.bytes.get(self.pos..self.pos + 4)?)
                                .ok()?;
                            let code = u32::from_str_radix(hex, 16).ok()?;
                            self.pos += 4;
                            out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                        }
                        _ => return None,
                    }
                }
                _ => {
                    // Preserve UTF-8 multi-byte sequences cleanly.
                    let start = self.pos - 1;
                    let s = std::str::from_utf8(&self.bytes[start..]).ok()?;
                    let ch = s.chars().next()?;
                    out.push(ch);
                    self.pos = start + ch.len_utf8();
                }
            }
        }
        None
    }

    fn parse_number(&mut self) -> Option<f64> {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if matches!(b, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E') {
                self.pos += 1;
            } else {
                break;
            }
        }
        let s = std::str::from_utf8(&self.bytes[start..self.pos]).ok()?;
        s.parse::<f64>().ok()
    }

    fn skip_compound(&mut self) -> Option<()> {
        let open = self.next_byte()?;
        let close = if open == b'{' { b'}' } else { b']' };
        let mut depth = 1usize;
        while depth > 0 {
            match self.next_byte()? {
                b'"' => {
                    self.pos -= 1;
                    self.parse_string()?;
                }
                b if b == open => depth += 1,
                b if b == close => depth -= 1,
                _ => {}
            }
        }
        Some(())
    }
}

fn parse_json_object(input: &str) -> Option<HashMap<String, JsonVal>> {
    let mut parser = JsonParser::new(input);
    let obj = parser.parse_object()?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return None;
    }
    Some(obj)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send_http(port: u16, req: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.write_all(req.as_bytes()).unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).unwrap();
        resp
    }

    #[test]
    fn webhook_server_handles_get_options_and_all_post_endpoints() {
        let mut server = WebhookServer::start(WebhookConfig {
            port: 0,
            unix_socket: None,
            allowed_apps: vec!["Claude".to_string()],
            auth_token: None,
        })
        .unwrap();
        let port = server.port();

        let get_resp = send_http(port, "GET / HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert!(get_resp.contains("200 OK"));
        assert!(get_resp.contains("Venu Dynamic Notch"));
        assert!(get_resp.contains(r#""auth_required":false"#));
        assert!(!get_resp.contains("Access-Control-Allow-Origin"));

        let opt_resp = send_http(port, "OPTIONS / HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert!(opt_resp.contains("204 No Content"));
        assert!(!opt_resp.contains("Access-Control-Allow-Origin"));

        let act_body = r#"{"app":"Claude","state":"start","extra":[1,2,3]}"#;
        let act_req = format!(
            "POST /activity HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
            act_body.len(),
            act_body
        );
        let act_resp = send_http(port, &act_req);
        assert!(act_resp.contains(r#""tracked":true"#));

        let usage_body = r#"{"provider":"claude","context_used_pct":42.5,"cost_usd":1.23,"rate_5h_pct":10.0,"rate_5h_resets_at":null}"#;
        let usage_req = format!(
            "POST /usage HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
            usage_body.len(),
            usage_body
        );
        let usage_resp = send_http(port, &usage_req);
        assert!(usage_resp.contains(r#""delivered":true"#));

        let legacy_usage_body = r#"{"context_used_pct":15.0}"#;
        let legacy_usage_req = format!(
            "POST /usage HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
            legacy_usage_body.len(),
            legacy_usage_body
        );
        assert!(send_http(port, &legacy_usage_req).contains(r#""delivered":true"#));

        let notif_body = r#"{"app":"Codex","title":"Codex CLI","body":"Done \"ok\"","level":"success","duration":4.5}"#;
        let notif_req = format!(
            "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
            notif_body.len(),
            notif_body
        );
        let notif_resp = send_http(port, &notif_req);
        assert!(notif_resp.contains(r#""delivered":true"#));

        let events = server.drain_events();
        assert_eq!(events.len(), 4);
        assert!(matches!(
            &events[0],
            WebhookEvent::Activity {
                app,
                state: ActivityState::Start,
                allowed: true,
                ..
            } if app == "Claude"
        ));
        assert!(matches!(
            &events[1],
            WebhookEvent::Usage {
                provider: Some(prov),
                context_used_pct: Some(pct),
                cost_usd: Some(cost),
                rate_5h_resets_at: None,
                ..
            } if prov == "claude" && (*pct - 42.5).abs() < 0.01 && (*cost - 1.23).abs() < 0.001
        ));
        assert!(matches!(
            &events[2],
            WebhookEvent::Usage {
                provider: None,
                context_used_pct: Some(pct),
                ..
            } if (*pct - 15.0).abs() < 0.01
        ));
        assert!(matches!(
            &events[3],
            WebhookEvent::Notification {
                app,
                title,
                body,
                level: NotificationLevel::Success,
                allowed: false,
                ..
            } if app == "Codex" && title == "Codex CLI" && body == "Done \"ok\""
        ));

        server.stop();
    }

    #[test]
    fn plugin_push_endpoint_parses_valid_payloads_and_rejects_bad_ids() {
        let mut server = WebhookServer::start(WebhookConfig {
            port: 0,
            unix_socket: None,
            allowed_apps: Vec::new(),
            auth_token: None,
        })
        .unwrap();
        let port = server.port();

        let body = r#"{"pill":{"title":"21°","subtitle":"Istanbul"},"panel":[{"type":"heading","text":"Today"}]}"#;
        let req = format!(
            "POST /plugin/weather HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        let resp = send_http(port, &req);
        assert!(resp.contains("200 OK"), "expected 200, got: {resp}");

        let events = server.drain_events();
        assert_eq!(events.len(), 1);
        match &events[0] {
            WebhookEvent::PluginPush { id, response } => {
                assert_eq!(id, "weather");
                let pill = response.pill.as_ref().expect("pill");
                assert_eq!(pill.title, "21°");
                assert_eq!(pill.subtitle.as_deref(), Some("Istanbul"));
                assert_eq!(response.panel.len(), 1);
            }
            other => panic!("expected PluginPush, got {other:?}"),
        }

        // An id that is not a legal plugin id must not reach the store.
        for path in [
            "/plugin/Weather",
            "/plugin/../evil",
            "/plugin/",
            "/plugin/a/b",
        ] {
            let req = format!(
                "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            let resp = send_http(port, &req);
            assert!(
                resp.contains("400 Bad Request"),
                "{path} should be rejected, got: {resp}"
            );
        }

        // A valid id with a body that is not a PluginResponse is a bad request
        // too, not an empty push.
        let bad_body = r#"{"pill":"not an object"}"#;
        let req = format!(
            "POST /plugin/weather HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
            bad_body.len(),
            bad_body
        );
        assert!(send_http(port, &req).contains("400 Bad Request"));

        assert!(server.drain_events().is_empty());
        server.stop();
    }

    #[test]
    fn webhook_rejects_oversized_http_payload_with_413() {
        let mut server = WebhookServer::start(WebhookConfig {
            port: 0,
            unix_socket: None,
            allowed_apps: Vec::new(),
            auth_token: None,
        })
        .unwrap();
        let port = server.port();

        let big_body = format!(r#"{{"title":"{}"}}"#, "a".repeat(MAX_REQUEST_BYTES + 1024));
        let req = format!(
            "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
            big_body.len(),
            big_body
        );
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let _ = stream.write_all(req.as_bytes());
        let _ = stream.shutdown(std::net::Shutdown::Write);
        let mut resp = String::new();
        let _ = stream.read_to_string(&mut resp);
        assert!(
            resp.contains("413 Payload Too Large"),
            "expected 413 response, got: {resp}"
        );
        assert!(server.drain_events().is_empty());

        server.stop();
    }

    #[test]
    fn webhook_unix_socket_sets_0600_permissions_and_rejects_oversized_payload() {
        let sock_path = std::env::temp_dir().join(format!(
            "venu-webhook-perm-test-{}.sock",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&sock_path);

        let mut server = WebhookServer::start(WebhookConfig {
            port: 0,
            unix_socket: Some(sock_path.clone()),
            allowed_apps: Vec::new(),
            auth_token: None,
        })
        .unwrap();

        let mode = std::fs::metadata(&sock_path)
            .expect("unix socket metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "unix socket must be 0600, got {:o}", mode);

        // Valid raw JSON over Unix socket should succeed.
        {
            let mut client = UnixStream::connect(&sock_path).unwrap();
            client
                .write_all(br#"{"app":"Claude","title":"Hi","body":"ok"}"#)
                .unwrap();
            client.shutdown(std::net::Shutdown::Write).unwrap();
            let mut resp = String::new();
            client.read_to_string(&mut resp).unwrap();
            assert!(resp.contains(r#""delivered":true"#), "got: {resp}");
        }
        assert_eq!(server.drain_events().len(), 1);

        // Oversized raw JSON over Unix socket should be rejected.
        {
            let mut client = UnixStream::connect(&sock_path).unwrap();
            let oversized = format!(r#"{{"body":"{}"}}"#, "x".repeat(MAX_REQUEST_BYTES + 512));
            let _ = client.write_all(oversized.as_bytes());
            let _ = client.shutdown(std::net::Shutdown::Write);
            let mut resp = String::new();
            client.read_to_string(&mut resp).unwrap();
            assert!(resp.contains("Payload too large"), "got: {resp}");
        }
        assert!(server.drain_events().is_empty());

        server.stop();
        assert!(!sock_path.exists());
    }

    #[test]
    fn resolve_unix_socket_path_prefers_xdg_runtime_dir() {
        assert_eq!(
            resolve_unix_socket_path(Some(OsStr::new("/run/user/1000")), None, None, 1000),
            PathBuf::from("/run/user/1000/venu-agent.sock")
        );
        assert_eq!(
            resolve_unix_socket_path(Some(OsStr::new("")), None, None, 5),
            PathBuf::from("/tmp/venu-5/venu-agent.sock")
        );
        assert_eq!(
            resolve_unix_socket_path(None, None, None, 5),
            PathBuf::from("/tmp/venu-5/venu-agent.sock")
        );
    }

    #[test]
    fn resolve_unix_socket_path_follows_xdg_cache_and_uid_fallbacks() {
        assert_eq!(
            resolve_unix_socket_path(
                Some(OsStr::new("/run/user/12")),
                Some(OsStr::new("/cache")),
                Some(OsStr::new("/home/u")),
                12
            ),
            PathBuf::from("/run/user/12/venu-agent.sock")
        );
        assert_eq!(
            resolve_unix_socket_path(
                None,
                Some(OsStr::new("/cache")),
                Some(OsStr::new("/home/u")),
                12
            ),
            PathBuf::from("/cache/venu/venu-agent.sock")
        );
        assert_eq!(
            resolve_unix_socket_path(
                Some(OsStr::new("")),
                Some(OsStr::new("")),
                Some(OsStr::new("/home/u")),
                12
            ),
            PathBuf::from("/home/u/.cache/venu/venu-agent.sock")
        );
        assert_eq!(
            resolve_unix_socket_path(None, None, None, 12),
            PathBuf::from("/tmp/venu-12/venu-agent.sock")
        );
    }

    #[test]
    fn ensure_webhook_token_creates_0600_hex_token_and_reuses_it() {
        let base = std::env::temp_dir().join(format!("venu-token-test-{}", std::process::id()));
        let dir = base.join("venu");
        let path = dir.join(WEBHOOK_TOKEN_NAME);
        let _ = std::fs::remove_dir_all(&base);

        let token = ensure_webhook_token_at(&path).unwrap();
        assert_eq!(token.len(), 64);
        assert!(token
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
        assert_eq!(
            std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(ensure_webhook_token_at(&path).unwrap(), token);
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );

        std::fs::write(&path, "short-bad").unwrap();
        let regenerated = ensure_webhook_token_at(&path).unwrap();
        assert_eq!(regenerated.len(), 64);
        assert_ne!(regenerated, "short-bad");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn read_webhook_token_never_mints_a_token_for_the_settings_page() {
        let base = std::env::temp_dir().join(format!("venu-token-read-{}", std::process::id()));
        let path = base.join(WEBHOOK_TOKEN_NAME);
        let _ = std::fs::remove_dir_all(&base);

        assert!(read_webhook_token_at(&path).is_err());
        assert!(!path.exists(), "reading must not create a token file");

        let token = ensure_webhook_token_at(&path).unwrap();
        assert_eq!(read_webhook_token_at(&path).unwrap(), token);

        std::fs::write(&path, "not-a-token").unwrap();
        assert!(read_webhook_token_at(&path).is_err());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn webhook_tcp_requires_bearer_or_x_venu_token_when_configured() {
        let expected = "abcDEF0123456789abcdef0123456789";
        let mut server = WebhookServer::start(WebhookConfig {
            port: 0,
            unix_socket: None,
            allowed_apps: Vec::new(),
            auth_token: Some(expected.into()),
        })
        .unwrap();
        let port = server.port();

        let get_resp = send_http(port, "GET / HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert!(get_resp.contains("200 OK"));
        assert!(get_resp.contains(r#""auth_required":true"#));
        assert!(!get_resp.contains("Access-Control-Allow-Origin"));

        let opt_resp = send_http(port, "OPTIONS / HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert!(opt_resp.contains("204 No Content"));
        assert!(!opt_resp.contains("Access-Control-Allow-Origin"));

        let body = r#"{"title":"auth"}"#;
        let req = |header: &str| {
            format!(
                "POST / HTTP/1.1\r\nHost: localhost\r\n{header}Content-Length: {}\r\n\r\n{body}",
                body.len()
            )
        };
        for header in [
            "",
            "Authorization: Bearer wrong\r\n",
            "X-Venu-Token: wrong\r\n",
        ] {
            let resp = send_http(port, &req(header));
            assert!(resp.contains("401 Unauthorized"), "got: {resp}");
            assert!(resp.contains("Unauthorized"), "got: {resp}");
            assert!(server.drain_events().is_empty());
        }
        assert!(send_http(
            port,
            &req("Authorization: bEaReR abcDEF0123456789abcdef0123456789\r\n")
        )
        .contains("200 OK"));
        assert!(send_http(
            port,
            &req("X-Venu-Token: abcDEF0123456789abcdef0123456789\r\n")
        )
        .contains("200 OK"));
        assert_eq!(server.drain_events().len(), 2);
        server.stop();
    }

    #[test]
    fn webhook_unix_socket_accepts_without_http_token_even_when_tcp_auth_enabled() {
        let path = std::env::temp_dir().join(format!("venu-auth-unix-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut server = WebhookServer::start(WebhookConfig {
            port: 0,
            unix_socket: Some(path.clone()),
            allowed_apps: Vec::new(),
            auth_token: Some("abcDEF0123456789abcdef0123456789".into()),
        })
        .unwrap();

        let tcp_resp = send_http(
            server.port(),
            "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: 16\r\n\r\n{\"title\":\"nope\"}",
        );
        assert!(tcp_resp.contains("401 Unauthorized"));
        assert!(server.drain_events().is_empty());

        {
            let mut client = UnixStream::connect(&path).unwrap();
            client.write_all(br#"{"title":"raw-unix"}"#).unwrap();
            client.shutdown(std::net::Shutdown::Write).unwrap();
            let mut response = String::new();
            client.read_to_string(&mut response).unwrap();
            assert!(response.contains(r#""delivered":true"#), "got: {response}");
        }
        {
            let mut client = UnixStream::connect(&path).unwrap();
            let body = r#"{"title":"http-unix"}"#;
            write!(
                client,
                "POST / HTTP/1.1\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            client.shutdown(std::net::Shutdown::Write).unwrap();
            let mut response = String::new();
            client.read_to_string(&mut response).unwrap();
            assert!(response.contains("200 OK"), "got: {response}");
        }
        {
            let mut client = UnixStream::connect(&path).unwrap();
            let body = r#"{"title":"http-unix-with-token"}"#;
            write!(
                client,
                "POST / HTTP/1.1\r\nAuthorization: Bearer abcDEF0123456789abcdef0123456789\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            client.shutdown(std::net::Shutdown::Write).unwrap();
            let mut response = String::new();
            client.read_to_string(&mut response).unwrap();
            assert!(response.contains("200 OK"), "got: {response}");
        }

        assert_eq!(server.drain_events().len(), 3);
        server.stop();
    }

    // These tests deliberately never touch `provider_usage_store()`: the live
    // store is shared with `usage_poller`, and webhook tests must stay
    // deterministic without serializing against the poller's store lock.
    #[test]
    fn app_whitelist_fails_closed_when_the_lock_is_poisoned() {
        let allowed_apps = Arc::new(RwLock::new(vec!["Claude".to_string()]));
        let poisoned = Arc::clone(&allowed_apps);
        let _ = thread::spawn(move || {
            let _guard = poisoned.write().expect("fresh lock");
            panic!("poison the allowed-apps lock");
        })
        .join();

        assert!(allowed_apps.is_poisoned());
        assert!(allowed_apps.read().is_err());
        assert!(
            !is_app_allowed(&allowed_apps, "Claude"),
            "a poisoned whitelist must refuse every app"
        );
        assert!(!is_app_allowed(&allowed_apps, "System"));
    }

    #[test]
    fn slow_client_on_one_connection_does_not_block_another() {
        let mut server = WebhookServer::start(WebhookConfig {
            port: 0,
            unix_socket: None,
            allowed_apps: Vec::new(),
            auth_token: None,
        })
        .unwrap();
        let port = server.port();

        // Hold a half-sent request open; its worker parks in the read loop
        // until the socket timeout.
        let mut slow = TcpStream::connect(("127.0.0.1", port)).unwrap();
        slow.write_all(b"POST / HTTP/1.1\r\nHost: localhost\r\n")
            .unwrap();
        slow.flush().unwrap();

        // A complete request (Content-Length, so the reader finishes without
        // waiting for EOF) must be answered while the slow client is stuck.
        let body = r#"{"app":"Claude","title":"fast","body":"ok"}"#;
        let req = format!(
            "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        let started = Instant::now();
        let resp = send_http(port, &req);
        let elapsed = started.elapsed();

        assert!(resp.contains("200 OK"), "got: {resp}");
        assert!(
            elapsed < Duration::from_secs(1),
            "second client waited {elapsed:?} behind the slow one"
        );

        drop(slow);
        server.stop();
    }
}
