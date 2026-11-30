use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
#[cfg(target_os = "windows")]
use std::io::{Read, Write};
#[cfg(target_os = "windows")]
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static NEXT_NOTIF_ID: AtomicU64 = AtomicU64::new(1);

/// Maximum number of historical notifications to keep in memory.
const MAX_NOTIFICATIONS: usize = 50;
/// Windows history stays deliberately small; the notch shows the latest four.
const MAX_NATIVE_NOTIFICATIONS: usize = 4;
/// Keep dismissal tombstones longer than the bounded OS snapshot so visible
/// rows cannot reappear after a local clear/dismiss.
const MAX_DISMISSED_NATIVE_KEYS: usize = 64;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotificationLevel {
    #[default]
    Info,
    Success,
    Warning,
    Action,
}

impl NotificationLevel {
    pub fn badge_color(self) -> [f32; 4] {
        match self {
            Self::Info => [0.22, 0.74, 0.97, 1.0],    // Cyan
            Self::Success => [0.13, 0.85, 0.53, 1.0], // Emerald
            Self::Warning => [1.00, 0.65, 0.00, 1.0], // Amber
            Self::Action => [0.66, 0.33, 0.97, 1.0],  // Violet
        }
    }

    /// Map the freedesktop urgency hint (`0` low, `1` normal, `2` critical)
    /// onto a level. Anything but critical stays informational, which is the
    /// mapping the Linux monitor applied inline before it forwarded events.
    pub fn from_urgency(urgency: Option<u8>) -> Self {
        match urgency {
            Some(2) => Self::Warning,
            _ => Self::Info,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Notification {
    pub id: u64,
    pub app: String,
    pub title: String,
    pub body: String,
    pub level: NotificationLevel,
    pub timestamp_secs: u64,
    pub time_str: String,
    pub read: bool,
    /// Stable source key for an OS toast. Webhook entries have no source key.
    #[serde(default)]
    pub source_key: Option<String>,
}

/// A bounded, already-sanitized snapshot row from Windows Notification Center.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeNotification {
    pub source_key: String,
    pub app: String,
    pub title: String,
    pub body: String,
    pub timestamp_secs: u64,
    pub time_str: String,
}

/// One event from a native notification server, forwarded by a platform
/// provider (the Linux D-Bus monitor today).
///
/// A snapshot feed cannot express withdrawal or replacement, so servers that
/// hand out ids are modelled as events instead: the id is the stable key and the
/// store can update or remove exactly the row the server means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NativeNotificationEvent {
    /// The server accepted a notification.
    Shown {
        /// Server-assigned id, once the `Notify` reply has been correlated.
        /// `None` when the reply never arrived; `serial` keys that row instead.
        id: Option<u32>,
        /// Serial of the originating `Notify` call, unique per session.
        serial: u64,
        /// The id the sending app asked to replace (`0` when it is new).
        replaces_id: u32,
        app: String,
        title: String,
        body: String,
        /// Freedesktop urgency hint (`0` low, `1` normal, `2` critical).
        urgency: Option<u8>,
        timestamp_secs: u64,
    },
    /// The server withdrew a notification (dismissed, expired or closed).
    Closed { id: u32, reason: u32 },
}

/// Source key for a notification the server knows by `id`.
fn native_source_key(id: u32) -> String {
    format!("dbus:{id}")
}

/// Source key for a notification whose `Notify` reply never arrived.
fn native_pending_key(serial: u64) -> String {
    format!("dbus:serial:{serial}")
}

#[derive(Debug, Clone)]
pub struct ToastAlert {
    pub notification: Notification,
    pub duration: f32,
    pub remaining: f32,
}

#[derive(Debug, Default)]
pub struct NotificationCenter {
    pub items: Vec<Notification>,
    pub active_toast: Option<ToastAlert>,
    /// Bumped by every mutation. The notch reads it once a tick to decide
    /// whether the frame on screen is still the right one, which is cheaper
    /// and more exact than diffing the list itself.
    revision: u64,
    /// Local dismissals suppress unchanged OS snapshots without deleting the
    /// notification from Windows. It is capped to keep the session bounded.
    dismissed_native_keys: VecDeque<String>,
}

static NOTIFICATION_STORE: parking_lot::RwLock<Option<Arc<RwLock<NotificationCenter>>>> =
    parking_lot::RwLock::new(None);

pub fn global_store() -> Arc<RwLock<NotificationCenter>> {
    let read = NOTIFICATION_STORE.read();
    if let Some(store) = read.as_ref() {
        return Arc::clone(store);
    }
    drop(read);
    let mut write = NOTIFICATION_STORE.write();
    if let Some(store) = write.as_ref() {
        return Arc::clone(store);
    }
    let store = Arc::new(RwLock::new(NotificationCenter::default()));
    *write = Some(Arc::clone(&store));
    store
}

fn current_time_formatted() -> (u64, String) {
    let now = SystemTime::now();
    let epoch = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();

    let mins_today = super::calendar::now_local().rem_euclid(1440);
    let hour24 = mins_today / 60;
    let minute = mins_today % 60;
    let hour = if hour24 == 0 {
        12
    } else if hour24 > 12 {
        hour24 - 12
    } else {
        hour24
    };
    let ampm = if hour24 >= 12 { "PM" } else { "AM" };
    let local = format!("{:02}:{:02} {}", hour, minute, ampm);

    (epoch, local)
}

impl NotificationCenter {
    /// Monotonic counter over every change to the centre. Equal revisions
    /// mean the notch would draw the same notifications it drew last time.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn unread_count(&self) -> usize {
        self.items.iter().filter(|n| !n.read).count()
    }

    /// Push a new notification. Returns `true` if it passed the allowed app whitelist
    /// and generated an active toast alert.
    pub fn push(
        &mut self,
        app: &str,
        title: &str,
        body: &str,
        level: NotificationLevel,
        duration: f32,
        allowed_apps: &[String],
    ) -> bool {
        let stamp = current_time_formatted();
        self.push_with_time((app, title, body), level, duration, allowed_apps, stamp)
    }

    /// Push a new notification with an explicit `(timestamp_secs, time_str)` stamp.
    pub fn push_with_time(
        &mut self,
        (app, title, body): (&str, &str, &str),
        level: NotificationLevel,
        duration: f32,
        allowed_apps: &[String],
        (timestamp_secs, time_str): (u64, String),
    ) -> bool {
        let id = NEXT_NOTIF_ID.fetch_add(1, Ordering::SeqCst);

        let notif = Notification {
            id,
            app: app.trim().to_string(),
            title: title.trim().to_string(),
            body: body.trim().to_string(),
            level,
            timestamp_secs,
            time_str,
            read: false,
            source_key: None,
        };

        // Insert at head of history
        self.revision += 1;
        self.items.insert(0, notif.clone());
        if self.items.len() > MAX_NOTIFICATIONS {
            self.items.truncate(MAX_NOTIFICATIONS);
        }

        // Check if allowed
        let allowed =
            allowed_apps.is_empty() || allowed_apps.iter().any(|a| a.eq_ignore_ascii_case(app));

        // "Finished" from an app also ends whatever it said it was working on,
        // so an agent whose Stop hook already posts a success notification
        // needs nothing extra to clear its pod.
        if level == NotificationLevel::Success {
            stop_activity(app);
        }

        if allowed {
            let dur = if duration > 0.5 { duration } else { 4.5 };
            self.active_toast = Some(ToastAlert {
                notification: notif,
                duration: dur,
                remaining: dur,
            });
            true
        } else {
            false
        }
    }

    pub fn tick(&mut self, dt: f32) {
        if let Some(toast) = self.active_toast.as_mut() {
            toast.remaining -= dt;
            if toast.remaining <= 0.0 {
                self.active_toast = None;
                self.revision += 1;
            }
        }
    }

    pub fn dismiss_toast(&mut self) {
        self.revision += 1;
        if let Some(toast) = self.active_toast.take() {
            if let Some(item) = self
                .items
                .iter_mut()
                .find(|i| i.id == toast.notification.id)
            {
                item.read = true;
            }
        }
    }

    pub fn mark_read(&mut self, id: u64) {
        if let Some(item) = self.items.iter_mut().find(|item| item.id == id) {
            if !item.read {
                item.read = true;
                self.revision = self.revision.wrapping_add(1);
            }
        }
    }

    pub fn clear_all(&mut self) {
        let native_keys = self
            .items
            .iter()
            .filter_map(|item| item.source_key.clone())
            .collect::<Vec<_>>();
        for key in native_keys {
            self.remember_native_dismissal(&key);
        }
        self.revision += 1;
        self.items.clear();
        self.active_toast = None;
    }

    pub fn mark_all_read(&mut self) {
        self.revision += 1;
        for item in &mut self.items {
            item.read = true;
        }
    }

    pub fn dismiss_item(&mut self, id: u64) {
        self.revision += 1;
        let source_key = self
            .items
            .iter()
            .find(|item| item.id == id)
            .and_then(|item| item.source_key.clone());
        if let Some(key) = source_key {
            self.remember_native_dismissal(&key);
        }
        if let Some(toast) = &self.active_toast {
            if toast.notification.id == id {
                self.active_toast = None;
            }
        }
        self.items.retain(|i| i.id != id);
    }

    /// Merge the current Windows toast snapshot into the session history.
    /// Snapshot removals are ignored so dismissing a toast in Windows does not
    /// erase its local history row. Only genuinely new rows can create one
    /// active notch toast, so a burst of OS events stays visually quiet.
    pub fn sync_native_snapshot(
        &mut self,
        mut incoming: Vec<NativeNotification>,
        duration: f32,
        allow_toast: bool,
    ) {
        incoming.sort_by_key(|a| std::cmp::Reverse(a.timestamp_secs));
        incoming.truncate(MAX_NATIVE_NOTIFICATIONS);

        let mut newest_added = None;
        let mut changed = false;
        for native in incoming {
            if self
                .dismissed_native_keys
                .iter()
                .any(|key| key == &native.source_key)
            {
                continue;
            }

            if let Some(existing) = self
                .items
                .iter_mut()
                .find(|item| item.source_key.as_deref() == Some(native.source_key.as_str()))
            {
                if existing.app != native.app
                    || existing.title != native.title
                    || existing.body != native.body
                    || existing.timestamp_secs != native.timestamp_secs
                    || existing.time_str != native.time_str
                {
                    existing.app = native.app;
                    existing.title = native.title;
                    existing.body = native.body;
                    existing.timestamp_secs = native.timestamp_secs;
                    existing.time_str = native.time_str;
                    changed = true;
                }
                continue;
            }

            let item = Notification {
                id: NEXT_NOTIF_ID.fetch_add(1, Ordering::SeqCst),
                app: native.app,
                title: native.title,
                body: native.body,
                level: NotificationLevel::Info,
                timestamp_secs: native.timestamp_secs,
                time_str: native.time_str,
                read: false,
                source_key: Some(native.source_key),
            };
            if newest_added
                .as_ref()
                .is_none_or(|latest: &Notification| item.timestamp_secs > latest.timestamp_secs)
            {
                newest_added = Some(item.clone());
            }
            self.items.push(item);
            changed = true;
        }

        if !changed {
            return;
        }

        self.items
            .sort_by_key(|a| std::cmp::Reverse(a.timestamp_secs));
        let mut native_kept = 0;
        self.items.retain(|item| {
            if item.source_key.is_some() {
                native_kept += 1;
                native_kept <= MAX_NATIVE_NOTIFICATIONS
            } else {
                true
            }
        });
        self.items.truncate(MAX_NOTIFICATIONS);
        self.revision = self.revision.wrapping_add(1);

        if allow_toast {
            if let Some(notification) = newest_added {
                let dur = if duration > 0.5 { duration } else { 4.5 };
                self.active_toast = Some(ToastAlert {
                    notification,
                    duration: dur,
                    remaining: dur,
                });
            }
        }
    }

    /// Apply one event from a native notification server.
    ///
    /// Rows are keyed `dbus:<server id>`, so a notification that replaces an
    /// earlier one updates that row instead of appending a duplicate, even when
    /// the server handed out a fresh id for it. Only a genuinely new row raises
    /// a toast; an in-place update must not retrigger one.
    ///
    /// Native notifications are never filtered by the webhook allow-list: that
    /// list exists to mute chatty scripts, not the user's own apps.
    pub fn apply_native_event(&mut self, event: NativeNotificationEvent, duration: f32) -> bool {
        match event {
            NativeNotificationEvent::Closed { id, .. } => self.close_native(id),
            NativeNotificationEvent::Shown {
                id,
                serial,
                replaces_id,
                app,
                title,
                body,
                urgency,
                timestamp_secs,
            } => {
                let source_key = match id {
                    Some(server_id) => native_source_key(server_id),
                    None => native_pending_key(serial),
                };
                // A dismissal is authoritative locally: the row must not come
                // back, not even through a replace.
                let replaced = (replaces_id != 0).then(|| native_source_key(replaces_id));
                if self.native_dismissed(&source_key)
                    || replaced
                        .as_deref()
                        .is_some_and(|key| self.native_dismissed(key))
                {
                    return false;
                }

                let (now_secs, time_str) = current_time_formatted();
                let timestamp_secs = if timestamp_secs == 0 {
                    now_secs
                } else {
                    timestamp_secs
                };
                let level = NotificationLevel::from_urgency(urgency);

                let existing = self.items.iter().position(|item| {
                    let Some(item_key) = item.source_key.as_deref() else {
                        return false;
                    };
                    item_key == source_key || replaced.as_deref() == Some(item_key)
                });

                if let Some(index) = existing {
                    let item = &mut self.items[index];
                    item.app = app.trim().to_string();
                    item.title = title.trim().to_string();
                    item.body = body.trim().to_string();
                    item.level = level;
                    item.timestamp_secs = timestamp_secs;
                    item.time_str = time_str;
                    // Re-key onto the id the server assigned this time, so the
                    // later close event matches.
                    item.source_key = Some(source_key);
                    self.items
                        .sort_by_key(|a| std::cmp::Reverse(a.timestamp_secs));
                    self.revision = self.revision.wrapping_add(1);
                    return true;
                }

                let notification = Notification {
                    id: NEXT_NOTIF_ID.fetch_add(1, Ordering::SeqCst),
                    app: app.trim().to_string(),
                    title: title.trim().to_string(),
                    body: body.trim().to_string(),
                    level,
                    timestamp_secs,
                    time_str,
                    read: false,
                    source_key: Some(source_key),
                };
                self.items.insert(0, notification.clone());
                self.trim_native_rows();
                self.revision = self.revision.wrapping_add(1);

                let dur = if duration > 0.5 { duration } else { 4.5 };
                self.active_toast = Some(ToastAlert {
                    notification,
                    duration: dur,
                    remaining: dur,
                });
                true
            }
        }
    }

    /// Drop the row the notification server withdrew. Unknown ids are a no-op:
    /// the user may have cleared or dismissed the row before the server's own
    /// close event arrived, and servers report their own expiries too.
    pub fn close_native(&mut self, id: u32) -> bool {
        let key = native_source_key(id);
        let Some(index) = self
            .items
            .iter()
            .position(|item| item.source_key.as_deref() == Some(key.as_str()))
        else {
            return false;
        };
        let removed = self.items.remove(index);
        if self
            .active_toast
            .as_ref()
            .is_some_and(|toast| toast.notification.id == removed.id)
        {
            self.active_toast = None;
        }
        self.revision = self.revision.wrapping_add(1);
        true
    }

    fn native_dismissed(&self, key: &str) -> bool {
        self.dismissed_native_keys.iter().any(|seen| seen == key)
    }

    /// Keep at most [`MAX_NATIVE_NOTIFICATIONS`] native rows. The list is newest
    /// first, so the first `MAX_NATIVE_NOTIFICATIONS` keyed rows are the keepers.
    fn trim_native_rows(&mut self) {
        let mut kept = 0usize;
        self.items.retain(|item| {
            if item.source_key.is_none() {
                return true;
            }
            kept += 1;
            kept <= MAX_NATIVE_NOTIFICATIONS
        });
        self.items.truncate(MAX_NOTIFICATIONS);
    }

    fn remember_native_dismissal(&mut self, key: &str) {
        if self.dismissed_native_keys.iter().any(|seen| seen == key) {
            return;
        }
        self.dismissed_native_keys.push_back(key.to_owned());
        while self.dismissed_native_keys.len() > MAX_DISMISSED_NATIVE_KEYS {
            self.dismissed_native_keys.pop_front();
        }
    }
}

#[cfg(test)]
mod native_history_tests {
    use super::{NativeNotification, NotificationCenter};

    fn native(key: &str, timestamp: u64, title: &str) -> NativeNotification {
        NativeNotification {
            source_key: key.to_owned(),
            app: "Messages".to_owned(),
            title: title.to_owned(),
            body: "Preview".to_owned(),
            timestamp_secs: timestamp,
            time_str: "10:30 AM".to_owned(),
        }
    }

    #[test]
    fn native_snapshot_seeds_silently_and_keeps_only_four_latest() {
        let mut center = NotificationCenter::default();
        center.sync_native_snapshot(
            (1..=5)
                .map(|n| native(&format!("app:{n}"), n, &format!("item {n}")))
                .collect(),
            4.5,
            false,
        );

        assert_eq!(center.items.len(), 4);
        assert_eq!(center.items[0].title, "item 5");
        assert_eq!(center.items[3].title, "item 2");
        assert!(center.active_toast.is_none());
    }

    #[test]
    fn native_notifications_are_not_filtered_by_webhook_app_rules() {
        let mut center = NotificationCenter::default();
        center.sync_native_snapshot(
            vec![native("unlisted-app:1", 1, "from any app")],
            4.5,
            false,
        );

        assert_eq!(center.items.len(), 1);
        assert_eq!(center.items[0].app, "Messages");
    }

    #[test]
    fn repeated_snapshot_updates_in_place_and_new_event_toasts_once() {
        let mut center = NotificationCenter::default();
        center.sync_native_snapshot(vec![native("app:7", 7, "old")], 4.5, false);
        let original_id = center.items[0].id;

        center.sync_native_snapshot(vec![native("app:7", 8, "updated")], 4.5, true);
        assert_eq!(center.items.len(), 1);
        assert_eq!(center.items[0].id, original_id);
        assert_eq!(center.items[0].title, "updated");
        assert!(
            center.active_toast.is_none(),
            "updates should not create a duplicate toast"
        );

        center.sync_native_snapshot(vec![native("app:8", 9, "new")], 4.5, true);
        assert_eq!(center.items[0].title, "new");
        assert_eq!(
            center.active_toast.as_ref().unwrap().notification.title,
            "new"
        );
    }

    #[test]
    fn operating_system_removal_keeps_local_history_and_dismissal_suppresses_resurrection() {
        let mut center = NotificationCenter::default();
        center.sync_native_snapshot(vec![native("app:1", 1, "kept")], 4.5, false);
        let id = center.items[0].id;

        center.sync_native_snapshot(Vec::new(), 4.5, false);
        assert_eq!(center.items[0].id, id);

        center.dismiss_item(id);
        center.sync_native_snapshot(vec![native("app:1", 1, "kept")], 4.5, false);
        assert!(center.items.is_empty());
    }

    #[test]
    fn clear_all_suppresses_all_current_native_rows_but_not_future_rows() {
        let mut center = NotificationCenter::default();
        center.sync_native_snapshot(
            vec![native("app:1", 1, "one"), native("app:2", 2, "two")],
            4.5,
            false,
        );
        center.clear_all();
        center.sync_native_snapshot(
            vec![native("app:1", 1, "one"), native("app:2", 2, "two")],
            4.5,
            false,
        );
        assert!(center.items.is_empty());

        center.sync_native_snapshot(vec![native("app:3", 3, "future")], 4.5, false);
        assert_eq!(center.items[0].title, "future");
    }
}

#[cfg(test)]
mod native_event_tests {
    use super::{NativeNotificationEvent, NotificationCenter, NotificationLevel};

    fn shown_with(
        id: Option<u32>,
        serial: u64,
        replaces_id: u32,
        body: &str,
        urgency: Option<u8>,
    ) -> NativeNotificationEvent {
        NativeNotificationEvent::Shown {
            id,
            serial,
            replaces_id,
            app: "Signal".to_owned(),
            title: "New message".to_owned(),
            body: body.to_owned(),
            urgency,
            timestamp_secs: 1_700_000_000,
        }
    }

    fn shown(
        id: Option<u32>,
        serial: u64,
        replaces_id: u32,
        body: &str,
    ) -> NativeNotificationEvent {
        shown_with(id, serial, replaces_id, body, None)
    }

    fn closed(id: u32) -> NativeNotificationEvent {
        NativeNotificationEvent::Closed { id, reason: 2 }
    }

    #[test]
    fn first_shown_creates_one_row_and_raises_a_toast() {
        let mut center = NotificationCenter::default();

        assert!(center.apply_native_event(shown(Some(41), 7, 0, "Hey"), 4.5));

        assert_eq!(center.items.len(), 1);
        assert_eq!(center.items[0].app, "Signal");
        assert_eq!(center.items[0].title, "New message");
        assert_eq!(center.items[0].body, "Hey");
        assert_eq!(center.items[0].source_key.as_deref(), Some("dbus:41"));
        assert_eq!(
            center
                .active_toast
                .as_ref()
                .map(|toast| toast.notification.body.as_str()),
            Some("Hey")
        );
    }

    #[test]
    fn replaces_id_updates_the_row_in_place_and_never_retriggers_a_toast() {
        let mut center = NotificationCenter::default();
        center.apply_native_event(shown(Some(41), 7, 0, "Sending"), 4.5);
        let row_id = center.items[0].id;
        let revision = center.revision();
        center.dismiss_toast();

        assert!(center.apply_native_event(shown(Some(42), 8, 41, "Sent"), 4.5));

        assert_eq!(center.items.len(), 1, "a replace must not append a row");
        assert_eq!(center.items[0].id, row_id);
        assert_eq!(center.items[0].body, "Sent");
        assert_eq!(
            center.items[0].source_key.as_deref(),
            Some("dbus:42"),
            "the row is re-keyed onto the id the server just assigned"
        );
        assert!(center.items[0].read, "an update keeps the read flag");
        assert!(
            center.active_toast.is_none(),
            "an update must not retrigger a toast"
        );
        assert!(center.revision() > revision);

        // The superseded id is gone, so a stale close for it is a no-op.
        assert!(!center.apply_native_event(closed(41), 4.5));
        assert_eq!(center.items.len(), 1);
    }

    #[test]
    fn repeated_shown_for_the_same_id_updates_in_place() {
        let mut center = NotificationCenter::default();
        center.apply_native_event(shown(Some(41), 7, 0, "one"), 4.5);
        center.dismiss_toast();

        center.apply_native_event(shown(Some(41), 11, 0, "two"), 4.5);

        assert_eq!(center.items.len(), 1);
        assert_eq!(center.items[0].body, "two");
        assert!(
            center.active_toast.is_none(),
            "still the same notification, so no new toast"
        );
    }

    #[test]
    fn closed_removes_the_row_and_its_toast() {
        let mut center = NotificationCenter::default();
        center.apply_native_event(shown(Some(41), 7, 0, "Hey"), 4.5);

        assert!(center.apply_native_event(closed(41), 4.5));

        assert!(center.items.is_empty());
        assert!(center.active_toast.is_none());
    }

    #[test]
    fn closed_unknown_id_is_a_no_op() {
        let mut center = NotificationCenter::default();
        center.apply_native_event(shown(Some(41), 7, 0, "Hey"), 4.5);
        let revision = center.revision();

        assert!(!center.apply_native_event(closed(99), 4.5));

        assert_eq!(center.items.len(), 1);
        assert_eq!(
            center.revision(),
            revision,
            "a no-op must not bump anything"
        );
    }

    #[test]
    fn shown_without_a_server_id_is_keyed_by_serial() {
        let mut center = NotificationCenter::default();

        assert!(center.apply_native_event(shown(None, 9, 0, "unresolved"), 4.5));

        assert_eq!(center.items.len(), 1);
        assert_eq!(center.items[0].source_key.as_deref(), Some("dbus:serial:9"));
        assert!(
            !center.apply_native_event(closed(9), 4.5),
            "a missing id means the row cannot be closed by id"
        );
        assert_eq!(center.items.len(), 1);
    }

    #[test]
    fn urgency_hint_maps_to_a_level() {
        assert_eq!(
            NotificationLevel::from_urgency(None),
            NotificationLevel::Info,
            "no hint is informational"
        );
        assert_eq!(
            NotificationLevel::from_urgency(Some(1)),
            NotificationLevel::Info
        );
        assert_eq!(
            NotificationLevel::from_urgency(Some(2)),
            NotificationLevel::Warning
        );

        let mut center = NotificationCenter::default();
        center.apply_native_event(shown_with(Some(5), 1, 0, "Alarm", Some(2)), 4.5);
        assert_eq!(center.items[0].level, NotificationLevel::Warning);
    }

    #[test]
    fn native_rows_stay_capped_newest_first() {
        let mut center = NotificationCenter::default();
        for n in 1..=6 {
            let mut event = shown(Some(n), u64::from(n), 0, &format!("item {n}"));
            if let NativeNotificationEvent::Shown { timestamp_secs, .. } = &mut event {
                *timestamp_secs = u64::from(n);
            }
            center.apply_native_event(event, 4.5);
        }

        assert_eq!(center.items.len(), 4);
        assert_eq!(center.items[0].body, "item 6");
        assert_eq!(center.items[3].body, "item 3");
    }

    #[test]
    fn dismissed_native_row_is_not_resurrected_by_a_later_shown() {
        let mut center = NotificationCenter::default();
        center.apply_native_event(shown(Some(41), 7, 0, "Hey"), 4.5);
        let id = center.items[0].id;
        center.dismiss_item(id);

        assert!(!center.apply_native_event(shown(Some(41), 12, 0, "Hey again"), 4.5));
        assert!(center.items.is_empty());

        // The tombstone is per id, so a different notification still lands.
        assert!(center.apply_native_event(shown(Some(42), 13, 0, "new"), 4.5));
        assert_eq!(center.items.len(), 1);
    }
}

/// JSON payload received over the local HTTP Webhook endpoint.
#[derive(Debug, Deserialize)]
pub struct WebhookPayload {
    pub app: Option<String>,
    pub title: Option<String>,
    pub body: Option<String>,
    pub message: Option<String>,
    pub level: Option<NotificationLevel>,
    pub duration: Option<f32>,
}

/// Latest known Claude Code usage snapshot, reported by the `statusLine` hook.
#[derive(Debug, Clone, Default)]
pub struct UsageSnapshot {
    pub context_used_pct: Option<f32>,
    pub cost_usd: Option<f64>,
    pub rate_5h_pct: Option<f32>,
    pub rate_5h_resets_at: Option<String>,
    pub rate_7d_pct: Option<f32>,
    pub rate_7d_resets_at: Option<String>,
    /// When this snapshot was last updated, so a stale slide can say so.
    pub updated_at_secs: u64,
}

/// JSON payload received over the local `/usage` Webhook endpoint.
#[derive(Debug, Deserialize)]
pub struct UsagePayload {
    #[serde(default)]
    pub provider: Option<String>,
    pub context_used_pct: Option<f32>,
    pub cost_usd: Option<f64>,
    pub rate_5h_pct: Option<f32>,
    pub rate_5h_resets_at: Option<String>,
    pub rate_7d_pct: Option<f32>,
    pub rate_7d_resets_at: Option<String>,
}

pub use super::usage::{
    apply_codexbar_poll_result, localized_window_label, mark_codexbar_poll_failed,
    parse_codexbar_json, provider_usage_revision, provider_usage_store, update_provider_from_hook,
    visible_providers, ProviderUsage, RateWindow, UsageStore,
};

// ---------------------------------------------------------------------------
// Activities: long-running work an agent or script reports over `/activity`
// ---------------------------------------------------------------------------

/// Longest an activity is believed without hearing "stop". A crashed agent
/// or a lost request must not leave a pod counting up forever.
const ACTIVITY_TIMEOUT: Duration = Duration::from_secs(60 * 60);

/// At most this many activities are tracked; the oldest go first.
const MAX_ACTIVITIES: usize = 4;

/// Work in progress, as reported by an agent or script.
#[derive(Debug, Clone)]
pub struct Activity {
    pub app: String,
    started: Instant,
}

impl Activity {
    pub fn elapsed_secs(&self) -> u64 {
        self.started.elapsed().as_secs()
    }

    fn expired(&self) -> bool {
        self.started.elapsed() >= ACTIVITY_TIMEOUT
    }
}

static ACTIVITIES: parking_lot::RwLock<Vec<Activity>> = parking_lot::RwLock::new(Vec::new());
static ACTIVITY_REVISION: AtomicU64 = AtomicU64::new(0);

/// Bumped whenever an activity starts or stops.
pub fn activity_revision() -> u64 {
    ACTIVITY_REVISION.load(Ordering::Acquire)
}

/// The most recently started activity that is still live, if any.
pub fn current_activity() -> Option<Activity> {
    ACTIVITIES
        .read()
        .iter()
        .rev()
        .find(|a| !a.expired())
        .cloned()
}

/// Seconds since the most recent live activity started, without cloning it —
/// cheap enough for the per-tick frame key.
pub fn current_elapsed_secs() -> Option<u64> {
    ACTIVITIES
        .read()
        .iter()
        .rev()
        .find(|a| !a.expired())
        .map(Activity::elapsed_secs)
}

/// Whether anything is in progress. A read lock and a scan of at most
/// [`MAX_ACTIVITIES`] entries; no allocation.
pub fn has_activity() -> bool {
    ACTIVITIES.read().iter().any(|a| !a.expired())
}

pub fn start_activity(app: &str) {
    let mut list = ACTIVITIES.write();
    // One activity per app: restarting it restarts its clock.
    list.retain(|a| !a.app.eq_ignore_ascii_case(app) && !a.expired());
    list.push(Activity {
        app: app.trim().to_string(),
        started: Instant::now(),
    });
    if list.len() > MAX_ACTIVITIES {
        let excess = list.len() - MAX_ACTIVITIES;
        list.drain(..excess);
    }
    ACTIVITY_REVISION.fetch_add(1, Ordering::AcqRel);
}

pub fn stop_activity(app: &str) {
    let mut list = ACTIVITIES.write();
    let before = list.len();
    list.retain(|a| !a.app.eq_ignore_ascii_case(app));
    if list.len() != before {
        ACTIVITY_REVISION.fetch_add(1, Ordering::AcqRel);
    }
}

/// JSON payload received over the local `/activity` Webhook endpoint.
/// Unknown fields are ignored, so callers may send extra context.
#[derive(Debug, Deserialize)]
pub struct ActivityPayload {
    pub app: Option<String>,
    /// `"start"` or `"stop"`.
    pub state: String,
}

/// Windows-only legacy local HTTP webhook listener.
///
/// Linux uses the authenticated `venu-platform-linux::webhook::WebhookServer`
/// (Bearer/`X-Venu-Token` required on TCP), so none of the unauthenticated
/// CORS-`*` TCP handling below is compiled there.
#[cfg(target_os = "windows")]
fn handle_webhook_client(
    mut stream: TcpStream,
    store: Arc<RwLock<NotificationCenter>>,
    allowed_apps: Arc<parking_lot::RwLock<Vec<String>>>,
) {
    let mut buffer = [0u8; 8192];
    let n = match stream.read(&mut buffer) {
        Ok(n) if n > 0 => n,
        _ => return,
    };

    let req_str = String::from_utf8_lossy(&buffer[..n]);
    let mut lines = req_str.lines();
    let first_line = lines.next().unwrap_or("");
    let path = first_line.split_whitespace().nth(1).unwrap_or("/");

    // Support CORS Preflight
    if first_line.starts_with("OPTIONS") {
        let resp = "HTTP/1.1 204 No Content\r\n\
                    Access-Control-Allow-Origin: *\r\n\
                    Access-Control-Allow-Methods: POST, GET, OPTIONS\r\n\
                    Access-Control-Allow-Headers: Content-Type\r\n\
                    Content-Length: 0\r\n\r\n";
        let _ = stream.write_all(resp.as_bytes());
        return;
    }

    if first_line.starts_with("GET") {
        let body = r#"{"status":"running","service":"Venu Dynamic Notch"}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\n\
             Access-Control-Allow-Origin: *\r\n\
             Content-Type: application/json\r\n\
             Content-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(resp.as_bytes());
        return;
    }

    if first_line.starts_with("POST") {
        // Find double newline marking the start of HTTP body
        if let Some(pos) = req_str.find("\r\n\r\n").or_else(|| req_str.find("\n\n")) {
            let header_offset = if req_str.contains("\r\n\r\n") { 4 } else { 2 };
            let body_str = &req_str[pos + header_offset..];

            if path == "/activity" {
                if let Ok(payload) = serde_json::from_str::<ActivityPayload>(body_str.trim()) {
                    let app = payload.app.unwrap_or_else(|| "System".to_string());
                    let allowed = {
                        let list = allowed_apps.read();
                        list.is_empty() || list.iter().any(|a| a.eq_ignore_ascii_case(&app))
                    };
                    let known = match payload.state.trim().to_ascii_lowercase().as_str() {
                        "start" | "running" => {
                            if allowed {
                                start_activity(&app);
                            }
                            true
                        }
                        "stop" | "done" | "idle" => {
                            stop_activity(&app);
                            true
                        }
                        _ => false,
                    };
                    if known {
                        let resp_body = format!(r#"{{"status":"ok","tracked":{allowed}}}"#);
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\n\
                             Access-Control-Allow-Origin: *\r\n\
                             Content-Type: application/json\r\n\
                             Content-Length: {}\r\n\r\n{}",
                            resp_body.len(),
                            resp_body
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        return;
                    }
                }
            } else if path == "/usage" {
                if let Ok(payload) = serde_json::from_str::<UsagePayload>(body_str.trim()) {
                    let epoch = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs();
                    let snapshot = UsageSnapshot {
                        context_used_pct: payload.context_used_pct,
                        cost_usd: payload.cost_usd,
                        rate_5h_pct: payload.rate_5h_pct,
                        rate_5h_resets_at: payload.rate_5h_resets_at,
                        rate_7d_pct: payload.rate_7d_pct,
                        rate_7d_resets_at: payload.rate_7d_resets_at,
                        updated_at_secs: epoch,
                    };
                    update_provider_from_hook(
                        payload.provider.as_deref().unwrap_or("claude"),
                        snapshot,
                    );

                    let resp_body = r#"{"status":"ok","delivered":true}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\n\
                         Access-Control-Allow-Origin: *\r\n\
                         Content-Type: application/json\r\n\
                         Content-Length: {}\r\n\r\n{}",
                        resp_body.len(),
                        resp_body
                    );
                    let _ = stream.write_all(resp.as_bytes());
                    return;
                }
            } else if let Ok(payload) = serde_json::from_str::<WebhookPayload>(body_str.trim()) {
                let app = payload.app.unwrap_or_else(|| "System".to_string());
                let title = payload.title.unwrap_or_else(|| "Alert".to_string());
                let body = payload
                    .body
                    .or(payload.message)
                    .unwrap_or_else(|| "".to_string());
                let level = payload.level.unwrap_or_default();
                let duration = payload.duration.unwrap_or(4.5);

                let allowed = allowed_apps.read().clone();
                store
                    .write()
                    .push(&app, &title, &body, level, duration, &allowed);

                let resp_body = r#"{"status":"ok","delivered":true}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\n\
                     Access-Control-Allow-Origin: *\r\n\
                     Content-Type: application/json\r\n\
                     Content-Length: {}\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                let _ = stream.write_all(resp.as_bytes());
                return;
            }
        }
    }

    let err_body = r#"{"status":"error","message":"Invalid request"}"#;
    let resp = format!(
        "HTTP/1.1 400 Bad Request\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\r\n{}",
        err_body.len(),
        err_body
    );
    let _ = stream.write_all(resp.as_bytes());
}

#[cfg(target_os = "windows")]
static SERVER_ALLOWED_APPS: parking_lot::RwLock<Option<Arc<parking_lot::RwLock<Vec<String>>>>> =
    parking_lot::RwLock::new(None);

#[cfg(target_os = "windows")]
pub fn update_server_allowed_apps(apps: Vec<String>) {
    let read = SERVER_ALLOWED_APPS.read();
    if let Some(arc) = read.as_ref() {
        *arc.write() = apps;
    }
}

/// Spawn the zero-overhead local Webhook TCP server on a background thread.
#[cfg(target_os = "windows")]
pub fn start_webhook_server(port: u16, initial_allowed: Vec<String>) {
    let allowed_arc = Arc::new(parking_lot::RwLock::new(initial_allowed));
    *SERVER_ALLOWED_APPS.write() = Some(Arc::clone(&allowed_arc));

    let addr = format!("127.0.0.1:{}", port);
    let listener = match TcpListener::bind(&addr) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("[notch-webhook] could not bind to {}: {:?}", addr, e);
            return;
        }
    };

    let store = global_store();
    std::thread::Builder::new()
        .name("notch-webhook".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let store_clone = Arc::clone(&store);
                let allowed_clone = Arc::clone(&allowed_arc);
                handle_webhook_client(stream, store_clone, allowed_clone);
            }
        })
        .ok();
}
