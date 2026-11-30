//! Session-lock watcher (`org.freedesktop.ScreenSaver.ActiveChanged`).

use super::*;

const SCREENSAVER_BUS: &str = "org.freedesktop.ScreenSaver";
const SCREENSAVER_PATH: &str = "/org/freedesktop/ScreenSaver";
const SCREENSAVER_INTERFACE: &str = "org.freedesktop.ScreenSaver";

/// Whether the desktop session is locked, from
/// `org.freedesktop.ScreenSaver.ActiveChanged` on the session bus (kwin_wayland
/// owns that name on Plasma 6).
///
/// A locked session is the one case where nothing Venu draws can be looked at:
/// the notch is behind the lock screen, so UPower/NVML/`wpctl`/`codexbar` work
/// serves nobody. The watcher keeps one signal subscription on its own thread
/// and publishes a single atomic the frame loop reads; the connection lives on
/// that thread for the life of the process (the iterator owns it), so the
/// subscription never silently dies with a dropped handle.
pub(crate) struct SessionLock {
    locked: Arc<AtomicBool>,
}

impl SessionLock {
    /// Not watching anything: no session bus, or no ScreenSaver interface on
    /// it. An unknown lock state is treated as unlocked, which is the state the
    /// notch was always in.
    pub(super) fn unlocked() -> Self {
        Self {
            locked: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Starts watching the session-lock signal, calling `wake` on every
    /// transition so the frame loop notices a lock or unlock without polling.
    pub(super) fn watch(wake: Option<Arc<dyn Fn() + Send + Sync>>) -> Self {
        let this = Self::unlocked();
        let locked = Arc::clone(&this.locked);
        let spawned = thread::Builder::new()
            .name("venu-session-lock".to_string())
            .spawn(move || watch_session_lock(locked, wake));
        if let Err(err) = spawned {
            eprintln!("[venu-lock] failed to spawn the session-lock watcher: {err}");
            return Self::unlocked();
        }
        this
    }

    /// Whether the session is locked right now. Cheap enough for every frame.
    pub(super) fn is_locked(&self) -> bool {
        self.locked.load(Ordering::Acquire)
    }
}

/// Subscribes to `ActiveChanged`, reads the current state, then publishes every
/// later transition.
///
/// Anything that goes wrong here is logged once and leaves the flag at
/// "unlocked": a missing interface must never freeze the notch's probes.
fn watch_session_lock(locked: Arc<AtomicBool>, wake: Option<Arc<dyn Fn() + Send + Sync>>) {
    let conn = match zbus::blocking::Connection::session() {
        Ok(conn) => conn,
        Err(err) => {
            eprintln!(
                "[venu-lock] session D-Bus unavailable ({err}); assuming the session is unlocked"
            );
            return;
        }
    };

    // The current state first: Venu may start while the screen is already
    // locked, and no `ActiveChanged` would arrive until the user unlocks.
    match conn.call_method(
        Some(SCREENSAVER_BUS),
        SCREENSAVER_PATH,
        Some(SCREENSAVER_INTERFACE),
        "GetActive",
        &(),
    ) {
        Ok(reply) => match reply.body().deserialize::<bool>() {
            Ok(active) => locked.store(active, Ordering::Release),
            Err(err) => eprintln!("[venu-lock] odd GetActive reply ({err}); assuming unlocked"),
        },
        Err(err) => {
            eprintln!(
                "[venu-lock] {SCREENSAVER_INTERFACE} unavailable ({err}); assuming the session is unlocked"
            );
            return;
        }
    }

    let rule = match zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(SCREENSAVER_INTERFACE)
        .and_then(|builder| builder.member("ActiveChanged"))
    {
        Ok(builder) => builder.build(),
        Err(err) => {
            eprintln!("[venu-lock] bad match rule ({err}); session lock not followed");
            return;
        }
    };
    let iterator = match zbus::blocking::MessageIterator::for_match_rule(rule, &conn, Some(4)) {
        Ok(iterator) => iterator,
        Err(err) => {
            eprintln!("[venu-lock] could not subscribe to ActiveChanged ({err})");
            return;
        }
    };

    for message in iterator {
        let Ok(message) = message else {
            break;
        };
        let Ok(active) = message.body().deserialize::<bool>() else {
            continue;
        };
        if locked.swap(active, Ordering::AcqRel) == active {
            continue;
        }
        if let Some(wake) = &wake {
            wake();
        }
    }
}
