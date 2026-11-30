//! Linux D-Bus notification monitor (`org.freedesktop.Notifications`).
//!
//! Uses `org.freedesktop.DBus.Monitoring.BecomeMonitor` on a dedicated session
//! D-Bus connection to observe desktop notifications sent by any application
//! without claiming the `org.freedesktop.Notifications` bus name (so the user's
//! existing notification daemon continues to work normally).
//!
//! Three pieces of bus traffic make up a notification's lifecycle:
//! - the `Notify` method call, which carries the notification itself,
//! - the daemon's reply to that call, which carries the server-assigned id,
//! - the `NotificationClosed` signal, which withdraws it again.
//!
//! The reply is correlated to its call by the call's sender unique name and
//! serial (the reply's destination and reply serial); a small bounded map holds
//! calls whose reply has not arrived yet. If that map overflows, or the daemon
//! never answers, the call is forwarded without an id rather than dropped, so it
//! still shows — it just cannot be closed by id afterwards.
//!
//! If `BecomeMonitor` is denied by the bus policy or sandbox, the error is
//! logged and the provider degrades gracefully without panicking.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use venu_core::notch::notify::NativeNotificationEvent;
use venu_core::platform::NotificationProvider;
use zbus::blocking::{Connection, MessageIterator};
use zbus::message::Type as MessageType;
use zbus::zvariant::{OwnedValue, Value};

const NOTIFY_CALL_RULE: &str =
    "type='method_call',interface='org.freedesktop.Notifications',member='Notify'";
const NOTIFY_CLOSED_RULE: &str =
    "type='signal',interface='org.freedesktop.Notifications',member='NotificationClosed'";
/// A reply carries no interface or member, so the type is the only rule that
/// can be matched. [`PendingNotifies::take`] keeps every unrelated return out of
/// the queue, which is what makes the wide rule cheap.
const METHOD_RETURN_RULE: &str = "type='method_return'";
/// Events waiting for the UI thread. Bounded so a chatty desktop cannot grow it.
const MAX_EVENT_QUEUE: usize = 64;
/// `Notify` calls waiting for their reply. A daemon that never replies must not
/// grow this for the length of the session.
const MAX_PENDING_NOTIFY: usize = 32;
/// How long a call may wait for its reply before it is forwarded without a
/// server id. A live daemon answers in microseconds; this only catches a broken
/// or hung one, where showing the notification still beats hiding it.
const PENDING_TIMEOUT: Duration = Duration::from_secs(2);

/// The `Notify` signature: `app_name, replaces_id, app_icon, summary, body,
/// actions, hints, expire_timeout`.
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

/// Identifies one `Notify` call on the bus. Serials are per connection, so the
/// sender's unique name is part of the key: another app's reply serial must not
/// resolve someone else's call.
#[derive(Debug, Clone, PartialEq, Eq)]
struct NotifyKey {
    serial: u32,
    sender: String,
}

/// A `Notify` call whose reply has not arrived yet.
#[derive(Debug)]
struct PendingNotify {
    args: NotifyArgs,
    captured_at: Instant,
    captured_at_secs: u64,
}

/// Bounded FIFO of calls waiting for their reply, oldest first.
#[derive(Debug, Default)]
struct PendingNotifies {
    entries: VecDeque<(NotifyKey, PendingNotify)>,
}

impl PendingNotifies {
    /// Remember `pending`. Returns the oldest entry when the cap pushes it out,
    /// so the caller can still forward it (without a server id).
    fn insert(
        &mut self,
        key: NotifyKey,
        pending: PendingNotify,
    ) -> Option<(NotifyKey, PendingNotify)> {
        let evicted = if self.entries.len() >= MAX_PENDING_NOTIFY {
            self.entries.pop_front()
        } else {
            None
        };
        self.entries.push_back((key, pending));
        evicted
    }

    /// Remove and return the call that `sender` and `serial` answer.
    fn take(&mut self, sender: &str, serial: u32) -> Option<PendingNotify> {
        let index = self
            .entries
            .iter()
            .position(|(key, _)| key.serial == serial && key.sender == sender)?;
        self.entries.remove(index).map(|(_, pending)| pending)
    }

    /// Pop every call that has waited longer than `max_age`, oldest first.
    fn flush_stale(&mut self, now: Instant, max_age: Duration) -> Vec<(NotifyKey, PendingNotify)> {
        let mut flushed = Vec::new();
        loop {
            let stale = self
                .entries
                .front()
                .is_some_and(|(_, pending)| now.duration_since(pending.captured_at) >= max_age);
            if !stale {
                break;
            }
            if let Some(entry) = self.entries.pop_front() {
                flushed.push(entry);
            }
        }
        flushed
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Linux D-Bus monitoring implementation of [`NotificationProvider`].
pub struct LinuxNotificationProvider {
    enabled: Arc<AtomicBool>,
    supported: Arc<AtomicBool>,
    toast_duration_secs: Arc<AtomicU64>,
    events: Arc<Mutex<VecDeque<NativeNotificationEvent>>>,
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
            events: Arc::new(Mutex::new(VecDeque::new())),
            stop: Arc::new(AtomicBool::new(false)),
            worker: None,
        }
    }

    /// Drains every native notification event captured since the last call, in
    /// bus order.
    pub fn drain_events(&mut self) -> Vec<NativeNotificationEvent> {
        let mut guard = self.events.lock().unwrap_or_else(|e| e.into_inner());
        guard.drain(..).collect()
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
        let events = Arc::clone(&self.events);
        let stop = Arc::clone(&self.stop);

        match thread::Builder::new()
            .name("venu-dbus-notify-monitor".to_string())
            .spawn(move || monitor_loop(enabled, supported, events, stop))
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

fn parse_urgency(hints: &HashMap<String, OwnedValue>) -> Option<u8> {
    let val = hints.get("urgency")?;
    match &**val {
        Value::U8(v) => Some(*v),
        Value::I32(v) if (0..=255).contains(v) => Some(*v as u8),
        Value::U32(v) if *v <= 255 => Some(*v as u8),
        _ => None,
    }
}

/// Build the event for a captured `Notify` call. `id` is the server-assigned id
/// from the reply, or `None` when the reply never arrived.
fn shown_event(
    id: Option<u32>,
    serial: u32,
    (app_name, replaces_id, _app_icon, summary, body, _actions, hints, _expire_timeout): NotifyArgs,
    timestamp_secs: u64,
) -> NativeNotificationEvent {
    NativeNotificationEvent::Shown {
        id,
        serial: u64::from(serial),
        replaces_id,
        app: app_name,
        title: summary,
        body,
        urgency: parse_urgency(&hints),
        timestamp_secs,
    }
}

fn push_event(
    queue: &Arc<Mutex<VecDeque<NativeNotificationEvent>>>,
    event: NativeNotificationEvent,
) {
    let mut guard = queue.lock().unwrap_or_else(|e| e.into_inner());
    if guard.len() >= MAX_EVENT_QUEUE {
        guard.pop_front();
    }
    guard.push_back(event);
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
    events: Arc<Mutex<VecDeque<NativeNotificationEvent>>>,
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

    let rules: &[&str] = &[NOTIFY_CALL_RULE, NOTIFY_CLOSED_RULE, METHOD_RETURN_RULE];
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
    let mut pending = PendingNotifies::default();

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

        // A daemon that stopped answering must not hide notifications forever:
        // forward calls whose reply is overdue, without a server id.
        for (key, stale) in pending.flush_stale(Instant::now(), PENDING_TIMEOUT) {
            push_event(
                &events,
                shown_event(None, key.serial, stale.args, stale.captured_at_secs),
            );
        }

        let header = msg.header();
        match header.message_type() {
            MessageType::MethodCall => {
                if header.interface().map(|i| i.as_str()) != Some("org.freedesktop.Notifications") {
                    continue;
                }
                if header.member().map(|m| m.as_str()) != Some("Notify") {
                    continue;
                }

                let args = match msg.body().deserialize::<NotifyArgs>() {
                    Ok(args) => args,
                    Err(err) => {
                        eprintln!("[venu-notifications] failed to decode Notify body: {err}");
                        continue;
                    }
                };
                let key = NotifyKey {
                    serial: header.primary().serial_num().get(),
                    sender: header
                        .sender()
                        .map(|name| name.as_str().to_string())
                        .unwrap_or_default(),
                };
                let captured_at_secs = now_epoch_secs();
                let evicted = pending.insert(
                    key,
                    PendingNotify {
                        args,
                        captured_at: Instant::now(),
                        captured_at_secs,
                    },
                );
                if let Some((key, pending)) = evicted {
                    // The queue is full, so this call waited longest and shows
                    // without a server id; only its close event is lost.
                    push_event(
                        &events,
                        shown_event(None, key.serial, pending.args, pending.captured_at_secs),
                    );
                }
            }
            MessageType::MethodReturn => {
                let Some(reply_serial) = header.reply_serial() else {
                    continue;
                };
                let Some(destination) = header.destination() else {
                    continue;
                };
                let Some(pending) = pending.take(destination.as_str(), reply_serial.get()) else {
                    continue;
                };
                let id: u32 = match msg.body().deserialize::<u32>() {
                    Ok(id) => id,
                    Err(err) => {
                        eprintln!("[venu-notifications] failed to decode Notify reply: {err}");
                        continue;
                    }
                };
                push_event(
                    &events,
                    shown_event(
                        Some(id),
                        reply_serial.get(),
                        pending.args,
                        pending.captured_at_secs,
                    ),
                );
            }
            MessageType::Signal => {
                if header.interface().map(|i| i.as_str()) != Some("org.freedesktop.Notifications") {
                    continue;
                }
                if header.member().map(|m| m.as_str()) != Some("NotificationClosed") {
                    continue;
                }
                let (id, reason): (u32, u32) = match msg.body().deserialize() {
                    Ok(parts) => parts,
                    Err(err) => {
                        eprintln!(
                            "[venu-notifications] failed to decode NotificationClosed body: {err}"
                        );
                        continue;
                    }
                };
                push_event(&events, NativeNotificationEvent::Closed { id, reason });
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notify_args(app: &str, summary: &str, body: &str, urgency: Option<u8>) -> NotifyArgs {
        let mut hints = HashMap::new();
        if let Some(urgency) = urgency {
            hints.insert("urgency".to_string(), OwnedValue::from(urgency));
        }
        (
            app.to_string(),
            7,
            "signal-desktop".to_string(),
            summary.to_string(),
            body.to_string(),
            vec!["default".to_string(), "Open".to_string()],
            hints,
            5000,
        )
    }

    #[test]
    fn parses_notify_args_and_urgency_hint() {
        let event = shown_event(
            Some(31),
            12,
            notify_args("Signal", "New message", "Hey there", Some(2)),
            1_700_000_000,
        );

        let NativeNotificationEvent::Shown {
            id,
            serial,
            replaces_id,
            app,
            title,
            body,
            urgency,
            timestamp_secs,
        } = event
        else {
            panic!("expected a Shown event");
        };
        assert_eq!(id, Some(31));
        assert_eq!(serial, 12);
        assert_eq!(replaces_id, 7);
        assert_eq!(app, "Signal");
        assert_eq!(title, "New message");
        assert_eq!(body, "Hey there");
        assert_eq!(urgency, Some(2));
        assert_eq!(timestamp_secs, 1_700_000_000);
    }

    #[test]
    fn event_queue_is_bounded_and_drains_cleanly() {
        let mut provider = LinuxNotificationProvider::new();
        for i in 0..(MAX_EVENT_QUEUE + 5) {
            push_event(
                &provider.events,
                shown_event(
                    Some(i as u32),
                    i as u32,
                    notify_args("app", "sum", &format!("body-{i}"), None),
                    i as u64,
                ),
            );
        }

        let drained = provider.drain_events();
        assert_eq!(drained.len(), MAX_EVENT_QUEUE);
        assert_eq!(
            drained[0],
            shown_event(Some(5), 5, notify_args("app", "sum", "body-5", None), 5)
        );
        assert!(provider.drain_events().is_empty());
    }

    #[test]
    fn pending_notify_matches_its_reply_by_sender_and_serial() {
        let mut pending = PendingNotifies::default();
        let key = NotifyKey {
            serial: 42,
            sender: ":1.7".to_string(),
        };
        pending.insert(
            key,
            PendingNotify {
                args: notify_args("Signal", "New message", "Hey", None),
                captured_at: Instant::now(),
                captured_at_secs: 10,
            },
        );

        assert!(
            pending.take(":1.99", 42).is_none(),
            "another connection's reply serial must not resolve this call"
        );
        assert!(pending.take(":1.7", 43).is_none(), "wrong serial");
        assert_eq!(pending.len(), 1);

        let matched = pending.take(":1.7", 42).expect("the reply's call");
        assert_eq!(matched.captured_at_secs, 10);
        assert_eq!(matched.args.0, "Signal");
        assert_eq!(pending.len(), 0);
    }

    #[test]
    fn pending_notify_is_capped_and_evicts_the_oldest_call() {
        let mut pending = PendingNotifies::default();
        for serial in 0..u32::try_from(MAX_PENDING_NOTIFY + 1).expect("small constant") {
            let evicted = pending.insert(
                NotifyKey {
                    serial,
                    sender: ":1.7".to_string(),
                },
                PendingNotify {
                    args: notify_args("app", "sum", &format!("body-{serial}"), None),
                    captured_at: Instant::now(),
                    captured_at_secs: u64::from(serial),
                },
            );
            if serial < MAX_PENDING_NOTIFY as u32 {
                assert!(evicted.is_none(), "nothing is pushed out before the cap");
            }
        }

        assert_eq!(pending.len(), MAX_PENDING_NOTIFY);
        assert!(
            pending.take(":1.7", 0).is_none(),
            "the oldest call was evicted"
        );
        assert!(pending.take(":1.7", 1).is_some());
    }

    #[test]
    fn pending_notify_flushes_a_call_its_daemon_never_answered() {
        let mut pending = PendingNotifies::default();
        let now = Instant::now();
        pending.insert(
            NotifyKey {
                serial: 7,
                sender: ":1.7".to_string(),
            },
            PendingNotify {
                args: notify_args("app", "sum", "hung", None),
                captured_at: now,
                captured_at_secs: 11,
            },
        );

        assert!(
            pending.flush_stale(now, PENDING_TIMEOUT).is_empty(),
            "a call still inside the timeout waits for its reply"
        );

        let flushed = pending.flush_stale(now + PENDING_TIMEOUT, PENDING_TIMEOUT);
        assert_eq!(flushed.len(), 1);
        assert_eq!(flushed[0].0.serial, 7);
        assert_eq!(flushed[0].1.captured_at_secs, 11);
        assert_eq!(pending.len(), 0);
    }
}
