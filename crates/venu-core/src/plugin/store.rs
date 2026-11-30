//! The registry of installed plugins and the small amount of state Venu keeps
//! about each one: what it last said, when, and how badly it has been failing.
//!
//! Deliberately clock-agnostic: every method that cares about time takes the
//! current [`Instant`] instead of reading the clock, so polling schedules and
//! backoff can be tested exactly.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::manifest::{PluginCapability, PluginId, PluginManifest, PluginMode};
use super::protocol::PluginResponse;

/// How long a failing plugin waits before the next attempt, indexed by
/// consecutive failures and capped at the last entry.
pub const BACKOFF_SECS: [u64; 4] = [5, 15, 60, 300];

/// The delay before retrying a plugin that has just failed `failures` times in
/// a row (`failures` of 0 means it has not failed, so there is nothing to
/// wait for).
pub fn backoff_secs(failures: u32) -> u64 {
    let index = failures.saturating_sub(1) as usize;
    BACKOFF_SECS[index.min(BACKOFF_SECS.len() - 1)]
}

/// One installed plugin.
#[derive(Debug, Clone)]
pub struct PluginRecord {
    /// What the plugin's `plugin.json` said.
    pub manifest: PluginManifest,
    /// The plugin's own directory.
    pub root_dir: PathBuf,
    /// `root_dir` joined with the manifest's `entry`, resolved once so the
    /// runner never has to trust a string again.
    pub entry_path: PathBuf,
    /// Whether the user has it switched on. Discovery never overrides this.
    pub enabled: bool,
    /// The last good reply. Kept through failures so the notch can go on
    /// showing stale-but-real data instead of an empty face.
    pub snapshot: Option<PluginResponse>,
    /// When `snapshot` arrived.
    pub last_updated: Option<Instant>,
    /// Failures since the last good reply.
    pub consecutive_failures: u32,
    /// No attempt before this instant.
    pub next_retry_after: Option<Instant>,
    /// The most recent failure, for the settings window's plugin list.
    pub last_error: Option<String>,
}

impl PluginRecord {
    /// A fresh, enabled record for `manifest` living in `root_dir`.
    pub fn new(manifest: PluginManifest, root_dir: impl Into<PathBuf>) -> Self {
        let root_dir = root_dir.into();
        let entry_path = root_dir.join(&manifest.entry);
        Self {
            manifest,
            root_dir,
            entry_path,
            enabled: true,
            snapshot: None,
            last_updated: None,
            consecutive_failures: 0,
            next_retry_after: None,
            last_error: None,
        }
    }

    pub fn id(&self) -> &PluginId {
        &self.manifest.id
    }

    pub fn supports(&self, capability: PluginCapability) -> bool {
        self.manifest.supports(capability)
    }

    /// Whether a poll is wanted at `now`: switched on, in `Poll` mode, past
    /// its own interval, and not waiting out a backoff.
    pub fn due_for_poll(&self, now: Instant) -> bool {
        if !self.enabled || self.manifest.mode != PluginMode::Poll {
            return false;
        }
        if self.next_retry_after.is_some_and(|retry| now < retry) {
            return false;
        }
        match self.last_updated {
            None => true,
            Some(at) => now.saturating_duration_since(at).as_secs() >= self.manifest.interval_secs,
        }
    }

    /// Whether this plugin is contributing a resting-pill face right now.
    pub fn is_active_slide(&self) -> bool {
        self.enabled
            && self.supports(PluginCapability::Slide)
            && self
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.pill.is_some())
    }

    /// Whether this plugin is contributing a pod right now.
    pub fn is_active_pod(&self) -> bool {
        self.enabled
            && self.supports(PluginCapability::Pod)
            && self
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.pod.is_some())
    }
}

/// Every installed plugin, in discovery order.
#[derive(Debug, Clone, Default)]
pub struct PluginStore {
    records: Vec<PluginRecord>,
    /// Moves on every change the notch draws from: a fresh reply, a failure, a
    /// plugin switched on or off, a rescan.
    ///
    /// The store lives behind an `RwLock` shared with the plugin worker, and a
    /// frame loop cannot afford to walk every record to notice that one
    /// background poll landed. Comparing this counter is a single read under
    /// the same lock, with nothing to allocate and nothing to compare.
    revision: u64,
}

impl PluginStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// A monotonic counter of everything that changed what the notch draws.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Note a change worth repainting for. Wrapping is deliberate: a counter
    /// two-to-the-sixty-four polls in is not a case worth a panic.
    fn touch(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Add a plugin. Refuses a second record with the same id, so a duplicate
    /// directory can never shadow a working plugin.
    pub fn register(&mut self, record: PluginRecord) -> Result<(), String> {
        let id = record.manifest.id.clone();
        if self.get(&id).is_some() {
            return Err(format!("plugin `{id}` is already registered"));
        }
        self.records.push(record);
        self.touch();
        Ok(())
    }

    /// Forget a plugin. Returns whether it was there.
    pub fn unregister(&mut self, id: &PluginId) -> bool {
        let before = self.records.len();
        self.records.retain(|record| record.id() != id);
        let removed = self.records.len() != before;
        if removed {
            self.touch();
        }
        removed
    }

    /// Replace the registry with the result of a fresh scan of the plugins
    /// folder.
    ///
    /// The manifest, directory and entry point come from the scan; everything
    /// Venu learned at runtime — whether the user switched it on, the last
    /// snapshot, the failure count and its backoff — carries over for ids that
    /// are still present. Plugins that vanished are dropped.
    pub fn replace_discovered(&mut self, discovered: Vec<PluginRecord>) {
        let mut next = Vec::with_capacity(discovered.len());
        for mut record in discovered {
            if let Some(existing) = self.get(&record.manifest.id) {
                record.enabled = existing.enabled;
                record.snapshot = existing.snapshot.clone();
                record.last_updated = existing.last_updated;
                record.consecutive_failures = existing.consecutive_failures;
                record.next_retry_after = existing.next_retry_after;
                record.last_error = existing.last_error.clone();
            }
            next.push(record);
        }
        self.records = next;
        // A rescan is rare (a file changed on disk, a config edit) and it can
        // move a manifest, so the whole set counts as one change.
        self.touch();
    }

    pub fn list(&self) -> &[PluginRecord] {
        &self.records
    }

    pub fn get(&self, id: &PluginId) -> Option<&PluginRecord> {
        self.records.iter().find(|record| record.id() == id)
    }

    pub fn get_mut(&mut self, id: &PluginId) -> Option<&mut PluginRecord> {
        self.records.iter_mut().find(|record| record.id() == id)
    }

    /// Switch a plugin on or off. Returns whether the plugin exists.
    pub fn set_enabled(&mut self, id: &PluginId, enabled: bool) -> bool {
        match self.get_mut(id) {
            Some(record) => {
                if record.enabled != enabled {
                    record.enabled = enabled;
                    self.touch();
                }
                true
            }
            None => false,
        }
    }

    /// Record a good reply: it becomes the snapshot, and the failure state is
    /// cleared so the next poll runs on the plugin's own interval again.
    pub fn update_snapshot(
        &mut self,
        id: &PluginId,
        response: PluginResponse,
        now: Instant,
    ) -> bool {
        match self.get_mut(id) {
            Some(record) => {
                record.snapshot = Some(response);
                record.last_updated = Some(now);
                record.consecutive_failures = 0;
                record.next_retry_after = None;
                record.last_error = None;
                self.touch();
                true
            }
            None => false,
        }
    }

    /// Record a failed run: keep the last good snapshot, count the failure and
    /// push the next attempt out by the backoff for that count.
    pub fn record_error(
        &mut self,
        id: &PluginId,
        message: impl Into<String>,
        now: Instant,
    ) -> bool {
        let Some(record) = self.get_mut(id) else {
            return false;
        };
        record.consecutive_failures = record.consecutive_failures.saturating_add(1);
        record.last_error = Some(message.into());
        let delay = Duration::from_secs(backoff_secs(record.consecutive_failures));
        record.next_retry_after = now.checked_add(delay);
        self.touch();
        true
    }

    /// Ids that should be polled at `now`, in registry order.
    pub fn due_for_poll(&self, now: Instant) -> Vec<PluginId> {
        self.records
            .iter()
            .filter(|record| record.due_for_poll(now))
            .map(|record| record.manifest.id.clone())
            .collect()
    }

    /// Plugins contributing a resting-pill face right now.
    pub fn active_slide_plugins(&self) -> Vec<&PluginRecord> {
        self.records
            .iter()
            .filter(|record| record.is_active_slide())
            .collect()
    }

    /// Plugins contributing a pod right now.
    pub fn active_pod_plugins(&self) -> Vec<&PluginRecord> {
        self.records
            .iter()
            .filter(|record| record.is_active_pod())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::manifest::{LocalizedText, API_VERSION};
    use crate::plugin::protocol::{PluginPill, PluginPod};

    fn manifest(id: &str, mode: PluginMode, capabilities: &[PluginCapability]) -> PluginManifest {
        PluginManifest {
            api_version: API_VERSION,
            id: PluginId::parse(id).unwrap(),
            name: LocalizedText::plain(id),
            version: "1.0.0".to_string(),
            description: None,
            icon: None,
            entry: "run.sh".to_string(),
            mode,
            interval_secs: 60,
            timeout_ms: 3000,
            capabilities: capabilities.to_vec(),
            preferred_width: None,
            preferred_height: None,
            settings_schema: Vec::new(),
        }
    }

    fn record(id: &str, mode: PluginMode, capabilities: &[PluginCapability]) -> PluginRecord {
        PluginRecord::new(manifest(id, mode, capabilities), format!("/plugins/{id}"))
    }

    fn id(raw: &str) -> PluginId {
        PluginId::parse(raw).unwrap()
    }

    fn response_with_pill() -> PluginResponse {
        PluginResponse {
            pill: Some(PluginPill {
                icon: None,
                title: "Weather".to_string(),
                subtitle: None,
                badge: None,
                accent: None,
            }),
            ..PluginResponse::default()
        }
    }

    fn response_with_pod() -> PluginResponse {
        PluginResponse {
            pod: Some(PluginPod {
                icon: None,
                label: "Working".to_string(),
                progress: None,
                active: true,
            }),
            ..PluginResponse::default()
        }
    }

    #[test]
    fn a_record_resolves_its_entry_point_under_its_own_directory() {
        let record = record("weather", PluginMode::Poll, &[]);
        assert_eq!(record.root_dir, PathBuf::from("/plugins/weather"));
        assert_eq!(
            record.entry_path,
            PathBuf::from("/plugins/weather").join("run.sh")
        );
        assert!(record.enabled);
        assert!(record.snapshot.is_none());
        assert!(record.last_updated.is_none());
        assert_eq!(record.consecutive_failures, 0);
        assert!(record.next_retry_after.is_none());
        assert!(record.last_error.is_none());
        assert_eq!(record.id().as_str(), "weather");
    }

    #[test]
    fn registering_refuses_duplicates_and_unregistering_removes() {
        let mut store = PluginStore::new();
        assert!(store.is_empty());
        store
            .register(record("weather", PluginMode::Poll, &[]))
            .unwrap();
        store
            .register(record("music", PluginMode::Poll, &[]))
            .unwrap();
        assert_eq!(store.len(), 2);
        assert_eq!(
            store
                .list()
                .iter()
                .map(|record| record.id().as_str())
                .collect::<Vec<_>>(),
            ["weather", "music"]
        );

        assert!(store
            .register(record("weather", PluginMode::Poll, &[]))
            .is_err());
        assert_eq!(store.len(), 2);

        assert!(store.unregister(&id("weather")));
        assert!(!store.unregister(&id("weather")));
        assert_eq!(store.len(), 1);
        assert!(store.get(&id("weather")).is_none());
        assert!(store.get(&id("music")).is_some());
    }

    #[test]
    fn rescanning_keeps_runtime_state_and_drops_vanished_plugins() {
        let mut store = PluginStore::new();
        store
            .register(record("weather", PluginMode::Poll, &[]))
            .unwrap();
        store
            .register(record("music", PluginMode::Poll, &[]))
            .unwrap();
        store.set_enabled(&id("weather"), false);
        let t0 = Instant::now();
        store.update_snapshot(&id("music"), response_with_pod(), t0);
        store.record_error(&id("weather"), "boom", t0);
        let before = store.get(&id("music")).unwrap().clone();
        assert_eq!(store.get(&id("weather")).unwrap().consecutive_failures, 1);

        // The rescan finds a new plugin, keeps music, and loses weather.
        let mut rediscovered = record("music", PluginMode::Poll, &[]);
        rediscovered.manifest.version = "2.0.0".to_string();
        store.replace_discovered(vec![rediscovered, record("timer", PluginMode::Poll, &[])]);

        assert_eq!(store.len(), 2);
        assert!(store.get(&id("weather")).is_none());
        let music = store.get(&id("music")).unwrap();
        assert_eq!(
            music.manifest.version, "2.0.0",
            "the scan wins for metadata"
        );
        assert_eq!(music.last_updated, before.last_updated);
        assert_eq!(music.snapshot, before.snapshot);
        assert!(store.get(&id("timer")).unwrap().enabled);

        // A plugin switched off stays off across rescans.
        store.set_enabled(&id("music"), false);
        store.replace_discovered(vec![record("music", PluginMode::Poll, &[])]);
        assert!(!store.get(&id("music")).unwrap().enabled);
    }

    #[test]
    fn set_enabled_reports_whether_the_plugin_exists() {
        let mut store = PluginStore::new();
        store
            .register(record("weather", PluginMode::Poll, &[]))
            .unwrap();
        assert!(store.set_enabled(&id("weather"), false));
        assert!(!store.get(&id("weather")).unwrap().enabled);
        assert!(!store.set_enabled(&id("nope"), true));
    }

    #[test]
    fn a_snapshot_clears_the_failure_state() {
        let mut store = PluginStore::new();
        store
            .register(record("weather", PluginMode::Poll, &[]))
            .unwrap();
        let t0 = Instant::now();
        assert!(store.record_error(&id("weather"), "first", t0));
        assert_eq!(store.get(&id("weather")).unwrap().consecutive_failures, 1);
        assert!(store.get(&id("weather")).unwrap().last_error.is_some());
        assert!(store
            .get(&id("weather"))
            .unwrap()
            .next_retry_after
            .is_some());

        assert!(store.update_snapshot(&id("weather"), response_with_pill(), t0));
        let record = store.get(&id("weather")).unwrap();
        assert_eq!(record.consecutive_failures, 0);
        assert_eq!(record.next_retry_after, None);
        assert_eq!(record.last_error, None);
        assert_eq!(record.last_updated, Some(t0));
        assert!(record.snapshot.is_some());

        // Unknown ids are reported, not silently ignored.
        assert!(!store.update_snapshot(&id("nope"), PluginResponse::default(), t0));
        assert!(!store.record_error(&id("nope"), "x", t0));
    }

    #[test]
    fn failures_back_off_exponentially_and_cap_out() {
        assert_eq!(backoff_secs(1), 5);
        assert_eq!(backoff_secs(2), 15);
        assert_eq!(backoff_secs(3), 60);
        assert_eq!(backoff_secs(4), 300);
        assert_eq!(backoff_secs(5), 300);
        assert_eq!(backoff_secs(u32::MAX), 300);

        let mut store = PluginStore::new();
        store
            .register(record("weather", PluginMode::Poll, &[]))
            .unwrap();
        let t0 = Instant::now();
        let mut at = t0;
        for expected in [5u64, 15, 60, 300, 300] {
            store.record_error(&id("weather"), "down", at);
            let retry = store.get(&id("weather")).unwrap().next_retry_after.unwrap();
            assert_eq!(retry, at + Duration::from_secs(expected));
            at = retry;
        }
    }

    #[test]
    fn polling_follows_the_interval_and_the_backoff() {
        let mut store = PluginStore::new();
        store
            .register(record("weather", PluginMode::Poll, &[]))
            .unwrap();
        let t0 = Instant::now();

        // Never polled: due immediately.
        assert_eq!(store.due_for_poll(t0), vec![id("weather")]);

        store.update_snapshot(&id("weather"), response_with_pill(), t0);
        assert!(store.due_for_poll(t0).is_empty(), "just polled");
        assert!(store.due_for_poll(t0 + Duration::from_secs(59)).is_empty());
        assert_eq!(
            store.due_for_poll(t0 + Duration::from_secs(60)),
            vec![id("weather")]
        );

        // A failure holds it back even though the interval has elapsed.
        store.record_error(&id("weather"), "down", t0 + Duration::from_secs(60));
        assert!(store.due_for_poll(t0 + Duration::from_secs(64)).is_empty());
        assert_eq!(
            store.due_for_poll(t0 + Duration::from_secs(65)),
            vec![id("weather")]
        );
    }

    #[test]
    fn only_enabled_polling_plugins_are_due() {
        let mut store = PluginStore::new();
        store
            .register(record("poller", PluginMode::Poll, &[]))
            .unwrap();
        store
            .register(record("pusher", PluginMode::Push, &[]))
            .unwrap();
        store
            .register(record("daemon", PluginMode::Daemon, &[]))
            .unwrap();
        let t0 = Instant::now();
        assert_eq!(store.due_for_poll(t0), vec![id("poller")]);

        store.set_enabled(&id("poller"), false);
        assert!(store.due_for_poll(t0).is_empty());
    }

    #[test]
    fn due_order_follows_the_registry() {
        let mut store = PluginStore::new();
        for name in ["b-plugin", "a-plugin", "c-plugin"] {
            store.register(record(name, PluginMode::Poll, &[])).unwrap();
        }
        let t0 = Instant::now();
        assert_eq!(
            store.due_for_poll(t0),
            vec![id("b-plugin"), id("a-plugin"), id("c-plugin")]
        );
    }

    #[test]
    fn active_plugins_need_the_capability_a_snapshot_and_being_switched_on() {
        let mut store = PluginStore::new();
        store
            .register(record(
                "weather",
                PluginMode::Poll,
                &[PluginCapability::Slide, PluginCapability::Pod],
            ))
            .unwrap();
        store
            .register(record(
                "music",
                PluginMode::Poll,
                &[PluginCapability::Slide],
            ))
            .unwrap();
        store
            .register(record("plain", PluginMode::Poll, &[]))
            .unwrap();

        // Nothing has reported yet.
        assert!(store.active_slide_plugins().is_empty());
        assert!(store.active_pod_plugins().is_empty());

        let t0 = Instant::now();
        let mut both = response_with_pill();
        both.pod = response_with_pod().pod;
        store.update_snapshot(&id("weather"), both, t0);
        store.update_snapshot(&id("music"), response_with_pill(), t0);
        store.update_snapshot(&id("plain"), response_with_pill(), t0);

        let slides: Vec<&str> = store
            .active_slide_plugins()
            .iter()
            .map(|record| record.id().as_str())
            .collect();
        assert_eq!(slides, ["weather", "music"], "no capability, no slide");

        let pods: Vec<&str> = store
            .active_pod_plugins()
            .iter()
            .map(|record| record.id().as_str())
            .collect();
        assert_eq!(pods, ["weather"], "only the pod-capable plugin");

        // Switching it off removes it from both lists.
        store.set_enabled(&id("weather"), false);
        let slides: Vec<&str> = store
            .active_slide_plugins()
            .iter()
            .map(|record| record.id().as_str())
            .collect();
        assert_eq!(slides, ["music"]);
        assert!(store.active_pod_plugins().is_empty());

        // A plugin that only reports a pod contributes no slide.
        store.set_enabled(&id("weather"), true);
        store.update_snapshot(&id("weather"), response_with_pod(), t0);
        let slides: Vec<&str> = store
            .active_slide_plugins()
            .iter()
            .map(|record| record.id().as_str())
            .collect();
        assert_eq!(slides, ["music"]);
        let pods: Vec<&str> = store
            .active_pod_plugins()
            .iter()
            .map(|record| record.id().as_str())
            .collect();
        assert_eq!(pods, ["weather"]);
    }

    #[test]
    fn a_stale_snapshot_survives_failures() {
        let mut store = PluginStore::new();
        store
            .register(record(
                "weather",
                PluginMode::Poll,
                &[PluginCapability::Slide],
            ))
            .unwrap();
        let t0 = Instant::now();
        store.update_snapshot(&id("weather"), response_with_pill(), t0);
        store.record_error(&id("weather"), "timeout", t0);

        let record = store.get(&id("weather")).unwrap();
        assert!(record.snapshot.is_some(), "the last good reply is kept");
        assert_eq!(record.last_error.as_deref(), Some("timeout"));
        assert_eq!(store.active_slide_plugins().len(), 1);
    }

    #[test]
    fn the_revision_moves_for_every_change_the_notch_draws() {
        let mut store = PluginStore::new();
        assert_eq!(store.revision(), 0, "nothing has happened yet");

        store
            .register(record("weather", PluginMode::Poll, &[]))
            .unwrap();
        let registered = store.revision();
        assert!(registered > 0, "a discovered plugin is a change");

        // A second registration that is refused changes nothing, so a
        // duplicate directory cannot make the notch repaint forever.
        assert!(store
            .register(record("weather", PluginMode::Poll, &[]))
            .is_err());
        assert_eq!(store.revision(), registered);

        let t0 = Instant::now();
        store.update_snapshot(&id("weather"), response_with_pill(), t0);
        let snapshotted = store.revision();
        assert!(snapshotted > registered, "a fresh reply is a change");

        // Recording an error for an unknown plugin is a no-op.
        assert!(!store.record_error(&id("nope"), "x", t0));
        assert_eq!(store.revision(), snapshotted);

        store.record_error(&id("weather"), "boom", t0);
        let failed = store.revision();
        assert!(failed > snapshotted, "a failure is a change");

        // Switching a plugin to the flag it already has is not.
        store.set_enabled(&id("weather"), true);
        assert_eq!(store.revision(), failed);
        store.set_enabled(&id("weather"), false);
        assert!(store.revision() > failed, "switching off is a change");

        // A rescan always counts: it can move a manifest under a known id.
        let before_rescan = store.revision();
        store.replace_discovered(vec![record("weather", PluginMode::Poll, &[])]);
        assert!(store.revision() > before_rescan);

        let before_removal = store.revision();
        assert!(store.unregister(&id("weather")));
        assert!(store.revision() > before_removal);
        assert!(!store.unregister(&id("weather")), "already gone");
    }
}
