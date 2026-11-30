//! Wayland Layer-Shell window, input loop, blur region, and frame pacing
//! for Linux (`smithay-client-toolkit` 0.21 + `ext_background_effect_v1`).

mod damage;
mod dnd;
mod helpers;
mod keyboard;
mod layer;
mod menu;
mod pointer;
mod session_lock;

use damage::{
    compute_frame_damage_px, fold_damage_bounds, fold_transition_needs_full_damage, frame_bounds,
    toast_keeps_the_notch_open,
};
pub use layer::{find_output, list_outputs, OutputSummary};
use session_lock::SessionLock;
pub use venu_core::notch::geom::shape_scanline_rects;

use std::path::PathBuf;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use ::notify::{self as fs_notify, RecursiveMode, Watcher};

use smithay_client_toolkit::{
    compositor::{CompositorState, FrameCallbackData},
    output::OutputState,
    registry::RegistryState,
    seat::{keyboard::Modifiers, SeatState},
    shell::{
        wlr_layer::{KeyboardInteractivity, LayerShell, LayerSurface},
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm},
};
use wayland_client::{
    globals::registry_queue_init,
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_shm},
    Connection, QueueHandle,
};
use wayland_protocols::ext::background_effect::v1::client::{
    ext_background_effect_manager_v1::ExtBackgroundEffectManagerV1,
    ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1,
};

use venu_core::config::{AppConfig, ClipboardConfig, InputConfig, SlideKind};
use venu_core::flash::FlashClock;
use venu_core::notch::audio::WaveMeter;
use venu_core::notch::battery::{BatteryWatch, Reading};
use venu_core::notch::calendar;
use venu_core::notch::geom::{slide_body, NotchShape};
use venu_core::notch::icons::IconKind;
use venu_core::notch::layout::{self, PodCandidates, Rect};
use venu_core::notch::menu::MenuView;
use venu_core::notch::notify::{self, NotificationLevel, UsageSnapshot};
use venu_core::notch::paint::{
    layout_plugin_actions, Motion, PaintArgs, PaintInputs, Painter, PluginActionRef,
    PluginSlideView, Scene, StatsView, ToggleStates, DISABLE_ACTION, RETRY_ACTION,
};
use venu_core::notch::retract::{self, Fold};
use venu_core::notch::scene::{self, TargetContext, HOVER_SLOP};
use venu_core::notch::shelf;
use venu_core::notch::state::NotchState;
use venu_core::notch::timer;
use venu_core::platform::{
    AudioControl, Clipboard, GlobalHotkeys, ImageData, MediaProvider, MediaSnapshot,
    NotificationProvider, Renderer2D,
};
use venu_core::plugin::{PluginId, PluginRecord};

use crate::audio::LinuxAudioControl;
use crate::clipboard::{self, LinuxClipboard};
use crate::edge_overlay::EdgeOverlayManager;
use crate::flash::{flash_preview_signal_path, FlashSurface};
use crate::fullscreen::{FullscreenMonitor, WindowReport};
use crate::hotkeys::LinuxGlobalHotkeys;
use crate::ipc::{ControlBindError, ControlCommand, ControlServer};
use crate::media::LinuxMediaProvider;
use crate::notifications::LinuxNotificationProvider;
use crate::plugin_host::{system_plugins_dir, user_plugins_dir, PluginHost};
use crate::renderer::LinuxRenderer;
use crate::system_poller::SystemPoller;
use crate::toggles::LinuxToggles;
use crate::tray::{LinuxTrayIcon, TrayAction};
use crate::usage_poller::UsagePoller;
use crate::webhook::{
    default_unix_socket_path, ActivityState, WebhookConfig, WebhookEvent, WebhookServer,
};

use helpers::{LinuxShelfBackend, SmokeTempDir};
use layer::{compute_surface_size, WakeCallback};

/// Cadence for the checks that stay on the UI thread because they are cheap:
/// clipboard, config file mtime, the Settings child, wallpaper accent. The
/// blocking system probes (UPower, sysinfo/NVML, `wpctl`, `kreadconfig6`) live
/// in [`crate::system_poller`], off this thread entirely.
const SLOW_POLL_INTERVAL: Duration = Duration::from_secs(1);
/// How often the visible AI Usage slide repaints so reset countdowns stay fresh.
const USAGE_REPAINT_INTERVAL: Duration = Duration::from_secs(15);

/// The cached "a meeting is on now or starts soon" answer the resting pill's
/// pod visibility needs.
///
/// `calendar::upcoming` filters, sorts and clones up to 32 events out of the
/// shared calendar store, and the resting pill asks for the answer on every
/// frame it draws. The answer only changes when the calendar is refetched or
/// the clock crosses a meeting boundary, so it is computed once per slow poll
/// (see [`LinuxAppLoop::refresh_slow_poll`], the existing one-second cadence)
/// and the paint path reads the cached bit. Pod visibility is therefore at most
/// one slow poll behind the calendar, and a new lead-minutes setting lands in
/// the same slow poll that reloaded the config.
#[derive(Debug, Default)]
pub(super) struct CalendarPodCache {
    lead_mins: u32,
    upcoming: bool,
    /// How many times the answer was recomputed. Test hook: a frame must never
    /// move this.
    #[cfg(test)]
    computes: u32,
}

impl CalendarPodCache {
    /// Recomputes the answer from the calendar store, which is the one place
    /// allowed to touch it.
    ///
    /// Returns whether the value the pill draws changed.
    pub(super) fn refresh(&mut self, lead_mins: u32) -> bool {
        let upcoming = crate::calendar_bridge::has_upcoming_meeting(lead_mins);
        self.set(lead_mins, upcoming)
    }

    /// Stores a freshly computed answer.
    pub(super) fn set(&mut self, lead_mins: u32, upcoming: bool) -> bool {
        #[cfg(test)]
        {
            self.computes += 1;
        }
        let changed = self.lead_mins != lead_mins || self.upcoming != upcoming;
        self.lead_mins = lead_mins;
        self.upcoming = upcoming;
        changed
    }

    /// The cached answer. Pure: safe to call once per frame.
    pub(super) fn upcoming(&self) -> bool {
        self.upcoming
    }
}

/// What the system poller should probe, given the face on screen and whether
/// the session is locked.
///
/// A locked session shows nothing, so no probe is worth its cost; unlocking
/// restores whatever the visible face asked for, not "everything".
fn gated_demand(locked: bool, demand: (bool, bool)) -> (bool, bool) {
    if locked {
        (false, false)
    } else {
        demand
    }
}

/// Room the painter needs around the notch's own shape, in logical pixels, for
/// the drop shadow, the top flares and the animated border glow. The shadow's
/// outermost ring reaches `34 * 1.25` logical pixels below the slab
/// (`theme::shadow_spread` at full expansion), so this has to stay above that:
/// damage that stops short leaves last frame's pixels on screen.
const SHADOW_SLACK: f32 = 48.0;
/// Room around a pod, split segment or menu card for its own shadow.
const SATELLITE_SLACK: f32 = 16.0;
/// How far the folded tab's input region reaches past its visible edge. Enough
/// to catch the cursor, small enough that a full-screen game keeps its clicks.
const TAB_INPUT_SLOP: f32 = 3.0;

/// A rect in buffer pixels, as `damage_buffer` and the pool take it:
/// `(x, y, width, height)`.
type DamagePx = (i32, i32, i32, i32);

/// Statistics returned when the Wayland loop exits cleanly.
#[derive(Debug, Clone, Copy)]
pub struct LoopStats {
    pub frames: u64,
    pub elapsed_secs: f32,
    pub avg_fps: f32,
}

/// Options for running the Linux Wayland notch loop.
#[derive(Debug, Clone, Default)]
pub struct RunOptions {
    /// Exit cleanly after `smoke_secs` seconds if set.
    pub smoke_secs: Option<u64>,
    /// Optional Wayland output name (e.g. `"HDMI-A-1"`) overriding `monitor_index`.
    pub monitor_name: Option<String>,
}

/// Run the live Wayland Layer-Shell event loop for Venu.
pub fn run(cfg: AppConfig, options: RunOptions) -> Result<LoopStats, String> {
    let conn =
        Connection::connect_to_env().map_err(|e| format!("failed to connect to Wayland: {e}"))?;
    let (globals, mut event_queue) =
        registry_queue_init(&conn).map_err(|e| format!("Wayland registry init failed: {e}"))?;
    let qh = event_queue.handle();

    let ipc_wake: Arc<dyn Fn() + Send + Sync> = {
        let wake_conn = conn.clone();
        let wake_qh = qh.clone();
        Arc::new(move || {
            let _ = wake_conn.display().sync(&wake_qh, WakeCallback);
            let _ = wake_conn.flush();
        })
    };
    let smoke_dir = if options.smoke_secs.is_some() {
        SmokeTempDir::create()?
    } else {
        SmokeTempDir::none()
    };
    let control_ipc = if let Some(dir) = smoke_dir.path() {
        match ControlServer::bind_at(dir.join("venu-control.sock"), Some(ipc_wake.clone())) {
            Ok(server) => Some(server),
            Err(err) => {
                eprintln!("[venu-ipc] smoke control server disabled: {err}");
                None
            }
        }
    } else {
        match ControlServer::bind_with_wake(Some(ipc_wake.clone())) {
            Ok(server) => Some(server),
            Err(ControlBindError::AlreadyRunning) => return Err("another venu instance is already running (use `venu --settings`, `venu --toggle`, or `venu --click-through`)".to_owned()),
            Err(err) => { eprintln!("[venu-ipc] control server disabled: {err}"); None }
        }
    };

    // The webhook feeds three independent things: notification toasts, agent
    // activity pods and the `/usage` bridge. Gating the whole server on
    // `notifications.enabled` silently killed the latter two when a user turned
    // notch toasts off.
    let webhook = {
        if let Some(dir) = smoke_dir.path() {
            match WebhookServer::start(WebhookConfig {
                port: 0,
                unix_socket: Some(dir.join("venu-agent.sock")),
                allowed_apps: cfg.notch.notifications.allowed_apps.clone(),
                auth_token: None,
            }) {
                Ok(server) => Some(server),
                Err(err) => {
                    eprintln!("[venu-webhook] failed to start server: {err}");
                    None
                }
            }
        } else {
            let port = cfg.notch.notifications.webhook_port;
            match crate::webhook::ensure_default_webhook_token() {
                Ok(token) => match WebhookServer::start(WebhookConfig {
                    port,
                    unix_socket: Some(default_unix_socket_path()),
                    allowed_apps: cfg.notch.notifications.allowed_apps.clone(),
                    auth_token: Some(token),
                }) {
                    Ok(server) => Some(server),
                    Err(err) => {
                        if err.kind() == std::io::ErrorKind::AddrInUse {
                            eprintln!("[venu-webhook] port {port} is already in use; check for another listener or set notifications.webhook_port");
                        } else {
                            eprintln!("[venu-webhook] failed to start server: {err}");
                        }
                        None
                    }
                },
                Err(err) => {
                    eprintln!("[venu-webhook] failed to initialize auth token: {err}; webhook server disabled");
                    None
                }
            }
        }
    };

    let compositor =
        CompositorState::bind(&globals, &qh).map_err(|e| format!("wl_compositor missing: {e}"))?;
    let layer_shell =
        LayerShell::bind(&globals, &qh).map_err(|e| format!("zwlr_layer_shell_v1 missing: {e}"))?;
    let shm = Shm::bind(&globals, &qh).map_err(|e| format!("wl_shm missing: {e}"))?;
    // Drag-and-drop is optional: a compositor without wl_data_device_manager
    // still runs the notch, it just ignores drops.
    let mut dnd = dnd::DragDrop::default();
    dnd.bind(&globals, &qh);
    let (init_w, init_h) = compute_surface_size(&cfg, None);
    let pool = SlotPool::new((init_w * init_h * 4) as usize, &shm)
        .map_err(|e| format!("failed to create wl_shm pool: {e}"))?;

    shelf::set_backend(Arc::new(LinuxShelfBackend));
    crate::calendar_bridge::init();
    calendar::configure(&cfg.notch.calendar.source, cfg.notch.calendar.refresh_mins);
    let state = NotchState::new(&cfg);

    let media = LinuxMediaProvider::new();
    let media_snapshot = media.snapshot();
    let media_art_gen = media.art_generation();
    let media_art = media.artwork().map(|img| (media_art_gen, img));

    let mut notifications = LinuxNotificationProvider::new();
    notifications.set_enabled(cfg.notch.notifications.enabled);
    notifications
        .set_toast_duration_secs(cfg.notch.notifications.toast_duration_secs.max(1.0) as u64);

    let mut hotkeys = LinuxGlobalHotkeys::new();
    let mut hotkey_info_logged = false;
    for (id, maybe_hk) in cfg.notch.input.hotkeys().into_iter().enumerate() {
        if let Some(hk) = maybe_hk {
            if let Err(_err) = hotkeys.register(id, hk) {
                if !hotkey_info_logged {
                    eprintln!(
                        "[venu-hotkeys] global shortcuts require an interactive portal session or KDE Custom Shortcuts (`venu --toggle` / `venu --click-through` in System Settings)"
                    );
                    hotkey_info_logged = true;
                }
            }
        }
    }

    let mut tray = LinuxTrayIcon::new();
    tray.set_pinned(state.pinned);
    tray.set_click_through(cfg.notch.click_through);
    tray.set_language(cfg.language);

    // Third-party plugins: discovered once, right here, so the first frame can
    // already draw a live plugin slide; the host's own thread keeps the store
    // fresh from then on and the overlay only ever reads it.
    let plugin_dirs: Vec<PathBuf> = [user_plugins_dir(), Some(system_plugins_dir())]
        .into_iter()
        .flatten()
        .collect();
    let plugin_host = PluginHost::new(
        plugin_dirs,
        cfg.plugins.disabled_ids.clone(),
        cfg.plugins.settings.clone(),
        cfg.language,
        cfg.notch.theme.label().to_owned(),
    );
    // The master switch is a pause, not a teardown: a plugin the user switched
    // back on resumes without a rescan.
    plugin_host.set_paused(!cfg.plugins.enabled);

    let config_path = AppConfig::config_path();
    let config_mtime = std::fs::metadata(&config_path)
        .and_then(|m| m.modified())
        .ok();
    // Watched before the pollers start so a session that boots locked never
    // spawns a `codexbar` it cannot show.
    let session_lock = SessionLock::watch(Some(ipc_wake.clone()));
    let usage_poller = if options.smoke_secs.is_none() {
        // Live and always active: the poller runs continuously whether the
        // notch is open or resting, so pills and snapshot data never go stale.
        let poller = UsagePoller::start(&cfg.notch.usage, Some(ipc_wake.clone()));
        poller.set_paused(session_lock.is_locked());
        Some(poller)
    } else {
        None
    };
    // The blocking system probes run on their own thread, demand driven, and
    // wake this loop only when a value the UI draws actually changed.
    let system_poller = SystemPoller::start(Some(ipc_wake.clone()));
    // Arm the one-second wake thread while a scheduled flash is due or the
    // tray still has no StatusNotifierItem handle: an idle session only polls
    // the platform when something pokes the loop, so the tray's retry path
    // needs this wake to survive the wait for plasmashell. Cleared once both
    // reasons are gone (see `sync_wake_enabled`).
    let flash_enabled_wake = Arc::new(AtomicBool::new(
        cfg.flash.enabled || tray.needs_registration(),
    ));

    let mut app = LinuxAppLoop {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        compositor,
        layer_shell,
        shm,

        cfg,
        state,
        painter: Painter::new(),
        renderer: LinuxRenderer::new(),
        menu: None,

        media,
        media_snapshot,
        media_art,
        media_art_gen,
        notifications,
        notif_slide_seen: false,
        webhook,
        plugin_host,
        active_plugin_id: None,
        plugin_actions: Vec::new(),
        plugin_action_rects: Vec::new(),
        last_plugin_rev: 0,
        usage_poller,
        last_usage_rev: notify::provider_usage_revision(),
        system_poller,
        last_system_rev: 0,
        system_demand: (false, false),
        pushed_demand: (false, false),
        session_lock,
        session_locked: false,
        coverage: retract::Coverage::default(),
        resting_reach: Rect::default(),
        wake: Arc::clone(&ipc_wake),
        calendar_pods: CalendarPodCache::default(),
        stats_view: StatsView::default(),
        audio: LinuxAudioControl::new(),
        wave_meter: WaveMeter::default(),
        wave_live: false,
        toggles: LinuxToggles::new(),
        toggle_states: ToggleStates::default(),
        clipboard: LinuxClipboard::new(),
        clipboard_watch: None,
        clipboard_rx: None,
        clipboard_history: Vec::new(),
        control_ipc,
        hotkeys,
        tray,
        settings_child: None,
        config_path,
        config_mtime,
        wallpaper_image: None,
        last_wallpaper_path: String::new(),
        last_plasma_wallpaper: None,
        adaptive_accent: None,
        last_slow_poll: Instant::now() - SLOW_POLL_INTERVAL,
        last_usage_repaint: Instant::now() - USAGE_REPAINT_INTERVAL,
        battery_watch: BatteryWatch::new(),
        config_save_due: None,
        config_dirty: false,

        exit: false,
        first_configure: true,
        pool,
        width: init_w,
        height: init_h,
        output_width: None,
        surface_origin: (0, 0),
        scale: 1,
        start: Instant::now(),
        last_tick: Instant::now(),
        frames: 0,
        frame_pending: false,
        needs_redraw: false,

        layer: None,
        blur_effect: None,
        blur_mgr: None,
        keyboard: None,
        pointer: None,
        dnd,
        cursor: None,
        left_down: false,
        right_down: false,
        modifiers: Modifiers::default(),
        scroll_accum: 0.0,
        keyboard_interactivity: KeyboardInteractivity::None,

        last_input_rects: Vec::new(),
        last_blur_rects: Vec::new(),
        fullscreen_monitor: None,
        suppressed_by_fullscreen: false,
        smoke_secs: options.smoke_secs,

        flash_clock: FlashClock::new(),
        flash_surface: FlashSurface::new(),
        last_flash_tick: Instant::now(),
        flash_enabled_wake: Arc::clone(&flash_enabled_wake),
        selected_output: None,
        edge_overlay: EdgeOverlayManager::new(),
        monitor_name: options.monitor_name.clone(),
        bound_output_name: None,
        pending_rebind: false,
        // Bumped by every rebind, config reload and hotplug; the loop only
        // re-syncs the edge overlay when this has moved, instead of deep
        // comparing the whole config every dispatch.
        overlay_sync_rev: 1,
        last_overlay_sync_rev: 0,
        last_damage_px: None,
        last_buffer_dims: (0, 0),
        force_full_damage: true,
    };

    // Roundtrip twice so OutputState receives wl_output / xdg_output metadata.
    event_queue
        .roundtrip(&mut app)
        .map_err(|e| format!("Wayland roundtrip failed: {e}"))?;
    event_queue
        .roundtrip(&mut app)
        .map_err(|e| format!("Wayland roundtrip failed: {e}"))?;

    // Optional ext_background_effect_v1 blur manager, bound once and reused
    // for every surface the notch rebinds to.
    app.blur_mgr = globals.bind(&qh, 1..=1, ()).ok();

    // The first bind is a rebind with nothing to keep: it resolves the output
    // from `--output` or `monitor_index`, sizes the surface to it, and points
    // the fullscreen monitor at the same output.
    app.create_or_rebind_layer_surface(&qh, true);
    app.sync_edge_overlay_if_needed(&qh);

    // If --smoke-secs is set, spawn a lightweight sleeper that pokes the Wayland
    // display queue with wl_display.sync when the deadline arrives so
    // blocking_dispatch wakes up even if the notch is resting idle.
    if let Some(secs) = options.smoke_secs {
        let wake_conn = conn.clone();
        let wake_qh = qh.clone();
        std::thread::Builder::new()
            .name("venu-smoke-timer".to_string())
            .spawn(move || {
                std::thread::sleep(Duration::from_secs(secs));
                let _ = wake_conn.display().sync(&wake_qh, WakeCallback);
                let _ = wake_conn.flush();
            })
            .ok();
    }

    // Wake blocking_dispatch immediately on cross-process flash preview signals,
    // and once per second only when scheduled FlashScreen is enabled.
    {
        let wake_conn = conn.clone();
        let wake_qh = qh.clone();
        let wake_enabled = Arc::clone(&flash_enabled_wake);
        std::thread::Builder::new()
            .name("venu-flash-wake".to_string())
            .spawn(move || {
                let signal_path = flash_preview_signal_path();
                let (tx, rx) = mpsc::channel::<()>();
                let mut watcher = fs_notify::recommended_watcher(
                    move |res: fs_notify::Result<fs_notify::Event>| {
                        if let Ok(ev) = res {
                            if ev.paths.iter().any(|p| p == &signal_path) {
                                let _ = tx.send(());
                            }
                        }
                    },
                )
                .ok();
                if let (Some(w), Some(parent)) =
                    (watcher.as_mut(), flash_preview_signal_path().parent())
                {
                    let _ = w.watch(parent, RecursiveMode::NonRecursive);
                }
                loop {
                    if wake_enabled.load(Ordering::Relaxed) {
                        match rx.recv_timeout(Duration::from_secs(1)) {
                            Ok(()) | Err(mpsc::RecvTimeoutError::Timeout) => {}
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        }
                    } else if rx.recv().is_err() {
                        break;
                    }
                    let _ = wake_conn.display().sync(&wake_qh, WakeCallback);
                    let _ = wake_conn.flush();
                }
                drop(watcher);
            })
            .ok();
    }

    app.refresh_slow_poll();
    // A session that starts locked must not leave the pollers probing: apply
    // the state the watcher already read before the first frame.
    let locked = app.session_lock.is_locked();
    app.apply_session_lock(locked);

    loop {
        event_queue
            .blocking_dispatch(&mut app)
            .map_err(|e| format!("Wayland dispatch failed: {e}"))?;

        app.poll_platform();
        app.poll_fold();

        // A reloaded config can change which monitor or which side of it the
        // notch lives on. Handled here, where the queue handle is available.
        if app.pending_rebind {
            app.pending_rebind = false;
            app.create_or_rebind_layer_surface(&qh, true);
        }

        app.tick_flash(&qh);
        app.sync_edge_overlay_if_needed(&qh);

        // The config documents `active_slide` as "persisted so the notch comes
        // back showing whatever you last left it on", but only the runtime
        // state was ever updated. Write it back after a quiet beat so a flick
        // through the deck produces one save.
        if app.state.active != app.cfg.notch.active_slide {
            app.cfg.notch.active_slide = app.state.active;
            app.config_dirty = true;
        }
        if app.config_dirty && app.config_save_due.is_none() {
            app.config_save_due = Some(Instant::now());
        }
        if app
            .config_save_due
            .is_some_and(|due| due.elapsed() >= Duration::from_millis(700))
        {
            app.cfg.save();
            app.config_dirty = false;
            app.config_save_due = None;
        }

        if app.needs_redraw && !app.frame_pending {
            app.needs_redraw = false;
            app.draw(&qh);
        }

        if let Some(secs) = app.smoke_secs {
            if app.start.elapsed() >= Duration::from_secs(secs) {
                app.exit = true;
            }
        }

        if app.exit {
            if app.state.dirty {
                app.cfg.save();
            }
            let elapsed_secs = app.start.elapsed().as_secs_f32().max(0.001);
            return Ok(LoopStats {
                frames: app.frames,
                elapsed_secs,
                avg_fps: app.frames as f32 / elapsed_secs,
            });
        }
    }
}

/// Live Wayland application state driving `venu-core`'s [`NotchState`] and [`Painter`].
pub struct LinuxAppLoop {
    pub(super) registry_state: RegistryState,
    pub(super) seat_state: SeatState,
    pub(super) output_state: OutputState,
    pub(super) compositor: CompositorState,
    pub(super) layer_shell: LayerShell,
    pub(super) shm: Shm,

    pub(super) cfg: AppConfig,
    pub(super) state: NotchState,
    pub(super) painter: Painter,
    pub(super) renderer: LinuxRenderer,
    pub(super) menu: Option<MenuView>,

    pub(super) media: LinuxMediaProvider,
    pub(super) media_snapshot: MediaSnapshot,
    pub(super) media_art: Option<(u64, ImageData)>,
    pub(super) media_art_gen: u64,
    pub(super) notifications: LinuxNotificationProvider,
    /// Whether the current visit to the Notifications slide has already cleared
    /// the unread state. Reset when the slide leaves the screen, so one open
    /// clears the dot exactly once.
    pub(super) notif_slide_seen: bool,
    pub(super) webhook: Option<WebhookServer>,
    /// Discovery, sandboxed runs and the store of what every plugin said. The
    /// overlay only reads its snapshot; the host's thread owns the running.
    pub(super) plugin_host: PluginHost,
    /// The plugin whose slide is on screen, when one is: it paints over
    /// whatever built-in slide the carousel is seated on.
    pub(super) active_plugin_id: Option<PluginId>,
    /// What a press on each painted plugin button does, in paint order — the
    /// index is the `Hit::PluginAction` the painter highlights. Rebuilt with
    /// `plugin_action_rects` on every frame that draws the open panel.
    pub(super) plugin_actions: Vec<PluginActionRef>,
    /// The painted rect of each entry in `plugin_actions`, same order: the
    /// press target the cached action is attached to.
    pub(super) plugin_action_rects: Vec<Rect>,
    /// Last revision of the plugin store applied to the frame, so a reply that
    /// landed on the plugin worker repaints without diffing the store.
    pub(super) last_plugin_rev: u64,
    pub(super) usage_poller: Option<UsagePoller>,
    pub(super) last_usage_rev: u64,
    /// Background owner of the blocking system probes (UPower, sysinfo/NVML,
    /// `wpctl`, `kreadconfig6`). The UI thread only reads its snapshot.
    pub(super) system_poller: SystemPoller,
    /// Revision of the last system snapshot applied to `stats_view` /
    /// `toggle_states`.
    pub(super) last_system_rev: u64,
    /// `(want_stats, want_toggles)`: which blocking probes the current face
    /// draws. Pushed to the poller through [`gated_demand`], so the value here
    /// stays the face's own wish and is restored when the session unlocks.
    pub(super) system_demand: (bool, bool),
    /// The demand last handed to the poller (`system_demand` after the lock
    /// gate), so an unchanged push is skipped.
    pub(super) pushed_demand: (bool, bool),
    /// Whether the desktop session is locked, watched over D-Bus.
    pub(super) session_lock: SessionLock,
    /// Last lock state applied to the pollers, so a transition is handled once.
    pub(super) session_locked: bool,
    /// Enter/release hysteresis for window coverage: a window has to stay near
    /// before the notch folds and clearly leave before it unfolds.
    pub(super) coverage: retract::Coverage,
    /// Largest frame the surface painted while resting (unfolded). Satellites
    /// leave the scene the moment a fold starts, so their rects are gone by the
    /// time the fold needs to erase them — remembering the resting reach is what
    /// keeps a media pod from surviving as a ghost beside the tab.
    pub(super) resting_reach: Rect,
    /// Pokes the Wayland queue when the KWin watcher publishes a new window
    /// set, so a window sliding under the notch folds it within a frame.
    pub(super) wake: Arc<dyn Fn() + Send + Sync>,
    /// Cached "a meeting is on or starts soon" for pod visibility: refreshed by
    /// the slow poll, never by a frame.
    pub(super) calendar_pods: CalendarPodCache,
    pub(super) stats_view: StatsView,
    pub(super) audio: LinuxAudioControl,
    /// Envelope follower and sway clock for the live music wave; fed on the
    /// frame tick from the audio meter and written into `state.wave`.
    pub(super) wave_meter: WaveMeter,
    /// Set on each tick when real loudness is being followed, so the frame
    /// loop keeps sampling at display rate for as long as the wave may move.
    pub(super) wave_live: bool,
    pub(super) toggles: LinuxToggles,
    pub(super) toggle_states: ToggleStates,
    pub(super) clipboard: LinuxClipboard,
    /// One long-lived `wl-paste --watch` stream; `None` until the Clipboard
    /// slide is enabled. Creating it lazily keeps Settings/`--toggle`
    /// invocations from spawning a child they never use.
    pub(super) clipboard_watch: Option<clipboard::WatchHandle>,
    pub(super) clipboard_rx: Option<std::sync::mpsc::Receiver<String>>,
    pub(super) clipboard_history: Vec<String>,
    pub(super) control_ipc: Option<ControlServer>,
    pub(super) hotkeys: LinuxGlobalHotkeys,
    pub(super) tray: LinuxTrayIcon,
    pub(super) settings_child: Option<Child>,
    pub(super) config_path: PathBuf,
    pub(super) config_mtime: Option<SystemTime>,
    pub(super) wallpaper_image: Option<(String, ImageData)>,
    pub(super) last_wallpaper_path: String,
    pub(super) last_plasma_wallpaper: Option<PathBuf>,
    pub(super) adaptive_accent: Option<[f32; 4]>,
    pub(super) last_slow_poll: Instant,
    /// Last time the AI Usage slide asked for a repaint to refresh countdowns.
    pub(super) last_usage_repaint: Instant,
    /// Battery plug/unplug and low-charge toasts.
    pub(super) battery_watch: BatteryWatch,
    /// When the resting slide last changed, so the new face is written back to
    /// the config after a short quiet period instead of on every scroll.
    pub(super) config_save_due: Option<Instant>,
    /// Set whenever the runtime mutates `cfg` (click-through, tray reset, …)
    /// so the write-back below covers more than the resting slide.
    pub(super) config_dirty: bool,

    pub(super) exit: bool,
    pub(super) first_configure: bool,
    pub(super) pool: SlotPool,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) output_width: Option<u32>,
    /// Global logical origin of the layer surface, recomputed on every bind.
    ///
    /// Wayland does not report a surface's position, so this is derived from
    /// the output's `logical_position` and the alignment in
    /// `create_or_rebind_layer_surface`; the window-proximity test needs it to
    /// turn the notch's surface-local shape into global coordinates.
    pub(super) surface_origin: (i32, i32),
    pub(super) scale: i32,
    pub(super) start: Instant,
    pub(super) last_tick: Instant,
    pub(super) frames: u64,
    pub(super) frame_pending: bool,
    pub(super) needs_redraw: bool,

    pub(super) layer: Option<LayerSurface>,
    pub(super) blur_effect: Option<(ExtBackgroundEffectManagerV1, ExtBackgroundEffectSurfaceV1)>,
    pub(super) keyboard: Option<wl_keyboard::WlKeyboard>,
    pub(super) pointer: Option<wl_pointer::WlPointer>,
    /// Wayland drag-and-drop from file managers onto the notch.
    pub(super) dnd: dnd::DragDrop,
    pub(super) cursor: Option<(f32, f32)>,
    pub(super) left_down: bool,
    pub(super) right_down: bool,
    pub(super) modifiers: Modifiers,
    pub(super) scroll_accum: f32,
    pub(super) keyboard_interactivity: KeyboardInteractivity,

    pub(super) last_input_rects: Vec<(i32, i32, i32, i32)>,
    pub(super) last_blur_rects: Vec<(i32, i32, i32, i32)>,
    pub(super) fullscreen_monitor: Option<FullscreenMonitor>,
    pub(super) suppressed_by_fullscreen: bool,
    pub(super) smoke_secs: Option<u64>,

    pub(super) flash_clock: FlashClock,
    pub(super) flash_surface: FlashSurface,
    pub(super) last_flash_tick: Instant,
    pub(super) flash_enabled_wake: Arc<AtomicBool>,
    pub(super) selected_output: Option<wl_output::WlOutput>,
    pub(super) edge_overlay: EdgeOverlayManager,
    /// The `--output` override, kept for every later rebind: the CLI wins over
    /// `monitor_index` for the whole run, not just at startup.
    pub(super) monitor_name: Option<String>,
    /// Output name the layer surface is currently bound to, so a hotplug can
    /// tell "same monitor, ignore" from "that monitor is gone, move".
    pub(super) bound_output_name: Option<String>,
    /// `ext_background_effect_manager_v1`, bound once and reused for every
    /// new surface (null when the compositor does not offer blur).
    pub(super) blur_mgr: Option<ExtBackgroundEffectManagerV1>,
    /// Config changed in a way that needs a different surface (monitor or
    /// alignment). Handled in the loop, where the `QueueHandle` is at hand.
    pub(super) pending_rebind: bool,
    /// Bumped whenever the edge overlay's inputs changed (startup, rebind,
    /// hotplug, config reload). See `sync_edge_overlay_if_needed`.
    pub(super) overlay_sync_rev: u64,
    pub(super) last_overlay_sync_rev: u64,
    /// Last frame's painted bounds in buffer pixels, so shrinking content
    /// (a closing menu, a collapsing pill) is damaged and erased.
    pub(super) last_damage_px: Option<DamagePx>,
    /// Buffer size of the last frame; a change forces a full damage.
    pub(super) last_buffer_dims: (u32, u32),
    /// Full-buffer damage is owed: first frame, a rebind, or a fullscreen
    /// suppression transition left the surface in an unknown state.
    pub(super) force_full_damage: bool,
}

/// One frame of the Wayland hover rules, with no I/O, returning the expansion
/// target to hand to [`NotchState::tick`]: the dwell timer that turns
/// "resting on the pill" into "open", the click-held panel that only lets go
/// once the cursor has been on it and left, and the peek that says the pill is
/// about to open.
///
/// `on_target` is the pill or a pod, `over` also counts the open menu card,
/// and `hover_ok` is the user's settings gate (hover enabled, not paused,
/// not blocked, not suppressed by a full-screen app).
pub(super) fn step_hover(
    state: &mut NotchState,
    input: &InputConfig,
    collapse_delay: Duration,
    dt: f32,
    on_target: bool,
    over: bool,
    hover_ok: bool,
) -> f32 {
    // A delay the user set is a delay they get, and one left at zero opens as
    // soon as the cursor arrives.
    let delay_secs = input.hover_delay_ms.min(InputConfig::MAX_HOVER_DELAY_MS) as f32 / 1000.0;
    if on_target && hover_ok && !state.open_target {
        state.dwell += dt;
    } else {
        state.dwell = 0.0;
    }
    let hover_opens = hover_ok && on_target && state.dwell >= delay_secs;

    // A click-opened panel stays until the cursor has been on it and left
    // (when leaving closes it), so a shortcut can open it from anywhere
    // without it closing at once.
    if state.sticky && over {
        state.sticky_entered = true;
    }
    if state.sticky && state.sticky_entered && !over && input.close_on_leave {
        state.release_sticky();
    }

    // With "close when the cursor leaves" off, an open panel stays open until
    // Esc or a click elsewhere.
    let keep_open = state.open_target && !input.close_on_leave;
    let hover_hold =
        keep_open || (over && !state.hover_blocked && (state.open_target || hover_opens));

    let target_expand = state.set_hovered(hover_hold, collapse_delay);

    // The closed pill grows a touch under the cursor: it says "this opens",
    // and while the delay is counting down it says "about to". Only when hover
    // can actually open it.
    state.peeking = on_target && !state.open_target && !state.hover_blocked && hover_ok;

    target_expand
}

/// Where a carousel step lands in a deck of `len` slide slots, wrapping at both
/// ends.
///
/// The deck is the built-in slides followed by the live plugin slides, so its
/// length changes as plugins answer, fail and are switched off. Wrapping is
/// therefore defined on the length it is given, and a `current` left over from
/// a longer deck is folded back into range instead of running off it.
pub(super) fn step_carousel_index(current: usize, steps: i32, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let len = len as i64;
    let from = (current as i64).rem_euclid(len);
    (from + i64::from(steps)).rem_euclid(len) as usize
}

impl LinuxAppLoop {
    pub(super) fn current_shape(&self) -> NotchShape {
        scene::current_shape(&self.cfg, &self.state, self.width as f32)
    }

    /// The notch's visible rect in global logical compositor coordinates.
    ///
    /// `(left, top, right, bottom)`, shaped like the tuple
    /// [`crate::fullscreen::WindowRect::overlaps`] compares against: the shape
    /// is surface-local, so the surface's global origin is added here.
    pub(super) fn notch_global_rect(&self) -> (f64, f64, f64, f64) {
        let shape = self.current_shape();
        let (origin_x, origin_y) = self.surface_origin;
        (
            f64::from(origin_x) + f64::from(shape.left),
            f64::from(origin_y) + f64::from(shape.top),
            f64::from(origin_x) + f64::from(shape.right),
            f64::from(origin_y) + f64::from(shape.bottom),
        )
    }

    fn build_scene(&self, shape: &NotchShape) -> Scene {
        scene::build_scene(&self.cfg, &self.state, shape)
    }

    fn target_context(&self) -> TargetContext {
        let active_slide = self
            .cfg
            .notch
            .effective_slides()
            .get(self.state.active)
            .copied();
        let (shelf_pinned, shelf_recent) = if active_slide == Some(SlideKind::Shelf) {
            let snapshot = shelf::snapshot();
            (snapshot.pinned.len(), snapshot.recent.len())
        } else {
            (0, 0)
        };
        let notif_count = if active_slide == Some(SlideKind::Notifications) {
            notify::global_store().read().items.len()
        } else {
            0
        };
        TargetContext {
            shelf_pinned,
            shelf_recent,
            clipboard_count: self.clipboard_history.len(),
            status_items: self.cfg.status.items.len(),
            notif_count,
            media_has_session: self.media_snapshot.has_session,
        }
    }

    // -- plugins -------------------------------------------------------------

    /// The plugin half of the carousel: switched on, `Slide`-capable, and
    /// already answering with a pill.
    ///
    /// A plugin that has never replied has nothing to show, so it stays out of
    /// the deck until its first good answer arrives; a plugin that is failing
    /// keeps the stale answer it last gave and stays in.
    fn active_plugin_slide_ids(&self) -> Vec<PluginId> {
        if !self.cfg.plugins.enabled {
            return Vec::new();
        }
        let store = self.plugin_host.snapshot();
        let guard = store.read();
        guard
            .active_slide_plugins()
            .iter()
            .map(|record| record.id().clone())
            .collect()
    }

    /// The record of the plugin that owns the current slide, cloned out of the
    /// store.
    ///
    /// Cloned on purpose: the store is shared with the plugin worker, and a
    /// frame that paints while holding the read lock would stall every poll
    /// for as long as it takes to draw. One clone per painted plugin frame
    /// costs less than that contention.
    fn plugin_slide_record(&self) -> Option<PluginRecord> {
        if !self.cfg.plugins.enabled {
            return None;
        }
        let id = self.active_plugin_id.as_ref()?;
        let store = self.plugin_host.snapshot();
        let guard = store.read();
        guard.get(id).cloned()
    }

    /// Whether the face on screen is the plugin's rather than the built-in
    /// slide's.
    ///
    /// The same test [`Self::plugin_slide_record`] makes — switched on, owner
    /// present, record still in the store — plus the one case where the plugin
    /// slide does not claim the resting face: a split pill replaces it with its
    /// segments, so the plugin only owns the open panel then. Clone-free on
    /// purpose: this runs on every pointer motion.
    fn plugin_owns_face(&self) -> bool {
        if !self.cfg.plugins.enabled {
            return false;
        }
        let Some(id) = self.active_plugin_id.as_ref() else {
            return false;
        };
        let segments_showing =
            self.state.split[0].visible().is_some() || self.state.split[1].visible().is_some();
        if segments_showing && !self.state.is_open() {
            return false;
        }
        let store = self.plugin_host.snapshot();
        let known = store.read().get(id).is_some();
        known
    }

    /// Drop a plugin owner that switched off, left the deck or vanished.
    ///
    /// The built-in slide underneath it never moved, so clearing the owner and
    /// asking for one frame is enough to bring it back.
    fn prune_active_plugin(&mut self) {
        let Some(id) = self.active_plugin_id.clone() else {
            return;
        };
        if self.active_plugin_slide_ids().contains(&id) {
            return;
        }
        self.active_plugin_id = None;
        self.plugin_actions.clear();
        self.plugin_action_rects.clear();
        self.request_redraw();
    }

    /// Rebuild the press targets of the open plugin panel.
    ///
    /// The rects come from `layout_plugin_actions`, the same pass the painter
    /// draws from, so a press lands on the button it looks like. Nothing is
    /// pressable while the panel is closed, so the cache is emptied then.
    fn refresh_plugin_actions(&mut self, shape: NotchShape, view: Option<&PluginSlideView<'_>>) {
        self.plugin_actions.clear();
        self.plugin_action_rects.clear();
        if !self.state.is_open() {
            return;
        }
        let Some(view) = view else {
            return;
        };
        let body = slide_body(shape);
        for (rect, action_id) in layout_plugin_actions(body, view) {
            self.plugin_actions.push(PluginActionRef {
                plugin_id: view.id.clone(),
                action_id,
            });
            self.plugin_action_rects.push(rect);
        }
    }

    /// Advance the carousel by `steps`, across the built-in slides and then the
    /// live plugin slides.
    ///
    /// The two halves are one deck: scrolling past the last built-in slide
    /// lands on the first plugin, and stepping on from the last plugin wraps
    /// back to the first built-in. Landing on a built-in clears the plugin
    /// owner; landing on a plugin keeps `state.active` seated where it is (a
    /// plugin paints over the slot the carousel was already on) and switches
    /// the owner instead.
    pub(super) fn step_carousel(&mut self, steps: i32) {
        let builtins = self.cfg.notch.effective_slides().len();
        let plugins = self.active_plugin_slide_ids();
        // Nothing to tour, or nothing but the built-ins: keep the built-in
        // clamp, which is what tells the user where the ends of the deck are.
        if builtins == 0 || plugins.is_empty() {
            self.active_plugin_id = None;
            self.state.step_slide(steps, &self.cfg);
            return;
        }

        let current = match self.active_plugin_id.as_ref() {
            Some(id) => {
                builtins
                    + plugins
                        .iter()
                        .position(|live| live == id)
                        // A plugin that dropped out of the deck lands the step
                        // on the first one instead of nowhere.
                        .unwrap_or(0)
            }
            None => self.state.active.min(builtins - 1),
        };
        let next = step_carousel_index(current, steps, builtins + plugins.len());
        if next < builtins {
            self.active_plugin_id = None;
            self.state
                .step_slide(next as i32 - self.state.active as i32, &self.cfg);
        } else {
            // A plugin slide is not one of the persisted `active_slide` values,
            // so nothing here marks the config dirty: the caller's repaint is
            // what shows the new face.
            self.active_plugin_id = Some(plugins[next - builtins].clone());
        }
    }

    /// Act on a press on a plugin panel's button.
    ///
    /// `index` is the `Hit::PluginAction` the painter highlighted, so the press
    /// lands on the action that was drawn there; a stale index (the panel
    /// reflowed since the last frame) does nothing.
    pub(super) fn press_plugin_action(&mut self, index: u16) {
        let Some(action) = self.plugin_actions.get(index as usize).cloned() else {
            return;
        };
        match action.action_id.as_str() {
            // The error card's own two buttons are answered by the host, not
            // by the plugin: one retries now, the other switches it off.
            RETRY_ACTION => self
                .plugin_host
                .trigger_action(&action.plugin_id, "refresh"),
            DISABLE_ACTION => self.disable_plugin(&action.plugin_id),
            _ => self
                .plugin_host
                .trigger_action(&action.plugin_id, &action.action_id),
        }
    }

    /// Switch a plugin off from its own error card.
    ///
    /// Persisted the same way every other runtime config edit is: the loop's
    /// debounced save writes it, and the reload path in
    /// [`Self::refresh_slow_poll`] hands the new disabled list to the host.
    /// The slide goes at once, because there is nothing left to draw on it.
    fn disable_plugin(&mut self, id: &PluginId) {
        let raw = id.as_str().to_owned();
        if !self.cfg.plugins.disabled_ids.contains(&raw) {
            self.cfg.plugins.disabled_ids.push(raw);
        }
        self.plugin_host.update_config(
            self.cfg.plugins.disabled_ids.clone(),
            self.cfg.plugins.settings.clone(),
            self.cfg.language,
            self.cfg.notch.theme.label().to_owned(),
        );
        self.sync_plugin_pause();
        self.active_plugin_id = None;
        self.plugin_actions.clear();
        self.plugin_action_rects.clear();
        // `config_dirty` is the loop's "the config changed, write it back"
        // flag; the debounced save in the main loop picks it up.
        self.config_dirty = true;
    }

    /// The press target of one painted plugin button, if `(x, y)` is on it.
    ///
    /// The radius matches `paint_plugin_button`'s own corner rounding, so the
    /// press ripple sits on the button the way it does on a built-in one.
    fn plugin_action_at(&self, x: f32, y: f32) -> Option<layout::Target> {
        self.plugin_action_rects
            .iter()
            .enumerate()
            .find(|(_, rect)| rect.contains(x, y))
            .map(|(index, rect)| {
                layout::Target::rect(
                    layout::Hit::PluginAction(index as u16),
                    *rect,
                    (rect.height() * 0.3).min(8.0),
                )
            })
    }

    /// Keep the fold decision current between frames.
    ///
    /// Every other source of change (windows moving, full-screen toggling)
    /// arrives on a background thread, and a resting notch draws nothing, so
    /// without this the fold would only start on the next unrelated repaint.
    /// `hovered` is false here on purpose: this pass only decides whether a
    /// frame is needed, and the frame re-decides with the real cursor.
    fn poll_fold(&mut self) {
        let decision = self.decide_fold(Instant::now(), false);
        if self.coverage.is_settling() || decision.fold != self.state.fold {
            self.needs_redraw = true;
        }
    }

    /// Gather this frame's fold inputs.
    ///
    /// Full-screen state and window geometry come from the KWin watcher, the
    /// coverage hysteresis absorbs windows being dragged around, and the rest
    /// is already on this struct. Pure apart from `coverage` and the notify
    /// store read, so the decision itself stays unit-tested in `venu-core`.
    fn decide_fold(&mut self, now: Instant, on_target: bool) -> retract::Decision {
        let (fullscreen, report) = match self.fullscreen_monitor.as_ref() {
            Some(monitor) => (monitor.is_fullscreen(), monitor.windows()),
            None => (false, WindowReport::default()),
        };

        // A script that cannot read frame geometry must not be read as "no
        // window is near the notch": that would silently disable the feature.
        let covered = if report.geometry_available {
            let windows: Vec<(f64, f64, f64, f64)> = report
                .windows
                .iter()
                .map(|w| (w.x, w.y, w.width, w.height))
                .collect();
            // `notch_global_rect` speaks (left, top, right, bottom) because
            // that is what the geometry maths elsewhere wants; coverage works
            // in (x, y, w, h).
            let (left, top, right, bottom) = self.notch_global_rect();
            self.coverage.sample(
                now,
                (left, top, right - left, bottom - top),
                &windows,
                &self.cfg.notch.retract,
            )
        } else {
            self.coverage.reset();
            false
        };

        let toast = toast_keeps_the_notch_open(
            notify::global_store().read().active_toast.is_some(),
            self.state.toast_progress.value,
        );
        let engaged = self.state.pinned
            || self.state.sticky
            || self.state.editing
            || self.state.badge_time > 0.0
            || self.menu.as_ref().is_some_and(|menu| !menu.closing);

        retract::decide(
            &self.cfg.notch.retract,
            retract::Signals {
                fullscreen,
                covered,
                hovered: on_target,
                engaged,
                toast,
                locked: self.session_locked,
                expand: self.state.expand.value,
                allow_hover_fullscreen: self.cfg.notch.input.hover_in_fullscreen,
            },
        )
    }

    /// Arm or disarm the one-second wake thread.
    ///
    /// `blocking_dispatch` returns only on compositor traffic, so an idle
    /// session that started before plasmashell would never call
    /// [`Self::poll_platform`] again and a tray that failed its first
    /// registration would stay absent for the whole process. Keeping the wake
    /// alive while [`LinuxTrayIcon::needs_registration`] is true makes the
    /// tray retry off the idle tick; the moment the handle exists (and no
    /// scheduled flash needs the wake) it is switched back off, so a resting
    /// session still idles at zero wakes.
    fn sync_wake_enabled(&self) {
        self.flash_enabled_wake.store(
            self.cfg.flash.enabled || self.tray.needs_registration(),
            Ordering::Relaxed,
        );
    }

    fn poll_platform(&mut self) {
        let mut changed = false;

        // A dropped `text/uri-list` is read on its own thread; apply it here.
        if let Some(paths) = self.dnd.take_dropped() {
            changed |= self.apply_dropped_paths(&paths);
        }

        self.notifications.poll();
        let events = self.notifications.drain_events();
        if !events.is_empty() {
            let toast_dur = self.cfg.notch.notifications.toast_duration_secs;
            let store = notify::global_store();
            let mut guard = store.write();
            for event in events {
                // Native desktop notifications are never filtered by the
                // webhook allow-list: that list exists to mute chatty scripts,
                // not the user's own apps. Upstream enforces the same split
                // (`native_notifications_are_not_filtered_by_webhook_app_rules`).
                // The store keys the row by the server id, so a `replaces_id`
                // update lands on the existing row and only a new one toasts.
                changed |= guard.apply_native_event(event, toast_dur);
            }
        }

        // Opening the Notifications slide is what "seen" means: clear the unread
        // dot once per open, not on every frame while the panel stays up.
        let notif_visible = self.state.is_open()
            && self.cfg.notch.effective_slides().get(self.state.active)
                == Some(&SlideKind::Notifications);
        if notif_visible {
            if !self.notif_slide_seen {
                self.notif_slide_seen = true;
                let store = notify::global_store();
                let mut guard = store.write();
                if guard.unread_count() > 0 {
                    guard.mark_all_read();
                    changed = true;
                }
            }
        } else {
            self.notif_slide_seen = false;
        }

        if let Some(ref webhook) = self.webhook {
            let events = webhook.drain_events();
            if !events.is_empty() {
                for event in events {
                    match event {
                        WebhookEvent::Notification {
                            app,
                            title,
                            body,
                            level,
                            duration,
                            ..
                        } => {
                            notify::global_store().write().push(
                                &app,
                                &title,
                                &body,
                                level,
                                duration,
                                &self.cfg.notch.notifications.allowed_apps,
                            );
                        }
                        WebhookEvent::Activity { app, state, .. } => match state {
                            ActivityState::Start => notify::start_activity(&app),
                            ActivityState::Stop => notify::stop_activity(&app),
                        },
                        WebhookEvent::Usage {
                            provider,
                            context_used_pct,
                            cost_usd,
                            rate_5h_pct,
                            rate_5h_resets_at,
                            rate_7d_pct,
                            rate_7d_resets_at,
                            updated_at_secs,
                        } => {
                            notify::update_provider_from_hook(
                                provider.as_deref().unwrap_or("claude"),
                                UsageSnapshot {
                                    context_used_pct,
                                    cost_usd,
                                    rate_5h_pct,
                                    rate_5h_resets_at,
                                    rate_7d_pct,
                                    rate_7d_resets_at,
                                    updated_at_secs,
                                },
                            );
                        }
                        WebhookEvent::PluginPush { id, response } => {
                            // The path was validated by the server; parsing
                            // again here is what turns the id back into the
                            // typed key the store is keyed by.
                            if let Ok(pid) = PluginId::parse(&id) {
                                // A push may carry a toast: raise it through the
                                // same store native and webhook toasts use, so
                                // there is one toast pipeline and one place the
                                // allow-list applies.
                                if let Some(toast) = &response.toast {
                                    let secs = toast
                                        .duration_ms
                                        .map(|ms| (ms as f32 / 1000.0).clamp(1.0, 30.0))
                                        .unwrap_or(
                                            self.cfg.notch.notifications.toast_duration_secs,
                                        );
                                    // The plugin's own name reads better than its
                                    // id in the notification row; a push from a
                                    // plugin that is not installed falls back to
                                    // the id it claimed.
                                    let source = self.plugin_host.snapshot();
                                    let app = source
                                        .read()
                                        .get(&pid)
                                        .map(|record| {
                                            record
                                                .manifest
                                                .name
                                                .resolve(self.cfg.language)
                                                .to_owned()
                                        })
                                        .unwrap_or_else(|| id.clone());
                                    notify::global_store().write().push(
                                        &app,
                                        &toast.title,
                                        &toast.body,
                                        NotificationLevel::Info,
                                        secs,
                                        &self.cfg.notch.notifications.allowed_apps,
                                    );
                                }
                                self.plugin_host.apply_push(&pid, *response);
                            }
                        }
                    }
                }
                changed = true;
            }
        }

        while let Some(cmd) = self.control_ipc.as_mut().and_then(|s| s.poll_command()) {
            match cmd {
                ControlCommand::Toggle => {
                    self.state.toggle_open();
                    changed = true;
                }
                ControlCommand::ClickThrough => {
                    self.cfg.notch.click_through = !self.cfg.notch.click_through;
                    self.state.dirty = true;
                    self.config_dirty = true;
                    self.state.flash_click_through();
                    self.tray.set_click_through(self.cfg.notch.click_through);
                    changed = true;
                }
                ControlCommand::Settings => {
                    self.open_settings();
                }
                ControlCommand::RefreshUsage => {
                    if let Some(poller) = &self.usage_poller {
                        poller.trigger_refresh();
                    }
                }
                ControlCommand::NotifyTest => {
                    // Settings runs in its own process, so its button cannot
                    // reach this store: it asks the overlay to raise the toast.
                    let duration = self.cfg.notch.notifications.toast_duration_secs;
                    let store = notify::global_store();
                    crate::ipc::push_test_notification(
                        &mut store.write(),
                        self.cfg.language,
                        duration,
                    );
                    changed = true;
                }
                ControlCommand::NotifyClear => {
                    let store = notify::global_store();
                    crate::ipc::clear_notifications(&mut store.write());
                    self.state.selected_notification_id = None;
                    self.state.dirty = true;
                    changed = true;
                }
                ControlCommand::NotifyStatus => {
                    let item_count = notify::global_store().read().items.len();
                    let status = crate::ipc::NotifyStatus::now(
                        self.notifications.is_supported(),
                        self.cfg.notch.notifications.enabled,
                        item_count,
                    );
                    if let Err(err) = crate::ipc::write_notify_status(&status) {
                        eprintln!("[venu-notify] failed to publish notification status: {err}");
                    }
                }
                ControlCommand::PluginsReload => {
                    // A re-scan is the answer to "I just dropped a plugin
                    // directory in": the worker rescans and publishes the new
                    // manifest set, and the revision check below repaints.
                    self.plugin_host.reload();
                    changed = true;
                }
            }
        }

        while let Some(id) = self.hotkeys.poll_triggered() {
            match id {
                0 => self.state.toggle_open(),
                1 => {
                    self.cfg.notch.click_through = !self.cfg.notch.click_through;
                    self.state.dirty = true;
                    self.config_dirty = true;
                    self.state.flash_click_through();
                }
                2 => {
                    if self.state.hover_paused() {
                        self.state.pause_hover(None);
                    } else {
                        self.state.pause_hover(Some(Duration::from_secs(300)));
                    }
                }
                _ => {}
            }
            changed = true;
        }

        while let Some(action) = self.tray.poll_action() {
            match action {
                TrayAction::OpenNotch => {
                    self.state.toggle_open();
                    changed = true;
                }
                TrayAction::OpenSettings => {
                    self.open_settings();
                }
                TrayAction::TogglePin => {
                    self.state.toggle_pinned();
                    self.tray.set_pinned(self.state.pinned);
                    changed = true;
                }
                TrayAction::ToggleClickThrough => {
                    self.cfg.notch.click_through = !self.cfg.notch.click_through;
                    self.state.dirty = true;
                    self.config_dirty = true;
                    self.state.flash_click_through();
                    self.tray.set_click_through(self.cfg.notch.click_through);
                    changed = true;
                }
                TrayAction::ResetControls => {
                    self.cfg.notch.input.reset_behaviour();
                    self.cfg.notch.click_through = false;
                    self.cfg.notch.enabled = true;
                    self.cfg.save();
                    self.tray.set_click_through(false);
                    self.state.dirty = true;
                    changed = true;
                }
                TrayAction::Quit => {
                    self.exit = true;
                }
            }
        }
        // Registration happens inside the poll above; re-evaluate the wake
        // now so a tray that just came up stops the idle tick, and one that
        // is still missing keeps it.
        self.sync_wake_enabled();

        let snap = self.media.snapshot();
        if snap != self.media_snapshot {
            self.media_snapshot = snap;
            changed = true;
        }
        let art_gen = self.media.art_generation();
        if art_gen != self.media_art_gen {
            self.media_art_gen = art_gen;
            self.media_art = self.media.artwork().map(|img| (art_gen, img));
            changed = true;
        }

        let rev = notify::provider_usage_revision();
        if rev != self.last_usage_rev {
            self.last_usage_rev = rev;
            changed = true;
        }

        // A poll, a push, a rescan or a failure all land on the plugin worker.
        // One counter says whether any of it touched something the notch draws;
        // a plugin that left the deck takes its slide with it.
        let plugin_rev = self.plugin_host.revision();
        if plugin_rev != self.last_plugin_rev {
            self.last_plugin_rev = plugin_rev;
            self.prune_active_plugin();
            changed = true;
        }

        // Tell the poller which faces are on screen (it drops to the idle
        // cadence and skips the probes nothing draws), then pick up whatever it
        // has published since the last frame.
        self.system_demand = self.face_demand();
        let locked = self.session_lock.is_locked();
        if self.apply_session_lock(locked) {
            changed = true;
        }
        let demand = gated_demand(locked, self.system_demand);
        if demand != self.pushed_demand {
            self.pushed_demand = demand;
            self.system_poller.set_demand(demand.0, demand.1);
        }
        if self.apply_system_snapshot() {
            changed = true;
        }

        if self.last_slow_poll.elapsed() >= SLOW_POLL_INTERVAL && self.refresh_slow_poll() {
            changed = true;
        }

        if changed {
            self.request_redraw();
        }
    }

    /// Keep the clipboard history fed without polling the selection every
    /// second: one `wl-paste --watch` child streams every change. When the
    /// watcher is unavailable (no wl-clipboard), fall back to the bounded
    /// synchronous read.
    fn refresh_clipboard(&mut self) -> bool {
        if !self.cfg.notch.clipboard.enabled {
            self.clipboard_watch = None;
            self.clipboard_rx = None;
            return false;
        }

        if self.clipboard_watch.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            let handle = clipboard::start_watch(move |text| {
                let _ = tx.send(text);
            });
            if handle.is_available() {
                self.clipboard_rx = Some(rx);
            }
            self.clipboard_watch = Some(handle);
        }

        let mut incoming = Vec::new();
        if let Some(rx) = &self.clipboard_rx {
            while let Ok(text) = rx.try_recv() {
                incoming.push(text);
            }
        } else if let Some(text) = self.clipboard.read_text() {
            incoming.push(text);
        }

        let mut changed = false;
        let limit = self
            .cfg
            .notch
            .clipboard
            .max_items
            .clamp(1, ClipboardConfig::MAX) as usize;
        for text in incoming {
            let trimmed = text.trim();
            if trimmed.is_empty()
                || self.clipboard_history.first().map(String::as_str) == Some(text.as_str())
            {
                continue;
            }
            self.clipboard_history.retain(|item| item != &text);
            self.clipboard_history.insert(0, text);
            self.clipboard_history.truncate(limit);
            changed = true;
        }
        changed
    }

    fn refresh_slow_poll(&mut self) -> bool {
        self.last_slow_poll = Instant::now();
        let mut changed = false;

        // Live usage countdowns (`1h 29m`) drift between polls; repaint the
        // Usage slide every ~15s while it is the visible face (open panel or
        // resting pill) so they never look frozen.
        let usage_visible =
            self.cfg.notch.effective_slides().get(self.state.active) == Some(&SlideKind::Usage);
        if usage_visible && self.last_usage_repaint.elapsed() >= USAGE_REPAINT_INTERVAL {
            self.last_usage_repaint = Instant::now();
            changed = true;
        }

        if let Some(child) = &mut self.settings_child {
            if let Ok(Some(_)) = child.try_wait() {
                self.settings_child = None;
            }
        }

        let current_mtime = std::fs::metadata(&self.config_path)
            .and_then(|m| m.modified())
            .ok();
        if current_mtime != self.config_mtime {
            self.config_mtime = current_mtime;
            let reloaded = AppConfig::load();
            if reloaded != self.cfg {
                let previous_target = (self.cfg.notch.align, self.cfg.notch.monitor_index);
                self.cfg = reloaded;
                // A different monitor or alignment needs a different surface;
                // the loop does the rebind where the queue handle is at hand.
                if (self.cfg.notch.align, self.cfg.notch.monitor_index) != previous_target {
                    self.pending_rebind = true;
                }
                calendar::configure(
                    &self.cfg.notch.calendar.source,
                    self.cfg.notch.calendar.refresh_mins,
                );
                self.notifications
                    .set_enabled(self.cfg.notch.notifications.enabled);
                self.notifications.set_toast_duration_secs(
                    self.cfg.notch.notifications.toast_duration_secs.max(1.0) as u64,
                );
                if let Some(webhook) = &self.webhook {
                    webhook.update_allowed_apps(self.cfg.notch.notifications.allowed_apps.clone());
                }
                if let Some(poller) = &self.usage_poller {
                    poller.update_config(&self.cfg.notch.usage);
                }
                self.tray.set_click_through(self.cfg.notch.click_through);
                self.tray.set_language(self.cfg.language);
                // Plugins are configured from the same file: hand the worker
                // the new disabled list, settings and language, then let the
                // master switch move the pause flag. A slide whose plugin is
                // gone or switched off has nothing left to draw.
                self.plugin_host.update_config(
                    self.cfg.plugins.disabled_ids.clone(),
                    self.cfg.plugins.settings.clone(),
                    self.cfg.language,
                    self.cfg.notch.theme.label().to_owned(),
                );
                self.sync_plugin_pause();
                self.prune_active_plugin();
                // A reload can turn the scheduled flash on or off; the tray's
                // registration state is part of the same decision.
                self.sync_wake_enabled();
                self.state.clamp_active(&self.cfg);
                let (new_w, new_h) = compute_surface_size(&self.cfg, self.output_width);
                if new_w != self.width || new_h != self.height {
                    if let Some(layer) = self.layer.as_ref() {
                        layer.set_size(new_w, new_h);
                        layer.commit();
                    }
                }
                // The edge overlay draws from the same config: a reload has to
                // reach it on the next pass, and only then.
                self.overlay_sync_rev = self.overlay_sync_rev.wrapping_add(1);
                self.state.dirty = true;
                changed = true;
            }
        }

        // The wallpaper preview and the adaptive accent merge read Plasma's
        // config and decode an image; a locked session shows none of it, so the
        // whole pass waits for the unlock and picks up whatever changed then.
        if !self.session_locked && self.refresh_wallpaper_and_accent() {
            changed = true;
        }

        if self.refresh_clipboard() {
            changed = true;
        }

        // The calendar pod's answer is derived from a sorted, cloned event
        // list, so it is refreshed here on the one-second cadence rather than
        // on every frame the resting pill draws. A config reload above has
        // already applied a new `calendar_lead_mins`, so this picks it up in
        // the same pass.
        if self
            .calendar_pods
            .refresh(self.cfg.notch.pods.calendar_lead_mins)
        {
            changed = true;
        }

        changed
    }

    /// Which of the blocking system probes the visible face actually draws.
    ///
    /// The Stats slide is the only thing that shows CPU/RAM/GPU and the Controls
    /// slide the only one that shows the mute/dark switches, so each probe is
    /// only worth running while its slide is on screen: the open panel, the
    /// resting pill, or one of the split-pill segments. Everything else rides
    /// the idle cadence and only keeps the battery reading fresh.
    ///
    /// This is the face's wish, before the session-lock gate
    /// ([`gated_demand`]); it is kept so unlocking can restore exactly it.
    fn face_demand(&self) -> (bool, bool) {
        let slides = self.cfg.notch.effective_slides();
        let faces = [
            slides.get(self.state.active).copied(),
            self.state.split[0].visible(),
            self.state.split[1].visible(),
        ];
        let want_stats = faces.iter().flatten().any(|kind| *kind == SlideKind::Stats);
        let want_toggles = faces
            .iter()
            .flatten()
            .any(|kind| *kind == SlideKind::Controls);
        (want_stats, want_toggles)
    }

    /// Applies a lock-state transition to the background pollers.
    ///
    /// Locked, nothing is on screen: the system poller gets no demand (it keeps
    /// only the battery reading, which the idle cadence already covers) and the
    /// usage poller stops spawning `codexbar`. Unlocking pushes the demand the
    /// visible face asks for and asks both for one immediate sample, so the
    /// notch comes back with live numbers instead of the ones from before the
    /// lock screen.
    ///
    /// Returns whether the pollers were told anything new.
    fn apply_session_lock(&mut self, locked: bool) -> bool {
        if locked == self.session_locked {
            return false;
        }
        self.session_locked = locked;
        if let Some(poller) = &self.usage_poller {
            poller.set_paused(locked);
            if !locked {
                poller.trigger_refresh();
            }
        }
        // A locked session shows nothing, so nothing a plugin does may reach
        // the screen: pausing the host stops the polling without tearing down
        // the plugins or their last answers.
        self.sync_plugin_pause();
        let demand = gated_demand(locked, self.system_demand);
        self.pushed_demand = demand;
        self.system_poller.set_demand(demand.0, demand.1);
        if !locked {
            self.system_poller.request_full_sample();
        }
        true
    }

    /// Tell the plugin host whether it may run anything.
    ///
    /// Paused is "the session is locked" or "the user switched plugins off",
    /// whichever comes first; the store and the discovered plugins stay.
    fn sync_plugin_pause(&self) {
        self.plugin_host
            .set_paused(self.session_locked || !self.cfg.plugins.enabled);
    }

    /// Merges the poller's latest snapshot into the paint inputs.
    ///
    /// Returns whether anything the notch draws changed. `keep-awake` stays
    /// local on purpose: it is a cookie this process owns, not a probe.
    fn apply_system_snapshot(&mut self) -> bool {
        let revision = self.system_poller.revision();
        if revision == self.last_system_rev {
            return false;
        }
        self.last_system_rev = revision;
        let snapshot = self.system_poller.snapshot();
        let mut changed = false;

        if let Some(mut stats) = snapshot.stats_view {
            if let Some(power) = snapshot.power_state {
                stats.power_value = scene::format_power_value(power);
            }
            if stats != self.stats_view {
                self.stats_view = stats;
                changed = true;
            }
        }

        // Power alerts are independent of the Stats face: the charger going in
        // or out matters whatever the notch is showing.
        if let Some(power) = snapshot.power_state {
            if let Some(pct) = power.battery_percent {
                let reading = Reading {
                    on_ac: power.on_ac,
                    pct,
                };
                if let Some((title, body, level)) = self.battery_watch.observe(
                    &self.cfg.notch.battery,
                    self.cfg.language,
                    reading,
                    Instant::now(),
                ) {
                    let secs = self.cfg.notch.notifications.toast_duration_secs;
                    notify::global_store()
                        .write()
                        .push("Battery", &title, &body, level, secs, &[]);
                    changed = true;
                }
            }
        }

        // A probe with no answer must not wipe a value the UI already shows
        // (a click sets one of these before the poller has re-read it).
        let next = ToggleStates {
            mic: snapshot.mic.or(self.toggle_states.mic),
            sound: snapshot.sound.or(self.toggle_states.sound),
            dark: snapshot.dark.or(self.toggle_states.dark),
            awake: self.toggles.is_keep_awake(),
        };
        if next != self.toggle_states {
            self.toggle_states = next;
            changed = true;
        }

        changed
    }

    fn is_animating(&self, target_expand: f32) -> bool {
        // The dwell timer and the collapse delay are time, not position: the
        // frame loop has to keep going while either is in flight even if the
        // cursor never moves again.
        let hover_pending = self.state.dwell > 0.0 && !self.state.open_target;
        self.state.expand.velocity.abs() > 0.0
            || (self.state.expand.value - target_expand).abs() > 0.001
            || hover_pending
            || self.state.collapse_pending()
            || self.state.toast_progress.velocity.abs() > 0.0
            || self.state.toast_up
            || self.state.carousel.velocity.abs() > 0.0
            || self.state.peek.velocity.abs() > 0.0
            || self.state.retract.velocity.abs() > 0.0
            || self.state.wake.velocity.abs() > 0.0
            || self.state.bloom > 0.0
            || self.state.hot_amount.velocity.abs() > 0.0
            || self.state.split[0].presence.velocity.abs() > 0.0
            || self.state.split[1].presence.velocity.abs() > 0.0
            || self.state.pods[0].presence.velocity.abs() > 0.0
            || self.state.pods[1].presence.velocity.abs() > 0.0
            || self.state.press.is_some()
            || self.state.badge_time > 0.0
            || self.state.effect_time.is_some()
            || self.state.editing
            || self.wave_live
            || self.menu.is_some()
            || self.painter.take_motion() == Motion::Continuous
    }

    /// Whether the equaliser is drawn somewhere right now: a media pod, a
    /// split-pill media segment, the media face on the resting pill, or the
    /// open Now Playing panel.
    fn wave_on_screen(&self, scene: &Scene) -> bool {
        let pod = scene
            .pods
            .iter()
            .flatten()
            .any(|pod| pod.kind == layout::PodKind::Media && pod.alpha > 0.01);
        let segment = scene
            .segments
            .iter()
            .flatten()
            .any(|segment| segment.kind == SlideKind::Media && segment.alpha > 0.01);
        pod || segment
            || self.cfg.notch.effective_slides().get(self.state.active) == Some(&SlideKind::Media)
    }

    /// Advance the equaliser on the frame's own clock — no extra timer.
    ///
    /// The bars follow the meter's block RMS through the Windows build's
    /// ballistics; with nothing playing (or no meter) the envelope falls to
    /// rest, which is also what keeps the pill still and the loop idle.
    fn step_wave(&mut self, dt: f32, scene: &Scene) {
        self.wave_live = self.cfg.notch.media.live_wave
            && self.media_snapshot.is_playing
            && self.wave_on_screen(scene);
        let peak = if self.wave_live {
            // A missing meter is silence to the envelope, never a reason to
            // animate a wave that is not backed by sound.
            Some(self.audio.peak_level().unwrap_or(0.0))
        } else {
            None
        };
        self.state.wave = self.wave_meter.tick(peak, dt);
    }

    fn step_and_paint(&mut self, qh: &QueueHandle<Self>) -> bool {
        let now = Instant::now();
        let dt = now
            .duration_since(self.last_tick)
            .as_secs_f32()
            .clamp(0.0, 0.05);
        self.last_tick = now;

        timer::tick(
            &self.cfg.notch.timer,
            self.cfg.notch.notifications.toast_duration_secs,
        );
        notify::global_store().write().tick(dt);
        self.state.clamp_active(&self.cfg);

        let slides = self.cfg.notch.effective_slides();
        let shelf_in_deck = slides.contains(&SlideKind::Shelf);
        let shelf_shown =
            self.state.is_open() && slides.get(self.state.active) == Some(&SlideKind::Shelf);
        shelf::sync(&self.cfg.notch.shelf, shelf_in_deck, shelf_shown);

        let shape = self.current_shape();
        // Hit testing follows the *visual* silhouette: folded, only the tab is
        // reachable, which is exactly what lets hover bring the notch back.
        let hit_shape = retract::view(&self.cfg, &self.state, &shape)
            .visual
            .inset(-HOVER_SLOP);
        let scene = self.build_scene(&shape);

        let on_pill = self.cursor.is_some_and(|(x, y)| hit_shape.contains(x, y));
        let on_pod = self.cursor.and_then(|(x, y)| scene::pod_at(&scene, x, y));
        let on_target = on_pill || on_pod.is_some();
        let menu_up = self.menu.as_ref().is_some_and(|m| !m.closing);
        let on_menu = menu_up
            && self
                .cursor
                .is_some_and(|(x, y)| self.menu.as_ref().is_some_and(|m| m.rect.contains(x, y)));
        let over = on_target || on_menu;

        if !over {
            self.state.hover_blocked = false;
        }

        let fold = self.decide_fold(now, on_target);
        let hover_ok = self.cfg.notch.input.open_with.hovers()
            && !menu_up
            && !self.state.hover_paused()
            && !self.state.hover_blocked
            // Folded away, hover may only reveal the notch when the user
            // allowed it over a full-screen app; otherwise the tab waits for a
            // click. `Covered` always reveals.
            && (!fold.fold.is_folded() || fold.hover_reveals);

        let collapse_delay = Duration::from_millis(self.cfg.notch.collapse_delay_ms as u64);
        let target_expand = step_hover(
            &mut self.state,
            &self.cfg.notch.input,
            collapse_delay,
            dt,
            on_target,
            over,
            hover_ok,
        );

        // The notification store expires a toast from its own `tick`, which only
        // runs while frames are drawn. Telling the state whether a toast is up
        // does two things at once: the pill grows and shrinks instead of
        // popping, and `is_animating` keeps frames coming for the toast's whole
        // lifetime — without that, a resting toast froze on screen forever.
        self.state
            .set_toast_up(notify::global_store().read().active_toast.is_some());
        self.state.tick(&self.cfg, target_expand, dt);

        // While the cursor is on the tab and hover is allowed to reveal, the
        // fold releases as soon as the dwell has actually opened the panel:
        // the tab swells first, then the silhouette blooms back as the panel
        // grows. Releasing on mere hover would skip the wake and flicker.
        let applied = if fold.fold.is_folded() && fold.hover_reveals && self.state.open_target {
            Fold::None
        } else {
            fold.fold
        };
        let was_folded = self.state.fold.is_folded();
        self.state.set_fold(applied);
        if fold_transition_needs_full_damage(was_folded, applied.is_folded()) {
            // The previous frame was drawn in the other layout; a full repaint
            // is cheaper than proving every stale rect is covered.
            self.force_full_damage = true;
            self.last_damage_px = None;
            self.needs_redraw = true;
        }
        self.state
            .retract_tick(&self.cfg, on_target && applied.is_folded(), dt);
        let view = retract::view(&self.cfg, &self.state, &shape);

        // Only the silent mode empties the surface once the fold has landed;
        // otherwise the tab stays, and it stays clickable.
        let hidden = fold.hidden && view.amount >= 0.995;
        if hidden != self.suppressed_by_fullscreen {
            self.suppressed_by_fullscreen = hidden;
            self.force_full_damage = true;
            self.last_damage_px = None;
            self.needs_redraw = true;
        }

        let resting = target_expand == 0.0
            && self.state.expand.value <= 0.02
            && self.state.toast_progress.value <= 0.01;
        // A folded notch never seats a pod: it would be painted and then have to
        // be un-painted, which is exactly the ghost class of bug.
        let wanted_pods = if resting && !self.state.fold.is_folded() {
            let slides = self.cfg.notch.effective_slides();
            let on_pill = [
                slides.get(self.state.active).copied(),
                self.state.split[0].shown,
                self.state.split[1].shown,
            ];
            let live = PodCandidates {
                agent: notify::has_activity(),
                timer: timer::view(&self.cfg.notch.timer).running,
                // Cached by the slow poll: deriving it here filtered and
                // cloned the whole upcoming-event list once per frame.
                calendar: self.calendar_pods.upcoming(),
                media: self.media_snapshot.has_session && !self.media_snapshot.title.is_empty(),
            };
            layout::wanted_pods(&self.cfg.notch.pods, live, &on_pill)
        } else {
            [None, None]
        };
        self.state.step_pods(wanted_pods, dt);
        self.step_wave(dt, &scene);

        // Update hover target highlight when expanded.
        if self.state.is_open() && !menu_up {
            self.state.hot = self.cursor.and_then(|(x, y)| self.target_at(shape, x, y));
        } else {
            self.state.hot = None;
        }

        if let Some(mut menu) = self.menu.take() {
            if menu.step(self.cursor, dt) {
                self.menu = Some(menu);
            }
        }
        self.sync_keyboard_interactivity();

        let shape = self.current_shape();
        let scene = self.build_scene(&shape);
        // Folded, nothing but the tab exists to the input region or the blur:
        // the pods and the menu are inside the squash, not on the desktop.
        // The tab's own region is grown by a hair — a 6 px strip is otherwise
        // a pixel hunt with a mouse — while staying far smaller than the old
        // pill so full-screen content keeps its clicks.
        let no_scene = Scene::default();
        let folded = view.amount > 0.001;
        let input_shape = if folded {
            view.visual.inset(-TAB_INPUT_SLOP)
        } else {
            view.visual
        };
        self.update_regions(qh, &input_shape, if folded { &no_scene } else { &scene });

        // The plugin slide this frame draws, if any: one cloned record, so the
        // store's read lock is gone before a single pixel is painted and a
        // plugin poll is never waiting on a frame. `plugin_owns_face` is the
        // same test the hit-testing uses, so the painted face and the targets
        // it answers for can never disagree.
        let plugin_record = if folded || !self.plugin_owns_face() {
            None
        } else {
            self.plugin_slide_record()
        };
        let plugin_slide = plugin_record.as_ref().map(|record| PluginSlideView {
            id: record.id(),
            title: record.manifest.name.resolve(self.cfg.language),
            icon: record
                .manifest
                .icon
                .as_deref()
                .and_then(IconKind::from_name),
            response: record.snapshot.as_ref(),
            last_error: record.last_error.as_deref(),
            consecutive_failures: record.consecutive_failures,
        });
        // The same layout pass the painter draws from, so a press lands on the
        // button it looks like. Rebuilt every frame the panel is up.
        self.refresh_plugin_actions(shape, plugin_slide.as_ref());

        let inputs = PaintInputs {
            media: if self.media_snapshot.has_session {
                Some(&self.media_snapshot)
            } else {
                None
            },
            media_art: self.media_art.as_ref().map(|(gen, img)| (*gen, img)),
            wallpaper: self
                .wallpaper_image
                .as_ref()
                .map(|(path, img)| (path.as_str(), img)),
            stats: Some(&self.stats_view),
            toggles: self.toggle_states,
            clipboard_latest: self.clipboard_history.first().map(String::as_str),
            clipboard_history: &self.clipboard_history,
            menu: self.menu.as_ref(),
            clock_override: None,
            // A plugin owns the resting pill and the open panel when one is on
            // screen; every other face is the built-in one.
            plugin_slide,
        };

        let scale_i = self.scale.max(1);
        let buf_w = self.width.saturating_mul(scale_i as u32).max(1);
        let buf_h = self.height.saturating_mul(scale_i as u32).max(1);
        let scale = scale_i as f32;
        if self.suppressed_by_fullscreen {
            self.renderer.begin_frame(buf_w, buf_h, scale);
            self.renderer.clear([0.0, 0.0, 0.0, 0.0]);
            self.renderer.end_frame();
        } else {
            self.painter.paint(
                &mut self.renderer,
                PaintArgs {
                    width: buf_w,
                    height: buf_h,
                    scale,
                    cfg: &self.cfg,
                    state: &self.state,
                    shape,
                    scene: &scene,
                    inputs: &inputs,
                },
            );
        }

        self.is_animating(target_expand)
    }

    pub fn draw(&mut self, qh: &QueueHandle<Self>) {
        if self.layer.is_none() {
            return;
        }
        if self.frame_pending {
            self.needs_redraw = true;
            return;
        }

        let keep_animating = self.step_and_paint(qh);

        let Some(layer) = self.layer.as_ref() else {
            return;
        };
        let scale_i = self.scale.max(1);
        let buf_w = self.width.saturating_mul(scale_i as u32).max(1);
        let buf_h = self.height.saturating_mul(scale_i as u32).max(1);
        let stride = buf_w as i32 * 4;

        let (buffer, canvas) = match self.pool.create_buffer(
            buf_w as i32,
            buf_h as i32,
            stride,
            wl_shm::Format::Argb8888,
        ) {
            Ok(pair) => pair,
            Err(err) => {
                eprintln!("venu: failed to create wl_shm buffer: {err}");
                return;
            }
        };

        self.renderer.write_argb8888(canvas);
        if let Err(err) = buffer.attach_to(layer.wl_surface()) {
            eprintln!("venu: failed to attach wl_shm buffer: {err}");
            return;
        }
        self.frames += 1;

        // Damage only what this frame and the previous one actually painted:
        // the notch is a mostly transparent overlay, and uploading the whole
        // surface again for a two pixel breathing dot is wasted bandwidth (and,
        // on a HiDPI 4K output, tens of megabytes a second).
        let suppress = self.suppressed_by_fullscreen;
        let force_full =
            self.force_full_damage || self.last_buffer_dims != (buf_w, buf_h) || suppress;
        let bounds = if suppress {
            Rect::default()
        } else {
            let shape = self.current_shape();
            let scene = self.build_scene(&shape);
            let base = frame_bounds(&shape, &scene, self.menu.as_ref().map(|menu| menu.rect));
            let view = retract::view(&self.cfg, &self.state, &shape);
            fold_damage_bounds(base, self.resting_reach, &view, |reach| {
                self.resting_reach = reach;
            })
        };
        let (damage, next_prev) = compute_frame_damage_px(
            bounds,
            self.last_damage_px,
            scale_i,
            buf_w,
            buf_h,
            force_full,
        );
        self.last_damage_px = next_prev;
        self.last_buffer_dims = (buf_w, buf_h);
        self.force_full_damage = false;

        layer.wl_surface().set_buffer_scale(scale_i);
        layer
            .wl_surface()
            .damage_buffer(damage.0, damage.1, damage.2, damage.3);

        if keep_animating {
            self.frame_pending = true;
            layer
                .wl_surface()
                .frame(qh, FrameCallbackData(layer.wl_surface().clone()));
        } else {
            self.frame_pending = false;
        }

        layer.commit();
    }

    pub(super) fn request_redraw(&mut self) {
        self.needs_redraw = true;
    }
}

impl Drop for LinuxAppLoop {
    fn drop(&mut self) {
        if let Some(mut child) = self.settings_child.take() {
            if matches!(child.try_wait(), Ok(None)) {
                let _ = child.kill();
            }
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::helpers::{validate_xdg_open_target, SmokeTempDir};
    use super::layer::{compute_surface_size, resolve_target_index, MIN_SURFACE_W, SURFACE_H};
    use super::pointer::{
        matches_mouse_trigger, plain_click_opens, BTN_BACK, BTN_EXTRA, BTN_FORWARD, BTN_LEFT,
        BTN_MIDDLE, BTN_RIGHT, BTN_SIDE,
    };
    use super::*;
    use venu_core::config::{MouseTrigger, OpenWith};

    fn hover_input(delay_ms: u32, close_on_leave: bool) -> InputConfig {
        InputConfig {
            hover_delay_ms: delay_ms,
            close_on_leave,
            ..InputConfig::default()
        }
    }

    #[test]
    fn a_plain_click_never_locks_the_user_out() {
        let mut input = InputConfig {
            open_with: OpenWith::Both,
            ..InputConfig::default()
        };
        // Click opening on, no gesture claimed: a plain click opens it.
        assert!(plain_click_opens(&input));

        // Gestures that do not use the left button claim the click: the user
        // asked for that one gesture, and the side buttons still arrive.
        for trigger in [
            MouseTrigger::MiddleClick,
            MouseTrigger::BackButton,
            MouseTrigger::ForwardButton,
        ] {
            input.mouse_trigger = trigger;
            assert!(!plain_click_opens(&input), "{trigger:?}");
        }

        // Modifier triggers can never fire on a closed Wayland surface, so a
        // plain click has to stay a way in for configs brought from Windows.
        for trigger in [
            MouseTrigger::CtrlClick,
            MouseTrigger::AltClick,
            MouseTrigger::ShiftClick,
        ] {
            input.mouse_trigger = trigger;
            assert!(plain_click_opens(&input), "{trigger:?}");
        }

        // With click opening off, nothing opens on click whatever the gesture.
        input.open_with = OpenWith::Hover;
        input.mouse_trigger = MouseTrigger::Off;
        assert!(!plain_click_opens(&input));
    }

    #[test]
    fn hover_waits_for_the_configured_delay_before_opening() {
        let cfg = AppConfig::default();
        let mut state = NotchState::new(&cfg);
        let input = hover_input(200, true);
        let collapse = Duration::from_millis(0);

        // 50 ms of resting is not the 200 ms the setting asks for.
        let mut target = step_hover(&mut state, &input, collapse, 0.05, true, true, true);
        assert_eq!(target, 0.0);
        assert!(state.peeking, "the pill peeks while the delay counts down");

        target = step_hover(&mut state, &input, collapse, 0.05, true, true, true);
        assert_eq!(target, 0.0, "only 100 ms of dwell so far");
        assert!(!state.open_target);

        // Four more frames cross 200 ms and open it.
        for _ in 0..4 {
            target = step_hover(&mut state, &input, collapse, 0.05, true, true, true);
        }
        assert_eq!(target, 1.0);
        assert!(state.open_target);
        assert!(!state.peeking, "an open panel does not peek");

        // Leaving the pill resets the timer, so crossing it on the way
        // somewhere else never counts as a rest.
        let mut state = NotchState::new(&cfg);
        step_hover(&mut state, &input, collapse, 0.05, true, true, true);
        assert!(state.dwell > 0.0);
        step_hover(&mut state, &input, collapse, 0.05, false, false, true);
        assert_eq!(state.dwell, 0.0);
    }

    #[test]
    fn zero_delay_opens_on_the_first_frame() {
        let cfg = AppConfig::default();
        let mut state = NotchState::new(&cfg);
        let input = hover_input(0, true);
        let target = step_hover(
            &mut state,
            &input,
            Duration::from_millis(0),
            0.016,
            true,
            true,
            true,
        );
        assert_eq!(target, 1.0);
        assert!(state.open_target);
    }

    #[test]
    fn close_on_leave_off_keeps_the_panel_open_after_the_cursor_leaves() {
        let mut cfg = AppConfig::default();
        cfg.notch.input.close_on_leave = false;
        let mut state = NotchState::new(&cfg);
        let input = hover_input(0, false);

        // A click (or shortcut) opened it and the cursor has been on it.
        state.open_sticky();
        state.sticky_entered = true;
        state.set_hovered(true, Duration::from_millis(0));

        // The cursor has been away for longer than any collapse delay.
        let target = step_hover(
            &mut state,
            &input,
            Duration::from_millis(0),
            1.0,
            false,
            false,
            false,
        );
        assert!(target > 0.5);
        assert_eq!(state.set_hovered(target > 0.5, Duration::ZERO), 1.0);
        assert!(!state.collapse_pending(), "nothing is waiting to collapse");
    }

    #[test]
    fn close_on_leave_on_releases_a_click_opened_panel() {
        let mut cfg = AppConfig::default();
        cfg.notch.input.close_on_leave = true;
        let mut state = NotchState::new(&cfg);
        let input = hover_input(0, true);

        state.open_sticky();
        state.sticky_entered = true;
        state.set_hovered(true, Duration::ZERO);

        // Switched "close on leave" on while it was open: the next exit
        // releases the sticky hold instead of keeping it forever.
        let target_expand = step_hover(
            &mut state,
            &input,
            Duration::from_millis(0),
            0.5,
            false,
            false,
            false,
        );
        assert_eq!(target_expand, 0.0);
        assert!(!state.sticky);
        assert_eq!(state.set_hovered(false, Duration::ZERO), 0.0);
    }

    #[test]
    fn output_resolution_prefers_the_cli_name_then_the_index() {
        let names = ["DP-1", "HDMI-A-1"];
        assert_eq!(resolve_target_index(&names, Some("HDMI-A-1"), 0), Some(1));
        assert_eq!(resolve_target_index(&names, None, 0), Some(0));
        assert_eq!(resolve_target_index(&names, None, 1), Some(1));
        // An index left over from an unplugged monitor falls back to the last.
        assert_eq!(resolve_target_index(&names, None, 7), Some(1));
        // A `--output` name that is gone falls back to the index rule.
        assert_eq!(resolve_target_index(&names, Some("eDP-9"), 0), Some(0));
        assert_eq!(resolve_target_index(&[], None, 0), None);
    }

    #[test]
    fn mouse_triggers_match_buttons_and_modifiers() {
        let mut modifiers = Modifiers::default();
        assert!(!matches_mouse_trigger(
            MouseTrigger::Off,
            BTN_MIDDLE,
            &modifiers
        ));
        assert!(matches_mouse_trigger(
            MouseTrigger::MiddleClick,
            BTN_MIDDLE,
            &modifiers
        ));
        assert!(matches_mouse_trigger(
            MouseTrigger::BackButton,
            BTN_SIDE,
            &modifiers
        ));
        assert!(matches_mouse_trigger(
            MouseTrigger::BackButton,
            BTN_BACK,
            &modifiers
        ));
        assert!(matches_mouse_trigger(
            MouseTrigger::ForwardButton,
            BTN_EXTRA,
            &modifiers
        ));
        assert!(matches_mouse_trigger(
            MouseTrigger::ForwardButton,
            BTN_FORWARD,
            &modifiers
        ));
        modifiers.ctrl = true;
        assert!(matches_mouse_trigger(
            MouseTrigger::CtrlClick,
            BTN_LEFT,
            &modifiers
        ));
        modifiers.ctrl = false;
        modifiers.alt = true;
        assert!(matches_mouse_trigger(
            MouseTrigger::AltClick,
            BTN_LEFT,
            &modifiers
        ));
        modifiers.alt = false;
        modifiers.shift = true;
        assert!(matches_mouse_trigger(
            MouseTrigger::ShiftClick,
            BTN_LEFT,
            &modifiers
        ));
        assert!(!matches_mouse_trigger(
            MouseTrigger::ShiftClick,
            BTN_RIGHT,
            &modifiers
        ));
    }

    #[test]
    fn smoke_temp_dir_removes_directory_on_drop() {
        let dir = SmokeTempDir::create().unwrap();
        let path = dir.path().unwrap().to_path_buf();
        assert!(path.is_dir());
        drop(dir);
        assert!(!path.exists());
    }

    #[test]
    fn surface_size_covers_expanded_panel_flare_and_pods() {
        let cfg = AppConfig::default();
        let (w, h) = compute_surface_size(&cfg, Some(1920));
        let shoulder = cfg
            .notch
            .shape
            .shoulder_at(0.0)
            .max(cfg.notch.shape.shoulder_at(1.0));
        let pods = 2.0 * layout::max_pod_reach(&cfg.notch.pods, shoulder);
        let required = cfg.notch.expanded_width as f32 + 2.0 * shoulder + pods;
        assert!(
            (w as f32) > required,
            "surface width {w} must be strictly wider than expanded_width + flares + pods ({required})"
        );
        assert!(w >= MIN_SURFACE_W);
        assert!(h >= SURFACE_H);
    }

    #[test]
    fn validate_xdg_open_target_allows_http_and_existing_paths_and_blocks_bad_inputs() {
        assert_eq!(
            validate_xdg_open_target("https://example.org/docs"),
            Ok("https://example.org/docs".to_owned())
        );
        assert_eq!(
            validate_xdg_open_target("http://127.0.0.1:8080"),
            Ok("http://127.0.0.1:8080".to_owned())
        );

        let existing = std::env::temp_dir();
        let canonical = validate_xdg_open_target(existing.to_str().unwrap()).unwrap();
        assert!(canonical.starts_with('/'));

        assert!(validate_xdg_open_target("javascript:alert(1)").is_err());
        assert!(validate_xdg_open_target("file:///etc/passwd").is_err());
        assert!(validate_xdg_open_target("ssh://host").is_err());
        assert!(validate_xdg_open_target("--help").is_err());
        assert!(validate_xdg_open_target("bad\0path").is_err());
        assert!(validate_xdg_open_target("bad\npath").is_err());
        assert!(validate_xdg_open_target("/nonexistent/venu-missing-file-12345").is_err());
    }

    fn damage_rect(left: f32, top: f32, right: f32, bottom: f32) -> Rect {
        Rect::new(left, top, right, bottom)
    }

    #[test]
    fn damage_covers_the_previous_frame_so_shrinking_content_is_erased() {
        // The notch grows: this frame is 100..300 wide, last frame was a small
        // pill at 0..50, so both have to be repainted.
        let (damage, prev) = compute_frame_damage_px(
            damage_rect(100.0, 0.0, 300.0, 200.0),
            Some((0, 0, 50, 50)),
            1,
            800,
            400,
            false,
        );
        assert_eq!(damage, (0, 0, 300, 200));
        assert_eq!(prev, Some((100, 0, 200, 200)));

        // Then the menu closes and the panel shrinks back inside the old
        // bounds: the union still covers the area the menu used to occupy, and
        // the next frame forgets it because `prev` tracks the smaller rect.
        let (damage, prev) = compute_frame_damage_px(
            damage_rect(120.0, 0.0, 280.0, 150.0),
            prev,
            1,
            800,
            400,
            false,
        );
        assert_eq!(damage, (100, 0, 200, 200));
        assert_eq!(prev, Some((120, 0, 160, 150)));

        // With nothing painted before, only this frame is damaged.
        let (damage, prev) =
            compute_frame_damage_px(damage_rect(10.0, 0.0, 40.0, 20.0), None, 1, 800, 400, false);
        assert_eq!(damage, (10, 0, 30, 20));
        assert_eq!(prev, Some((10, 0, 30, 20)));
    }

    #[test]
    fn damage_is_clamped_to_the_buffer() {
        // The shadow slack can push bounds past every edge, including negative
        // x on a centered pill; damage has to stay inside the buffer.
        let (damage, prev) = compute_frame_damage_px(
            damage_rect(-50.0, -20.0, 900.0, 500.0),
            None,
            1,
            800,
            400,
            false,
        );
        assert_eq!(damage, (0, 0, 800, 400));
        assert_eq!(prev, Some((-50, -20, 950, 520)));

        // A frame entirely off the buffer is a stale configure, not a reason to
        // blank the surface.
        let (damage, prev) = compute_frame_damage_px(
            damage_rect(2000.0, 900.0, 2100.0, 1000.0),
            None,
            1,
            800,
            400,
            false,
        );
        assert_eq!(damage, (0, 0, 800, 400));
        assert_eq!(prev, Some((2000, 900, 100, 100)));
    }

    #[test]
    fn damage_scales_with_the_buffer_scale() {
        // 10..20 logical at 2x is 20..40 in buffer pixels.
        let (damage, prev) =
            compute_frame_damage_px(damage_rect(10.0, 5.0, 20.0, 15.0), None, 2, 800, 400, false);
        assert_eq!(damage, (20, 10, 20, 20));
        assert_eq!(prev, Some((20, 10, 20, 20)));

        // A zero or negative scale is treated as 1, never as a divide by zero.
        let (damage, _) =
            compute_frame_damage_px(damage_rect(10.0, 5.0, 20.0, 15.0), None, 0, 800, 400, false);
        assert_eq!(damage, (10, 5, 10, 10));
    }

    #[test]
    fn damage_falls_back_to_the_full_buffer() {
        // First configure, a resized buffer, or a fullscreen transition: the
        // surface state is unknown, so all of it is repainted.
        let (damage, prev) = compute_frame_damage_px(
            damage_rect(1.0, 2.0, 3.0, 4.0),
            Some((0, 0, 10, 10)),
            1,
            800,
            400,
            true,
        );
        assert_eq!(damage, (0, 0, 800, 400));
        assert_eq!(prev, Some((1, 2, 2, 2)));

        // A suppressed frame paints nothing: full damage, and no stale bounds
        // are carried into the frame that brings the notch back.
        let (damage, prev) =
            compute_frame_damage_px(Rect::default(), Some((0, 0, 10, 10)), 1, 800, 400, true);
        assert_eq!(damage, (0, 0, 800, 400));
        assert_eq!(prev, None);

        // Empty bounds without the full-damage flag still produce a legal rect.
        let (damage, prev) = compute_frame_damage_px(Rect::default(), None, 1, 800, 400, false);
        assert_eq!(damage, (0, 0, 1, 1));
        assert_eq!(prev, None);
    }

    #[test]
    fn frame_bounds_cover_the_shape_pods_and_the_open_menu() {
        let shape = NotchShape {
            left: 400.0,
            top: 0.0,
            right: 800.0,
            bottom: 34.0,
            radius_top: 0.0,
            radius_bottom: 16.0,
            flare: 12.0,
        };
        let pod_shape = NotchShape {
            left: 860.0,
            top: 0.0,
            right: 940.0,
            bottom: 34.0,
            radius_top: 0.0,
            radius_bottom: 16.0,
            flare: 8.0,
        };
        let scene = Scene {
            segments: [None, None],
            pods: [
                Some(venu_core::notch::paint::PodDraw {
                    kind: venu_core::notch::layout::PodKind::Timer,
                    shape: pod_shape,
                    alpha: 1.0,
                }),
                None,
            ],
        };
        let menu = damage_rect(700.0, 40.0, 900.0, 260.0);

        let bounds = frame_bounds(&shape, &scene, Some(menu));
        // Shadow slack around the slab itself.
        assert!(bounds.left <= shape.left - SHADOW_SLACK + 0.01);
        assert!(bounds.top <= 0.0);
        assert!(bounds.right >= shape.right + SHADOW_SLACK - 0.01);
        assert!(bounds.bottom >= shape.bottom + SHADOW_SLACK - 0.01);
        // The pod sits outside the slab and still has to be repainted.
        assert!(bounds.right >= pod_shape.right + SATELLITE_SLACK - 0.01);
        // So does the menu card below the pill.
        assert!(bounds.bottom >= menu.bottom + SATELLITE_SLACK - 0.01);

        // With no menu and no pods the bounds are the slab plus its slack.
        let plain = frame_bounds(&shape, &Scene::default(), None);
        assert_eq!(plain.top, 0.0);
        assert!((plain.right - (shape.right + SHADOW_SLACK)).abs() < 0.01);
        assert!((plain.bottom - (shape.bottom + SHADOW_SLACK)).abs() < 0.01);
    }

    #[test]
    fn the_calendar_pod_answer_is_computed_by_the_slow_poll_only() {
        let mut cache = CalendarPodCache::default();
        assert!(!cache.upcoming(), "no poll yet: no meeting");
        assert_eq!(cache.computes, 0);

        // A meeting is on: the slow poll stores the answer.
        assert!(cache.set(15, true));
        assert!(cache.upcoming());
        assert_eq!(cache.computes, 1);

        // A hundred resting frames read the same bit and never touch the
        // calendar store again.
        for _ in 0..100 {
            assert!(cache.upcoming());
        }
        assert_eq!(
            cache.computes, 1,
            "drawing a frame must not recompute the pod answer"
        );

        // The meeting ends: the next slow poll is what notices.
        assert!(cache.set(15, false));
        assert!(!cache.upcoming());
        assert_eq!(cache.computes, 2);

        // A poll that recomputes the same answer still counts as a recompute,
        // but is not a change worth a repaint.
        assert!(!cache.set(15, false));
        assert_eq!(cache.computes, 3);
        assert!(!cache.upcoming());

        // A new lead time is a change even when the bit is the same: the next
        // meeting may fall in or out of the window.
        assert!(cache.set(30, false));
        assert!(!cache.upcoming());
    }

    #[test]
    fn a_real_calendar_refresh_computes_once_and_is_cached() {
        let mut cache = CalendarPodCache::default();
        cache.refresh(15);
        assert_eq!(cache.computes, 1);
        let answer = cache.upcoming();
        assert_eq!(cache.upcoming(), answer);
        assert_eq!(cache.computes, 1);
    }

    #[test]
    fn a_locked_session_silences_the_probes_and_unlocking_restores_the_demand() {
        // Stats and Controls on screen: both probes are wanted.
        let face = (true, true);
        assert_eq!(gated_demand(false, face), face);
        assert_eq!(
            gated_demand(true, face),
            (false, false),
            "a locked session shows nothing, so nothing is probed"
        );

        // Unlocking restores exactly what the face asked for, never "all of
        // them": a Stats-only face stays Stats-only.
        let face = (true, false);
        assert_eq!(gated_demand(true, face), (false, false));
        assert_eq!(gated_demand(false, face), face);

        // Unlocked with nothing visible stays nothing.
        assert_eq!(gated_demand(false, (false, false)), (false, false));
    }

    #[test]
    fn folded_frames_erase_the_resting_frame_they_replaced() {
        // Resting, the frame reach already contains the media pod on the right
        // (it is part of the scene). Folded, the pod has left the scene, so the
        // base frame is narrower — only the remembered resting reach still
        // covers the pod's pixels.
        let resting = Rect::new(700.0, 0.0, 1340.0, 70.0);
        let folded_base = Rect::new(820.0, 0.0, 1100.0, 30.0);
        let mut remembered = None;
        let resting_view = retract::RetractView::off(NotchShape {
            left: 820.0,
            top: 0.0,
            right: 1100.0,
            bottom: 30.0,
            radius_top: 0.0,
            radius_bottom: 15.0,
            flare: 0.0,
        });

        let reach = fold_damage_bounds(resting, Rect::default(), &resting_view, |r| {
            remembered = Some(r)
        });
        assert_eq!(remembered, Some(resting));
        assert_eq!(reach, resting);

        // Folded: the remembered resting frame is unioned back in, so the pod
        // area is damaged even though the pod is no longer in the scene.
        let mut folded_view = resting_view;
        folded_view.amount = 1.0;
        let reach = fold_damage_bounds(folded_base, resting, &folded_view, |_| {});
        assert!(reach.right >= resting.right, "pod column must be damaged");
        assert!(reach.bottom >= resting.bottom, "pod row must be damaged");
        assert!(reach.left <= resting.left);
    }

    #[test]
    fn a_fold_transition_forces_a_full_repaint() {
        // Either direction means the last frame was laid out for the other
        // state, so the whole surface has to be repainted.
        assert!(fold_transition_needs_full_damage(false, true));
        assert!(fold_transition_needs_full_damage(true, false));
        // Sitting in the same state carries no stale layout.
        assert!(!fold_transition_needs_full_damage(false, false));
        assert!(!fold_transition_needs_full_damage(true, true));
    }

    #[test]
    fn the_carousel_step_wraps_across_built_in_and_plugin_slots() {
        // Nine built-in slides plus two live plugins: the deck is eleven slots
        // wide, and the plugin slots are 9 and 10.
        let builtins = 9;
        let plugins = 2;
        let len = builtins + plugins;

        // Forward from the last built-in lands on the first plugin, and on
        // from the last plugin wraps back to the first built-in.
        assert_eq!(step_carousel_index(8, 1, len), 9);
        assert_eq!(step_carousel_index(9, 1, len), 10);
        assert_eq!(step_carousel_index(10, 1, len), 0, "wraps to the clock");
        // Backward does the same in reverse.
        assert_eq!(step_carousel_index(0, -1, len), 10);
        assert_eq!(step_carousel_index(9, -1, len), 8);

        // A plugin that goes away shortens the deck: the next step from a slot
        // that no longer exists is folded back into range instead of running
        // off the end.
        assert_eq!(step_carousel_index(10, 1, builtins), 2);
        assert_eq!(step_carousel_index(10, -1, builtins), 0);
        assert_eq!(step_carousel_index(99, 0, builtins), 0);

        // Several steps at once, and a step of zero, still land in the deck.
        assert_eq!(step_carousel_index(0, 3, len), 3);
        assert_eq!(step_carousel_index(2, 0, len), 2);
        assert_eq!(step_carousel_index(1, 13, len), 3, "more than one lap");
        assert_eq!(step_carousel_index(1, -13, len), 10);

        // No deck at all is a step to nothing rather than a panic.
        assert_eq!(step_carousel_index(0, 1, 0), 0);
    }

    #[test]
    fn a_toast_keeps_its_exit_animation_before_folding() {
        // Visible: the notch has to stay for the toast.
        assert!(toast_keeps_the_notch_open(true, 1.0));
        // Already dismissed but still fading out: folding now would squash the
        // half-gone pill and leave its ghost behind.
        assert!(toast_keeps_the_notch_open(false, 0.4));
        // Fully settled: the fold may proceed.
        assert!(!toast_keeps_the_notch_open(false, 0.0));
    }

    #[test]
    fn folded_frames_damage_the_whole_base_frame() {
        // The frame that was last painted while open: the pill plus the media
        // pod budded out to its right.
        let base = damage_rect(400.0, 0.0, 940.0, 34.0);
        let pod = damage_rect(860.0, 0.0, 940.0, 34.0);

        let cfg = AppConfig::default();
        let mut state = NotchState::new(&cfg);
        // Fully folded: the painter only draws the tab, but the pod's pixels
        // from the previous frame are still on the screen.
        state.retract.set(1.0);
        let shape = NotchShape {
            left: 400.0,
            top: 0.0,
            right: 800.0,
            bottom: 34.0,
            radius_top: 0.0,
            radius_bottom: 16.0,
            flare: 12.0,
        };
        let view = retract::view(&cfg, &state, &shape);
        assert_eq!(view.amount, 1.0);

        let reach = retract::frame_reach(base, &view);
        assert!(
            reach.left <= pod.left && reach.right >= pod.right,
            "folded damage must cover the pod horizontally: {reach:?} vs {pod:?}"
        );
        assert!(
            reach.top <= pod.top && reach.bottom >= pod.bottom,
            "folded damage must cover the pod vertically: {reach:?} vs {pod:?}"
        );
    }
}
