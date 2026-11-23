//! Background poller for the blocking system probes the notch draws: UPower
//! battery state (`zbus` on the system bus), CPU/RAM/GPU sampling (`sysinfo` +
//! NVML), the `wpctl` / `pactl` mute switches, and `kreadconfig6` dark-mode
//! detection.
//!
//! Every one of those can block for milliseconds to tens of milliseconds — a
//! D-Bus round trip, a subprocess spawn, an NVML init — and they used to run on
//! the Wayland UI thread, once a second, where a slow UPower reply turned into
//! a dropped frame. The poller owns them in its own thread now, and the UI
//! thread only ever clones a small snapshot out of a mutex it holds for
//! microseconds.
//!
//! Sampling is demand driven. `sysinfo` spends real CPU refreshing every
//! counter it is asked for, the NVML query is a driver call, and the audio and
//! dark-mode probes spawn a process each, so those only run while the face that
//! draws them is actually visible. Idle or closed, the poller drops to one
//! cheap (already cached) UPower read every ten seconds, which is what the
//! low-battery alert needs and nothing more.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use venu_core::notch::paint::StatsView;
use venu_core::platform::{AudioControl, PowerProvider, PowerState, SystemStats};

use crate::audio::LinuxAudioControl;
use crate::power::LinuxPowerProvider;
use crate::stats::LinuxSystemStats;
use crate::toggles::LinuxToggles;

/// Cadence while an open Stats or Controls slide is on screen: the numbers and
/// the switches are being looked at, so they should look live.
const ACTIVE_INTERVAL: Duration = Duration::from_secs(2);
/// Cadence while the notch is closed or resting on a slide that shows none of
/// this: just enough to keep the battery reading warm and catch a charger.
const IDLE_INTERVAL: Duration = Duration::from_secs(10);

/// The latest polled values, small enough to clone on the UI thread.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SystemSnapshot {
    /// Present once the stats probe has run at least once.
    pub stats_view: Option<StatsView>,
    /// Microphone on (not muted); `None` when `wpctl`/`pactl` had no answer.
    pub mic: Option<bool>,
    /// Default output on (not muted); `None` when nothing could be read.
    pub sound: Option<bool>,
    /// The KDE colour scheme looks dark; `None` without `kreadconfig6`.
    pub dark: Option<bool>,
    /// Latest UPower / sysfs battery state.
    pub power_state: Option<PowerState>,
    /// Bumped every time a value in here actually changed.
    pub revision: u64,
}

/// Where this poller stands, shared with the worker behind one mutex.
#[derive(Debug)]
struct PollerState {
    stop: bool,
    /// The Stats slide is the visible face, so its numbers are worth sampling.
    want_stats: bool,
    /// The Controls slide is visible, so the switches are worth probing.
    want_toggles: bool,
    /// Sample now instead of waiting out the cadence.
    dirty: bool,
    /// Sample every probe this cycle even if no face asks for it: the
    /// session-lock wake-up, where nothing was visible for a while.
    force: bool,
    snapshot: SystemSnapshot,
}

/// The blocking probes, owned by the worker thread.
///
/// They are constructed inside the worker on purpose: [`LinuxSystemStats`]
/// holds an `Nvml` handle, which is neither `Send` nor `Sync`, and building it
/// off the UI thread also keeps the driver's init cost off the first frame.
trait Probes {
    fn power_state(&mut self) -> PowerState;
    fn stats_view(&mut self) -> StatsView;
    /// `(mic on, sound on, dark mode)` — the "on" half of `ToggleStates`.
    fn toggles(&mut self) -> (Option<bool>, Option<bool>, Option<bool>);
}

/// The real probes, each one a blocking call into the platform.
struct LiveProbes {
    stats: LinuxSystemStats,
    power: LinuxPowerProvider,
    audio: LinuxAudioControl,
    toggles: LinuxToggles,
}

impl LiveProbes {
    fn new() -> Self {
        Self {
            stats: LinuxSystemStats::new(),
            power: LinuxPowerProvider::new(),
            audio: LinuxAudioControl::new(),
            toggles: LinuxToggles::new(),
        }
    }
}

impl Probes for LiveProbes {
    fn power_state(&mut self) -> PowerState {
        self.power.power_state()
    }

    fn stats_view(&mut self) -> StatsView {
        StatsView::from(&self.stats.sample())
    }

    fn toggles(&mut self) -> (Option<bool>, Option<bool>, Option<bool>) {
        (
            self.audio.mic_muted().map(|muted| !muted),
            self.audio.is_muted().map(|muted| !muted),
            self.toggles.is_dark_mode(),
        )
    }
}

/// Owns the background system-probe thread and wakes the Wayland loop when
/// anything the UI draws has changed.
pub struct SystemPoller {
    shared: Arc<(Mutex<PollerState>, Condvar)>,
    /// Mirrors `snapshot.revision` so the UI thread can check for news with a
    /// single atomic load instead of taking the mutex every frame.
    revision: Arc<AtomicU64>,
    thread: Option<JoinHandle<()>>,
}

impl SystemPoller {
    /// Spawns the poller, calling `wake` once per changed snapshot so an idle
    /// Wayland dispatch notices without polling.
    pub fn start(wake: Option<Arc<dyn Fn() + Send + Sync>>) -> Self {
        Self::start_with(wake, || Box::new(LiveProbes::new()))
    }

    fn start_with(
        wake: Option<Arc<dyn Fn() + Send + Sync>>,
        make_probes: impl FnOnce() -> Box<dyn Probes> + Send + 'static,
    ) -> Self {
        let shared = Arc::new((
            Mutex::new(PollerState {
                stop: false,
                want_stats: false,
                want_toggles: false,
                dirty: true,
                force: false,
                snapshot: SystemSnapshot::default(),
            }),
            Condvar::new(),
        ));
        let revision = Arc::new(AtomicU64::new(0));
        let thread = {
            let shared = Arc::clone(&shared);
            let revision = Arc::clone(&revision);
            thread::Builder::new()
                .name("venu-system-poller".to_string())
                .spawn(move || poller_loop(shared, revision, wake, make_probes))
                .ok()
        };
        Self {
            shared,
            revision,
            thread,
        }
    }

    /// Tells the worker which faces are on screen.
    ///
    /// Turning a probe on also asks for a sample right away, so opening the
    /// Stats slide shows live numbers on its first frame instead of waiting out
    /// the two second cadence, and never by reading them here.
    pub fn set_demand(&self, want_stats: bool, want_toggles: bool) {
        let (lock, cv) = &*self.shared;
        let Ok(mut state) = lock.lock() else {
            return;
        };
        if state.want_stats == want_stats && state.want_toggles == want_toggles {
            return;
        }
        let fresh = (want_stats && !state.want_stats) || (want_toggles && !state.want_toggles);
        state.want_stats = want_stats;
        state.want_toggles = want_toggles;
        if fresh {
            state.dirty = true;
        }
        cv.notify_all();
    }

    /// Requests one out-of-band sample, e.g. right after a toggle click.
    pub fn trigger_refresh(&self) {
        let (lock, cv) = &*self.shared;
        let Ok(mut state) = lock.lock() else {
            return;
        };
        state.dirty = true;
        cv.notify_all();
    }

    /// Asks for one sample of *every* probe, whatever face is visible.
    ///
    /// The demand flags exist so nothing is sampled that nobody draws. When the
    /// session unlocks, the faces that were hidden behind the lock screen come
    /// back and their numbers must not be the ones from before it, so this asks
    /// for one full pass regardless of the current demand.
    pub fn request_full_sample(&self) {
        let (lock, cv) = &*self.shared;
        let Ok(mut state) = lock.lock() else {
            return;
        };
        state.force = true;
        state.dirty = true;
        cv.notify_all();
    }

    /// The latest published snapshot's revision, cheap enough for every frame.
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::SeqCst)
    }

    /// The latest published snapshot.
    pub fn snapshot(&self) -> SystemSnapshot {
        self.shared
            .0
            .lock()
            .map(|state| state.snapshot.clone())
            .unwrap_or_default()
    }

    /// Whether the worker has been told to stop (test hook for shutdown).
    #[cfg(test)]
    fn is_stopping(&self) -> bool {
        self.shared.0.lock().map(|state| state.stop).unwrap_or(true)
    }
}

impl Drop for SystemPoller {
    fn drop(&mut self) {
        // Wake the worker out of its cadence wait, then join: an idle poller
        // would otherwise sit in `wait_timeout` for up to ten seconds and hold
        // `--smoke-secs` shutdown open that long.
        let (lock, cv) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state.stop = true;
            cv.notify_all();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn poller_loop(
    shared: Arc<(Mutex<PollerState>, Condvar)>,
    revision: Arc<AtomicU64>,
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
    make_probes: impl FnOnce() -> Box<dyn Probes>,
) {
    let mut probes = make_probes();
    let (lock, cv) = &*shared;
    // The very first cycle samples the stats probe even with nothing on screen,
    // so opening the Stats slide later starts from real numbers.
    let mut first = true;

    loop {
        let (want_stats, want_toggles, force) = {
            let Ok(state) = lock.lock() else {
                return;
            };
            if state.stop {
                return;
            }
            (state.want_stats, state.want_toggles, state.force)
        };

        // Battery first: it is the one reading worth having even with nothing
        // on screen, and the provider keeps its own short cache.
        let power = probes.power_state();
        if stop_requested(lock) {
            return;
        }

        let stats = if want_stats || first || force {
            let view = probes.stats_view();
            if stop_requested(lock) {
                return;
            }
            Some(view)
        } else {
            None
        };

        let toggles = if want_toggles || force {
            let probed = probes.toggles();
            if stop_requested(lock) {
                return;
            }
            Some(probed)
        } else {
            None
        };
        first = false;

        let changed = {
            let Ok(mut state) = lock.lock() else {
                return;
            };
            if state.stop {
                return;
            }
            // Only consume the request we actually served: one raised while
            // this cycle was probing belongs to the next one.
            if force {
                state.force = false;
            }
            let mut snapshot = state.snapshot.clone();
            let mut changed = snapshot.power_state != Some(power);
            snapshot.power_state = Some(power);
            if let Some(view) = stats {
                if snapshot.stats_view.as_ref() != Some(&view) {
                    snapshot.stats_view = Some(view);
                    changed = true;
                }
            }
            if let Some((mic, sound, dark)) = toggles {
                if snapshot.mic != mic {
                    snapshot.mic = mic;
                    changed = true;
                }
                if snapshot.sound != sound {
                    snapshot.sound = sound;
                    changed = true;
                }
                if snapshot.dark != dark {
                    snapshot.dark = dark;
                    changed = true;
                }
            }
            if changed {
                snapshot.revision = revision.fetch_add(1, Ordering::SeqCst) + 1;
                state.snapshot = snapshot;
            }
            changed
        };

        if changed {
            if let Some(wake_fn) = &wake {
                wake_fn();
            }
        }

        // Wait out the cadence, or stop / demand / refresh, whichever is first.
        let Ok(mut state) = lock.lock() else {
            return;
        };
        if state.stop {
            return;
        }
        let interval = if state.want_stats || state.want_toggles {
            ACTIVE_INTERVAL
        } else {
            IDLE_INTERVAL
        };
        let deadline = Instant::now() + interval;
        while !state.stop && !state.dirty {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            state = match cv.wait_timeout(state, deadline - now) {
                Ok((guard, _)) => guard,
                Err(_) => return,
            };
        }
        if state.stop {
            return;
        }
        state.dirty = false;
    }
}

/// Whether `Drop` has asked the worker to stop, read between probe steps so a
/// shutdown never waits out more than the probe already in flight.
fn stop_requested(lock: &Mutex<PollerState>) -> bool {
    lock.lock().map(|state| state.stop).unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    /// How often the worker reached each probe, shared with the test.
    #[derive(Debug, Default)]
    struct ProbeCalls {
        power: AtomicUsize,
        stats: AtomicUsize,
        toggles: AtomicUsize,
    }

    /// Probes that answer instantly, so the tests measure the poller and not
    /// the machine they run on.
    struct FakeProbes {
        calls: Arc<ProbeCalls>,
        cpu: f32,
    }

    impl FakeProbes {
        fn new(calls: Arc<ProbeCalls>) -> Self {
            Self { calls, cpu: 10.0 }
        }
    }

    impl Probes for FakeProbes {
        fn power_state(&mut self) -> PowerState {
            self.calls.power.fetch_add(1, Ordering::SeqCst);
            PowerState {
                on_ac: false,
                battery_percent: Some(55),
                charging: false,
            }
        }

        fn stats_view(&mut self) -> StatsView {
            self.calls.stats.fetch_add(1, Ordering::SeqCst);
            self.cpu += 1.0;
            StatsView {
                cpu_pct: Some(self.cpu),
                ..StatsView::default()
            }
        }

        fn toggles(&mut self) -> (Option<bool>, Option<bool>, Option<bool>) {
            self.calls.toggles.fetch_add(1, Ordering::SeqCst);
            (Some(true), Some(false), Some(true))
        }
    }

    fn fake_poller(calls: &Arc<ProbeCalls>) -> SystemPoller {
        let factory_calls = Arc::clone(calls);
        SystemPoller::start_with(None, move || Box::new(FakeProbes::new(factory_calls)))
    }

    fn wait_until(mut cond: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if cond() {
                return true;
            }
            thread::sleep(Duration::from_millis(2));
        }
        false
    }

    #[test]
    fn start_publishes_a_snapshot_and_drop_does_not_wait_out_the_cadence() {
        let calls = Arc::new(ProbeCalls::default());
        let poller = fake_poller(&calls);

        assert!(
            wait_until(|| poller.revision() >= 1),
            "the worker must publish an initial snapshot without being asked"
        );
        let snapshot = poller.snapshot();
        assert_eq!(snapshot.revision, poller.revision());
        assert_eq!(
            snapshot.power_state.and_then(|power| power.battery_percent),
            Some(55)
        );
        // Idle and closed, the first cycle still primes the stats slide.
        assert!(snapshot.stats_view.is_some());

        // The worker is parked on the ten second idle cadence: dropping the
        // poller must wake it through the condvar, not wait for the deadline.
        thread::sleep(Duration::from_millis(20));
        let dropped = Instant::now();
        drop(poller);
        assert!(
            dropped.elapsed() < Duration::from_millis(250),
            "drop waited {:?} for an idle worker",
            dropped.elapsed()
        );
    }

    #[test]
    fn drop_wakes_a_parked_worker() {
        let calls = Arc::new(ProbeCalls::default());
        let poller = fake_poller(&calls);
        assert!(wait_until(|| poller.revision() >= 1));

        // Nothing is visible, so the worker is in `wait_timeout` for ten
        // seconds. `Drop` has to end it on the spot.
        let dropped = Instant::now();
        let stopping = poller.is_stopping();
        assert!(!stopping);
        drop(poller);
        assert!(
            dropped.elapsed() < Duration::from_millis(250),
            "condvar wakeup took {:?}",
            dropped.elapsed()
        );
    }

    #[test]
    fn demand_flags_gate_the_probes_and_sample_immediately() {
        let calls = Arc::new(ProbeCalls::default());
        let poller = fake_poller(&calls);
        assert!(wait_until(|| poller.revision() >= 1));
        // Let the initial cycle finish and the worker settle into its wait.
        thread::sleep(Duration::from_millis(30));

        let primed_stats = calls.stats.load(Ordering::SeqCst);
        let primed_power = calls.power.load(Ordering::SeqCst);
        assert!(primed_stats >= 1);
        assert!(
            primed_power >= 1,
            "power is sampled on every cadence, visible or not"
        );
        assert_eq!(
            calls.toggles.load(Ordering::SeqCst),
            0,
            "the switches are three subprocesses: not while their slide is hidden"
        );

        // Controls slide appears: the switches are probed right away, and the
        // stats probe stays off because its own slide is still hidden.
        let stats_before_toggles = calls.stats.load(Ordering::SeqCst);
        poller.set_demand(false, true);
        assert!(
            wait_until(|| calls.toggles.load(Ordering::SeqCst) >= 1),
            "turning a probe on must not wait out the idle cadence"
        );
        let snapshot = poller.snapshot();
        assert_eq!(snapshot.mic, Some(true));
        assert_eq!(snapshot.sound, Some(false));
        assert_eq!(snapshot.dark, Some(true));
        assert_eq!(
            calls.stats.load(Ordering::SeqCst),
            stats_before_toggles,
            "stats must stay unsampled while the Stats slide is hidden"
        );

        // Stats slide appears: sampled immediately, not two seconds later.
        let stats_before = calls.stats.load(Ordering::SeqCst);
        let started = Instant::now();
        poller.set_demand(true, true);
        assert!(
            wait_until(|| calls.stats.load(Ordering::SeqCst) > stats_before),
            "demand for stats must refresh them without waiting"
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "fresh stats took {:?}",
            started.elapsed()
        );
        assert!(poller.snapshot().stats_view.is_some());
        drop(poller);
    }

    #[test]
    fn a_full_sample_probes_everything_once_whatever_the_demand_is() {
        let calls = Arc::new(ProbeCalls::default());
        let poller = fake_poller(&calls);
        assert!(wait_until(|| poller.revision() >= 1));
        thread::sleep(Duration::from_millis(30));

        // Nothing on screen: the switches have not been probed at all.
        let toggles_before = calls.toggles.load(Ordering::SeqCst);
        let stats_before = calls.stats.load(Ordering::SeqCst);
        assert_eq!(toggles_before, 0);

        // The session unlocked: one full pass, demand or not.
        poller.request_full_sample();
        assert!(
            wait_until(|| calls.toggles.load(Ordering::SeqCst) > toggles_before),
            "the unlock sample must reach the switches"
        );
        assert!(calls.stats.load(Ordering::SeqCst) > stats_before);
        assert_eq!(poller.snapshot().mic, Some(true));

        // One-shot: the next cycle is back on the (empty) demand, or an idle
        // notch would pay for three subprocesses every ten seconds.
        let toggles_after = calls.toggles.load(Ordering::SeqCst);
        thread::sleep(Duration::from_millis(60));
        assert_eq!(
            calls.toggles.load(Ordering::SeqCst),
            toggles_after,
            "the full sample must not repeat"
        );
        drop(poller);
    }

    #[test]
    fn revision_moves_only_when_a_value_changes() {
        let calls = Arc::new(ProbeCalls::default());
        let poller = fake_poller(&calls);
        assert!(wait_until(|| poller.revision() >= 1));
        thread::sleep(Duration::from_millis(30));
        let first = poller.revision();

        // A probe that answers differently is a change, and it carries its
        // revision in the snapshot the UI thread reads.
        poller.set_demand(true, false);
        assert!(wait_until(|| poller.revision() > first));
        let changed = poller.revision();
        assert_eq!(poller.snapshot().revision, changed);

        // Nothing visible and nothing changed: a refresh with identical values
        // must not bump the revision, or an idle notch would repaint for free.
        poller.set_demand(false, false);
        thread::sleep(Duration::from_millis(30));
        let settled = poller.revision();
        poller.trigger_refresh();
        thread::sleep(Duration::from_millis(80));
        assert_eq!(
            poller.revision(),
            settled,
            "an unchanged sample is not news"
        );
        assert!(poller.snapshot().stats_view.is_some());
        drop(poller);
    }
}
