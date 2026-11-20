//! Local HTTP (and optional Unix socket) webhook server for Venu on Linux.
//!
//! Matches Venu's Windows webhook protocol (`127.0.0.1:18923` by default) with
//! zero external dependencies:
//! - `OPTIONS *` -> `204 No Content` (CORS preflight)
//! - `GET *` -> `200 OK` `{"status":"running","service":"Venu Dynamic Notch"}`
//! - `POST /activity` -> `{"app": "...", "state": "start"|"stop"}`
//! - `POST /usage` -> Claude Code `statusLine` usage snapshot
//! - `POST /` (or any other POST path) -> notification alert payload
//!
//! Incoming alerts and agent events are pushed into a thread-safe queue
//! drained by the UI/platform loop via [`WebhookServer::drain_events`].

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use venu_core::notch::notify::NotificationLevel;

/// Default local HTTP webhook port (matches `venu-core` & Windows Venu).
pub const DEFAULT_WEBHOOK_PORT: u16 = 18923;
/// Fallback Unix domain socket path when `$XDG_RUNTIME_DIR` is unset.
pub const DEFAULT_UNIX_SOCKET: &str = "/tmp/venu-agent.sock";
const UNIX_SOCKET_NAME: &str = "venu-agent.sock";

const MAX_REQUEST_BYTES: usize = 64 * 1024;
const MAX_EVENT_QUEUE: usize = 128;
const SOCKET_ACCEPT_POLL: Duration = Duration::from_millis(100);
const SOCKET_IO_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_REQUEST_DURATION: Duration = Duration::from_secs(5);

/// Returns the preferred Unix domain socket path for local CLI/agent hooks:
/// `$XDG_RUNTIME_DIR/venu-agent.sock` if `$XDG_RUNTIME_DIR` is set and
/// non-empty, otherwise `/tmp/venu-agent.sock`.
pub fn default_unix_socket_path() -> PathBuf {
    resolve_unix_socket_path(std::env::var_os("XDG_RUNTIME_DIR").as_deref())
}

fn resolve_unix_socket_path(xdg_runtime_dir: Option<&std::ffi::OsStr>) -> PathBuf {
    if let Some(runtime_dir) = xdg_runtime_dir.filter(|v| !v.is_empty()) {
        return PathBuf::from(runtime_dir).join(UNIX_SOCKET_NAME);
    }
    PathBuf::from(DEFAULT_UNIX_SOCKET)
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
        context_used_pct: Option<f32>,
        cost_usd: Option<f64>,
        rate_5h_pct: Option<f32>,
        rate_5h_resets_at: Option<String>,
        rate_7d_pct: Option<f32>,
        rate_7d_resets_at: Option<String>,
        updated_at_secs: u64,
    },
}

/// Configuration for [`WebhookServer`].
#[derive(Debug, Clone)]
pub struct WebhookConfig {
    pub port: u16,
    pub unix_socket: Option<PathBuf>,
    pub allowed_apps: Vec<String>,
}

impl Default for WebhookConfig {
    fn default() -> Self {
        Self {
            port: DEFAULT_WEBHOOK_PORT,
            unix_socket: Some(default_unix_socket_path()),
            allowed_apps: Vec::new(),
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
        let stop = Arc::new(AtomicBool::new(false));

        let tcp_handle = {
            let events = Arc::clone(&events);
            let allowed = Arc::clone(&allowed_apps);
            let stop = Arc::clone(&stop);
            thread::Builder::new()
                .name("venu-webhook-tcp".to_string())
                .spawn(move || accept_tcp_loop(listener, events, allowed, stop))?
        };

        let mut unix_socket_bound = None;
        let mut unix_handle = None;
        if let Some(sock_path) = config.unix_socket {
            match bind_unix_listener(&sock_path) {
                Ok(u_listener) => {
                    unix_socket_bound = Some(sock_path);
                    let events = Arc::clone(&events);
                    let allowed = Arc::clone(&allowed_apps);
                    let stop = Arc::clone(&stop);
                    unix_handle = thread::Builder::new()
                        .name("venu-webhook-unix".to_string())
                        .spawn(move || accept_unix_loop(u_listener, events, allowed, stop))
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

fn accept_tcp_loop(
    listener: TcpListener,
    events: Arc<Mutex<Vec<WebhookEvent>>>,
    allowed_apps: Arc<RwLock<Vec<String>>>,
    stop: Arc<AtomicBool>,
) {
    while !stop.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(SOCKET_IO_TIMEOUT));
                let _ = stream.set_write_timeout(Some(SOCKET_IO_TIMEOUT));
                handle_stream(stream, &events, &allowed_apps);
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
    stop: Arc<AtomicBool>,
) {
    while !stop.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(SOCKET_IO_TIMEOUT));
                let _ = stream.set_write_timeout(Some(SOCKET_IO_TIMEOUT));
                handle_unix_stream(stream, &events, &allowed_apps);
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
            if let Some(pos) = text.find("\r\n\r\n") {
                header_end = Some((pos, 4));
                content_length = parse_content_length(&text[..pos]);
            } else if let Some(pos) = text.find("\n\n") {
                header_end = Some((pos, 2));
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
) {
    let resp = match read_http_request(&mut stream) {
        ReadRequest::Ok(req_str) => process_http_request(&req_str, events, allowed_apps),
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
                process_http_request(&req_str, events, allowed_apps)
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
         Access-Control-Allow-Origin: *\r\n\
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
                Access-Control-Allow-Origin: *\r\n\
                Access-Control-Allow-Methods: POST, GET, OPTIONS\r\n\
                Access-Control-Allow-Headers: Content-Type\r\n\
                Content-Length: 0\r\n\r\n"
            .to_string();
    }

    if first_line.starts_with("GET") {
        return http_response(
            "200 OK",
            r#"{"status":"running","service":"Venu Dynamic Notch"}"#,
        );
    }

    if first_line.starts_with("POST") {
        let body_opt = if let Some(pos) = req_str.find("\r\n\r\n") {
            Some(&req_str[pos + 4..])
        } else {
            req_str.find("\n\n").map(|pos| &req_str[pos + 2..])
        };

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
    let Ok(list) = allowed_apps.read() else {
        return true;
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
    let obj = parse_json_object(body_str)?;
    let ts = now_epoch_secs();

    if path == "/activity" {
        let state_raw = json_str(&obj, "state")?;
        let state = match state_raw.trim().to_ascii_lowercase().as_str() {
            "start" | "running" => ActivityState::Start,
            "stop" | "done" | "idle" => ActivityState::Stop,
            _ => return None,
        };
        let app = json_str(&obj, "app")
            .unwrap_or("System")
            .trim()
            .to_string();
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

    let app = json_str(&obj, "app")
        .unwrap_or("System")
        .trim()
        .to_string();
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
                            let hex = std::str::from_utf8(
                                self.bytes.get(self.pos..self.pos + 4)?,
                            )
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
        })
        .unwrap();
        let port = server.port();

        let get_resp = send_http(port, "GET / HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert!(get_resp.contains("200 OK"));
        assert!(get_resp.contains("Venu Dynamic Notch"));

        let opt_resp = send_http(port, "OPTIONS / HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert!(opt_resp.contains("204 No Content"));

        let act_body = r#"{"app":"Claude","state":"start","extra":[1,2,3]}"#;
        let act_req = format!(
            "POST /activity HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
            act_body.len(),
            act_body
        );
        let act_resp = send_http(port, &act_req);
        assert!(act_resp.contains(r#""tracked":true"#));

        let usage_body = r#"{"context_used_pct":42.5,"cost_usd":1.23,"rate_5h_pct":10.0,"rate_5h_resets_at":null}"#;
        let usage_req = format!(
            "POST /usage HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
            usage_body.len(),
            usage_body
        );
        let usage_resp = send_http(port, &usage_req);
        assert!(usage_resp.contains(r#""delivered":true"#));

        let notif_body = r#"{"app":"Codex","title":"Codex CLI","body":"Done \"ok\"","level":"success","duration":4.5}"#;
        let notif_req = format!(
            "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
            notif_body.len(),
            notif_body
        );
        let notif_resp = send_http(port, &notif_req);
        assert!(notif_resp.contains(r#""delivered":true"#));

        let events = server.drain_events();
        assert_eq!(events.len(), 3);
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
                context_used_pct: Some(pct),
                cost_usd: Some(cost),
                rate_5h_resets_at: None,
                ..
            } if (*pct - 42.5).abs() < 0.01 && (*cost - 1.23).abs() < 0.001
        ));
        assert!(matches!(
            &events[2],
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
    fn webhook_rejects_oversized_http_payload_with_413() {
        let mut server = WebhookServer::start(WebhookConfig {
            port: 0,
            unix_socket: None,
            allowed_apps: Vec::new(),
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
        use std::ffi::OsStr;
        assert_eq!(
            resolve_unix_socket_path(Some(OsStr::new("/run/user/1000"))),
            PathBuf::from("/run/user/1000/venu-agent.sock")
        );
        assert_eq!(
            resolve_unix_socket_path(Some(OsStr::new(""))),
            PathBuf::from(DEFAULT_UNIX_SOCKET)
        );
        assert_eq!(
            resolve_unix_socket_path(None),
            PathBuf::from(DEFAULT_UNIX_SOCKET)
        );
    }
}
