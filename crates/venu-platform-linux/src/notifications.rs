//! Linux D-Bus notification monitor (`org.freedesktop.Notifications.Notify`).
//!
//! Uses `org.freedesktop.DBus.Monitoring.BecomeMonitor` on a dedicated session
//! D-Bus connection to observe desktop notifications sent by any application
//! without claiming the `org.freedesktop.Notifications` bus name (so the user's
//! existing notification daemon continues to work normally).
//!
//! If `BecomeMonitor` is denied by the bus policy or sandbox, the error is
//! logged and the provider degrades gracefully without panicking.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{SystemTime, UNIX_EPOCH};

use venu_core::platform::NotificationProvider;
use zbus::blocking::{Connection, MessageIterator};
use zbus::message::Type as MessageType;
use zbus::zvariant::{OwnedValue, Value};

const NOTIFY_MATCH_RULE: &str =
    "type='method_call',interface='org.freedesktop.Notifications',member='Notify'";
const MAX_CAPTURED_QUEUE: usize = 64;

/// A desktop notification captured from `org.freedesktop.Notifications.Notify`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedNotification {
    pub app_name: String,
    pub replaces_id: u32,
    pub app_icon: String,
    pub summary: String,
    pub body: String,
    pub actions: Vec<String>,
    /// Freedesktop urgency hint (`0` = low, `1` = normal, `2` = critical).
    pub urgency: Option<u8>,
    pub expire_timeout: i32,
    pub timestamp_secs: u64,
}

/// Linux D-Bus monitoring implementation of [`NotificationProvider`].
pub struct LinuxNotificationProvider {
    enabled: Arc<AtomicBool>,
    supported: Arc<AtomicBool>,
    toast_duration_secs: Arc<AtomicU64>,
    queue: Arc<Mutex<Vec<CapturedNotification>>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Default for LinuxNotificationProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl LinuxNotificationProvider {
    /// Creates a new notification provider (initially disabled until
    /// [`NotificationProvider::set_enabled`] is called with `true`).
    pub fn new() -> Self {
        let has_session_bus = std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some();
        Self {
            enabled: Arc::new(AtomicBool::new(false)),
            supported: Arc::new(AtomicBool::new(has_session_bus)),
            toast_duration_secs: Arc::new(AtomicU64::new(5)),
            queue: Arc::new(Mutex::new(Vec::new())),
            stop: Arc::new(AtomicBool::new(false)),
            worker: None,
        }
    }

    /// Drains all captured notifications accumulated since the last call.
    pub fn drain_captured(&mut self) -> Vec<CapturedNotification> {
        let mut guard = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *guard)
    }

    /// Returns the configured toast duration in seconds.
    pub fn toast_duration_secs(&self) -> u64 {
        self.toast_duration_secs.load(Ordering::Relaxed)
    }

    fn ensure_worker_started(&mut self) {
        if self.worker.is_some() || self.stop.load(Ordering::Acquire) {
            return;
        }

        let enabled = Arc::clone(&self.enabled);
        let supported = Arc::clone(&self.supported);
        let queue = Arc::clone(&self.queue);
        let stop = Arc::clone(&self.stop);

        match thread::Builder::new()
            .name("venu-dbus-notify-monitor".to_string())
            .spawn(move || monitor_loop(enabled, supported, queue, stop))
        {
            Ok(handle) => self.worker = Some(handle),
            Err(err) => {
                eprintln!("[venu-notifications] failed to spawn monitor thread: {err}");
                self.supported.store(false, Ordering::Release);
            }
        }
    }
}

impl Drop for LinuxNotificationProvider {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // The blocking MessageIterator may be waiting on D-Bus I/O, so detach
        // rather than blocking UI teardown indefinitely.
        self.worker.take();
    }
}

impl NotificationProvider for LinuxNotificationProvider {
    fn is_supported(&self) -> bool {
        self.supported.load(Ordering::Acquire)
    }

    fn set_enabled(&mut self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Release);
        if enabled {
            self.ensure_worker_started();
        }
    }

    fn set_toast_duration_secs(&mut self, secs: u64) {
        self.toast_duration_secs.store(secs, Ordering::Relaxed);
    }

    fn poll(&mut self) {
        if self.enabled.load(Ordering::Acquire) && self.worker.is_none() {
            self.ensure_worker_started();
        }
    }
}

type NotifyArgs = (
    String,
    u32,
    String,
    String,
    String,
    Vec<String>,
    HashMap<String, OwnedValue>,
    i32,
);

fn parse_urgency(hints: &HashMap<String, OwnedValue>) -> Option<u8> {
    let val = hints.get("urgency")?;
    match &**val {
        Value::U8(v) => Some(*v),
        Value::I32(v) if (0..=255).contains(v) => Some(*v as u8),
        Value::U32(v) if *v <= 255 => Some(*v as u8),
        _ => None,
    }
}

fn parse_notify_tuple(args: NotifyArgs, timestamp_secs: u64) -> CapturedNotification {
    let (app_name, replaces_id, app_icon, summary, body, actions, hints, expire_timeout) = args;
    let urgency = parse_urgency(&hints);
    CapturedNotification {
        app_name,
        replaces_id,
        app_icon,
        summary,
        body,
        actions,
        urgency,
        expire_timeout,
        timestamp_secs,
    }
}

fn push_captured(queue: &Arc<Mutex<Vec<CapturedNotification>>>, item: CapturedNotification) {
    let mut guard = queue.lock().unwrap_or_else(|e| e.into_inner());
    if guard.len() >= MAX_CAPTURED_QUEUE {
        let excess = guard.len() + 1 - MAX_CAPTURED_QUEUE;
        guard.drain(..excess);
    }
    guard.push(item);
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn monitor_loop(
    enabled: Arc<AtomicBool>,
    supported: Arc<AtomicBool>,
    queue: Arc<Mutex<Vec<CapturedNotification>>>,
    stop: Arc<AtomicBool>,
) {
    let conn = match Connection::session() {
        Ok(c) => c,
        Err(err) => {
            eprintln!("[venu-notifications] session D-Bus unavailable: {err}");
            supported.store(false, Ordering::Release);
            return;
        }
    };

    let rules: &[&str] = &[NOTIFY_MATCH_RULE];
    if let Err(err) = conn.call_method(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        Some("org.freedesktop.DBus.Monitoring"),
        "BecomeMonitor",
        &(rules, 0u32),
    ) {
        eprintln!(
            "[venu-notifications] org.freedesktop.DBus.Monitoring.BecomeMonitor denied or unsupported: {err}"
        );
        supported.store(false, Ordering::Release);
        return;
    }

    supported.store(true, Ordering::Release);

    let iter = MessageIterator::from(conn);
    for msg_res in iter {
        if stop.load(Ordering::Acquire) {
            break;
        }

        let msg = match msg_res {
            Ok(m) => m,
            Err(err) => {
                eprintln!("[venu-notifications] D-Bus monitor stream error: {err}");
                break;
            }
        };

        if !enabled.load(Ordering::Acquire) {
            continue;
        }

        let header = msg.header();
        if header.message_type() != MessageType::MethodCall {
            continue;
        }
        if header.interface().map(|i| i.as_str()) != Some("org.freedesktop.Notifications") {
            continue;
        }
        if header.member().map(|m| m.as_str()) != Some("Notify") {
            continue;
        }

        match msg.body().deserialize::<NotifyArgs>() {
            Ok(args) => {
                let captured = parse_notify_tuple(args, now_epoch_secs());
                push_captured(&queue, captured);
            }
            Err(err) => {
                eprintln!("[venu-notifications] failed to decode Notify body: {err}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_notify_args_and_urgency_hint() {
        let mut hints = HashMap::new();
        hints.insert("urgency".to_string(), OwnedValue::from(2u8));

        let captured = parse_notify_tuple(
            (
                "Signal".to_string(),
                7,
                "signal-desktop".to_string(),
                "New message".to_string(),
                "Hey there".to_string(),
                vec!["default".to_string(), "Open".to_string()],
                hints,
                5000,
            ),
            1_700_000_000,
        );

        assert_eq!(captured.app_name, "Signal");
        assert_eq!(captured.replaces_id, 7);
        assert_eq!(captured.app_icon, "signal-desktop");
        assert_eq!(captured.summary, "New message");
        assert_eq!(captured.body, "Hey there");
        assert_eq!(captured.actions, vec!["default", "Open"]);
        assert_eq!(captured.urgency, Some(2));
        assert_eq!(captured.expire_timeout, 5000);
        assert_eq!(captured.timestamp_secs, 1_700_000_000);
    }

    #[test]
    fn queue_is_bounded_and_drains_cleanly() {
        let mut provider = LinuxNotificationProvider::new();
        for i in 0..(MAX_CAPTURED_QUEUE + 5) {
            push_captured(
                &provider.queue,
                CapturedNotification {
                    app_name: format!("app-{i}"),
                    replaces_id: i as u32,
                    app_icon: String::new(),
                    summary: "sum".to_string(),
                    body: "body".to_string(),
                    actions: Vec::new(),
                    urgency: None,
                    expire_timeout: -1,
                    timestamp_secs: i as u64,
                },
            );
        }

        let drained = provider.drain_captured();
        assert_eq!(drained.len(), MAX_CAPTURED_QUEUE);
        assert_eq!(drained[0].replaces_id, 5);
        assert!(provider.drain_captured().is_empty());
    }
}
