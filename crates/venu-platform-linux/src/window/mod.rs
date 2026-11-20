//! Wayland Layer-Shell window, input loop, blur region, and frame pacing
//! for Linux (`smithay-client-toolkit` 0.21 + `ext_background_effect_v1`).

mod helpers;
mod keyboard;
mod layer;
mod menu;
mod pointer;

pub use layer::{find_output, list_outputs, OutputSummary};
pub use venu_core::notch::geom::shape_scanline_rects;

use std::path::PathBuf;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant, SystemTime};

use ::notify::{self as fs_notify, RecursiveMode, Watcher};

use smithay_client_toolkit::{
    compositor::{CompositorState, FrameCallbackData},
    output::OutputState,
    registry::RegistryState,
    seat::{keyboard::Modifiers, SeatState},
    shell::{
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerSurface},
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

use venu_core::config::{AppConfig, ClipboardConfig, NotchAlign, SlideKind};
use venu_core::flash::FlashClock;
use venu_core::notch::calendar;
use venu_core::notch::geom::NotchShape;
use venu_core::notch::layout::{self, PodCandidates};
use venu_core::notch::menu::MenuView;
use venu_core::notch::notify::{self, NotificationLevel, UsageSnapshot};
use venu_core::notch::paint::{Motion, PaintInputs, Painter, Scene, StatsView, ToggleStates};
use venu_core::notch::scene::{self, TargetContext, HOVER_SLOP};
use venu_core::notch::shelf;
use venu_core::notch::state::NotchState;
use venu_core::notch::timer;
use venu_core::platform::{
    AudioControl, Clipboard, GlobalHotkeys, ImageData, MediaProvider, MediaSnapshot,
    NotificationProvider, PowerProvider, Renderer2D, SystemStats,
};

use crate::audio::LinuxAudioControl;
use crate::clipboard::LinuxClipboard;
use crate::edge_overlay::EdgeOverlayManager;
use crate::flash::{flash_preview_signal_path, FlashSurface};
use crate::fullscreen::FullscreenMonitor;
use crate::hotkeys::LinuxGlobalHotkeys;
use crate::ipc::{ControlBindError, ControlCommand, ControlServer};
use crate::media::LinuxMediaProvider;
use crate::notifications::LinuxNotificationProvider;
use crate::power::LinuxPowerProvider;
use crate::renderer::LinuxRenderer;
use crate::stats::LinuxSystemStats;
use crate::toggles::LinuxToggles;
use crate::tray::{LinuxTrayIcon, TrayAction};
use crate::usage_poller::UsagePoller;
use crate::webhook::{
    default_unix_socket_path, ActivityState, WebhookConfig, WebhookEvent, WebhookServer,
};

use helpers::{LinuxShelfBackend, SmokeTempDir};
use layer::{compute_surface_size, WakeCallback};

/// Cadence for polling system stats, power, audio, toggles, and clipboard.
const SLOW_POLL_INTERVAL: Duration = Duration::from_secs(1);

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

    let webhook = if cfg.notch.notifications.enabled {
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
    } else {
        None
    };

    let compositor =
        CompositorState::bind(&globals, &qh).map_err(|e| format!("wl_compositor missing: {e}"))?;
    let layer_shell =
        LayerShell::bind(&globals, &qh).map_err(|e| format!("zwlr_layer_shell_v1 missing: {e}"))?;
    let shm = Shm::bind(&globals, &qh).map_err(|e| format!("wl_shm missing: {e}"))?;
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

    let config_path = AppConfig::config_path();
    let config_mtime = std::fs::metadata(&config_path)
        .and_then(|m| m.modified())
        .ok();
    let usage_poller = if options.smoke_secs.is_none() {
        Some(UsagePoller::start(&cfg.notch.usage, Some(ipc_wake.clone())))
    } else {
        None
    };
    let flash_enabled_wake = Arc::new(AtomicBool::new(cfg.flash.enabled));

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
        webhook,
        usage_poller,
        last_usage_rev: notify::provider_usage_revision(),
        power: LinuxPowerProvider::new(),
        stats: LinuxSystemStats::new(),
        stats_view: StatsView::default(),
        audio: LinuxAudioControl::new(),
        toggles: LinuxToggles::new(),
        toggle_states: ToggleStates::default(),
        clipboard: LinuxClipboard::new(),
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

        exit: false,
        first_configure: true,
        pool,
        width: init_w,
        height: init_h,
        output_width: None,
        scale: 1,
        start: Instant::now(),
        last_tick: Instant::now(),
        frames: 0,
        frame_pending: false,
        needs_redraw: false,

        layer: None,
        blur_effect: None,
        keyboard: None,
        pointer: None,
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
    };

    // Roundtrip twice so OutputState receives wl_output / xdg_output metadata.
    event_queue
        .roundtrip(&mut app)
        .map_err(|e| format!("Wayland roundtrip failed: {e}"))?;
    event_queue
        .roundtrip(&mut app)
        .map_err(|e| format!("Wayland roundtrip failed: {e}"))?;

    let outputs = list_outputs(&app.output_state);
    let selected = if let Some(name) = options.monitor_name.as_deref() {
        outputs.iter().find(|o| o.name == name)
    } else {
        outputs.get(app.cfg.notch.monitor_index)
    };
    let selected_name = selected.map(|o| o.name.clone()).unwrap_or_default();
    let selected_wl_output = selected.map(|o| o.wl_output.clone());
    app.selected_output = selected_wl_output.clone();

    let output_width = selected.and_then(|o| o.size.and_then(|(w, _)| u32::try_from(w).ok()));
    app.output_width = output_width;
    let (surface_w, surface_h) = compute_surface_size(&app.cfg, output_width);
    app.width = surface_w;
    app.height = surface_h;

    if let Some(o) = selected {
        app.scale = o.scale.max(1);
    }

    app.fullscreen_monitor = Some(FullscreenMonitor::start(selected_name));

    let surface = app.compositor.create_surface(&qh);
    let layer = app.layer_shell.create_layer_surface(
        &qh,
        surface,
        Layer::Overlay,
        Some("venu-notch"),
        selected_wl_output.as_ref(),
    );

    let anchor = match app.cfg.notch.align {
        NotchAlign::Left => Anchor::TOP | Anchor::LEFT,
        NotchAlign::Right => Anchor::TOP | Anchor::RIGHT,
        NotchAlign::Center => Anchor::TOP,
    };
    layer.set_anchor(anchor);
    layer.set_exclusive_zone(-1);
    layer.set_keyboard_interactivity(KeyboardInteractivity::None);
    layer.set_size(surface_w, surface_h);

    // Optional ext_background_effect_v1 blur manager.
    let blur_mgr: Result<ExtBackgroundEffectManagerV1, _> = globals.bind(&qh, 1..=1, ());
    if let Ok(mgr) = blur_mgr {
        let eff = mgr.get_background_effect(layer.wl_surface(), &qh, ());
        app.blur_effect = Some((mgr, eff));
    }

    layer.commit();
    app.layer = Some(layer);
    app.sync_edge_overlay(&qh);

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

    loop {
        event_queue
            .blocking_dispatch(&mut app)
            .map_err(|e| format!("Wayland dispatch failed: {e}"))?;

        app.poll_fullscreen();
        app.poll_platform();
        app.tick_flash(&qh);
        app.sync_edge_overlay(&qh);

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
    pub(super) webhook: Option<WebhookServer>,
    pub(super) usage_poller: Option<UsagePoller>,
    pub(super) last_usage_rev: u64,
    pub(super) power: LinuxPowerProvider,
    pub(super) stats: LinuxSystemStats,
    pub(super) stats_view: StatsView,
    pub(super) audio: LinuxAudioControl,
    pub(super) toggles: LinuxToggles,
    pub(super) toggle_states: ToggleStates,
    pub(super) clipboard: LinuxClipboard,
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

    pub(super) exit: bool,
    pub(super) first_configure: bool,
    pub(super) pool: SlotPool,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) output_width: Option<u32>,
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
}

impl LinuxAppLoop {
    pub(super) fn current_shape(&self) -> NotchShape {
        scene::current_shape(&self.cfg, &self.state, self.width as f32)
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
        }
    }

    fn poll_fullscreen(&mut self) {
        let is_fs = self
            .fullscreen_monitor
            .as_ref()
            .is_some_and(FullscreenMonitor::is_fullscreen);
        let should_suppress = is_fs && !self.cfg.notch.input.hover_in_fullscreen;
        if should_suppress != self.suppressed_by_fullscreen {
            self.suppressed_by_fullscreen = should_suppress;
            if should_suppress {
                self.state.close_now();
                self.menu = None;
            }
            self.needs_redraw = true;
        }
    }

    fn poll_platform(&mut self) {
        let mut changed = false;

        self.notifications.poll();
        let captured = self.notifications.drain_captured();
        if !captured.is_empty() {
            let toast_dur = self.cfg.notch.notifications.toast_duration_secs;
            let store = notify::global_store();
            let mut guard = store.write();
            for item in captured {
                let level = match item.urgency {
                    Some(2) => NotificationLevel::Warning,
                    _ => NotificationLevel::Info,
                };
                guard.push(
                    &item.app_name,
                    &item.summary,
                    &item.body,
                    level,
                    toast_dur,
                    &self.cfg.notch.notifications.allowed_apps,
                );
            }
            changed = true;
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
                    self.state.flash_click_through();
                    self.tray.set_click_through(self.cfg.notch.click_through);
                    changed = true;
                }
                ControlCommand::Settings => {
                    self.open_settings();
                }
            }
        }

        while let Some(id) = self.hotkeys.poll_triggered() {
            match id {
                0 => self.state.toggle_open(),
                1 => {
                    self.cfg.notch.click_through = !self.cfg.notch.click_through;
                    self.state.dirty = true;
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

        if self.last_slow_poll.elapsed() >= SLOW_POLL_INTERVAL && self.refresh_slow_poll() {
            changed = true;
        }

        if changed {
            self.request_redraw();
        }
    }

    fn refresh_slow_poll(&mut self) -> bool {
        self.last_slow_poll = Instant::now();
        let mut changed = false;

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
                self.cfg = reloaded;
                calendar::configure(
                    &self.cfg.notch.calendar.source,
                    self.cfg.notch.calendar.refresh_mins,
                );
                self.notifications
                    .set_enabled(self.cfg.notch.notifications.enabled);
                self.notifications.set_toast_duration_secs(
                    self.cfg.notch.notifications.toast_duration_secs.max(1.0) as u64,
                );
                if let Some(poller) = &self.usage_poller {
                    poller.update_config(&self.cfg.notch.usage);
                }
                self.tray.set_click_through(self.cfg.notch.click_through);
                self.tray.set_language(self.cfg.language);
                self.flash_enabled_wake
                    .store(self.cfg.flash.enabled, Ordering::Relaxed);
                self.state.clamp_active(&self.cfg);
                let (new_w, new_h) = compute_surface_size(&self.cfg, self.output_width);
                if new_w != self.width || new_h != self.height {
                    if let Some(layer) = self.layer.as_ref() {
                        layer.set_size(new_w, new_h);
                        layer.commit();
                    }
                }
                self.state.dirty = true;
                changed = true;
            }
        }

        if self.refresh_wallpaper_and_accent() {
            changed = true;
        }

        let stats_snap = self.stats.sample();
        let power_state = self.power.power_state();
        let mut new_stats = StatsView::from(&stats_snap);
        new_stats.power_value = scene::format_power_value(power_state);
        if new_stats != self.stats_view {
            self.stats_view = new_stats;
            changed = true;
        }

        if self.refresh_toggle_states() {
            changed = true;
        }

        if self.cfg.notch.clipboard.enabled {
            if let Some(text) = self.clipboard.read_text() {
                let trimmed = text.trim();
                if !trimmed.is_empty()
                    && self.clipboard_history.first().map(String::as_str) != Some(&text)
                {
                    self.clipboard_history.retain(|item| item != &text);
                    self.clipboard_history.insert(0, text);
                    let limit = self
                        .cfg
                        .notch
                        .clipboard
                        .max_items
                        .clamp(1, ClipboardConfig::MAX) as usize;
                    self.clipboard_history.truncate(limit);
                    changed = true;
                }
            }
        }

        changed
    }

    fn refresh_toggle_states(&mut self) -> bool {
        let next = ToggleStates {
            mic: self.audio.mic_muted().map(|muted| !muted),
            sound: self.audio.is_muted().map(|muted| !muted),
            dark: self.toggles.is_dark_mode(),
            awake: self.toggles.is_keep_awake(),
        };
        if next != self.toggle_states {
            self.toggle_states = next;
            true
        } else {
            false
        }
    }

    fn is_animating(&self, target_expand: f32) -> bool {
        self.state.expand.velocity.abs() > 0.0
            || (self.state.expand.value - target_expand).abs() > 0.001
            || self.state.toast_progress.velocity.abs() > 0.0
            || self.state.carousel.velocity.abs() > 0.0
            || self.state.peek.velocity.abs() > 0.0
            || self.state.hot_amount.velocity.abs() > 0.0
            || self.state.split[0].presence.velocity.abs() > 0.0
            || self.state.split[1].presence.velocity.abs() > 0.0
            || self.state.pods[0].presence.velocity.abs() > 0.0
            || self.state.pods[1].presence.velocity.abs() > 0.0
            || self.state.press.is_some()
            || self.state.badge_time > 0.0
            || self.state.effect_time.is_some()
            || self.state.editing
            || self.menu.is_some()
            || self.painter.take_motion() == Motion::Continuous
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
        let hit_shape = shape.inset(-HOVER_SLOP);
        let scene = self.build_scene(&shape);

        let on_pill = self.cursor.is_some_and(|(x, y)| hit_shape.contains(x, y));
        let on_pod = self.cursor.and_then(|(x, y)| scene::pod_at(&scene, x, y));
        let menu_up = self.menu.as_ref().is_some_and(|m| !m.closing);
        let on_menu = menu_up
            && self
                .cursor
                .is_some_and(|(x, y)| self.menu.as_ref().is_some_and(|m| m.rect.contains(x, y)));
        let over = on_pill || on_pod.is_some() || on_menu;

        if !over {
            self.state.hover_blocked = false;
        }

        let hover_ok = self.cfg.notch.input.open_with.hovers()
            && !menu_up
            && !self.state.hover_paused()
            && !self.state.hover_blocked
            && !self.suppressed_by_fullscreen;

        if self.state.sticky && over {
            self.state.sticky_entered = true;
        }
        if self.state.sticky && self.state.sticky_entered && !over {
            self.state.sticky = false;
            self.state.sticky_entered = false;
        }

        let collapse_delay = Duration::from_millis(self.cfg.notch.collapse_delay_ms as u64);
        let hover_opens = hover_ok && (on_pill || on_pod.is_some());
        let target_expand = self.state.set_hovered(
            over && (hover_opens || self.state.is_open()),
            collapse_delay,
        );
        self.state.peeking =
            !self.state.is_open() && (on_pill || on_pod.is_some()) && !self.state.hover_blocked;

        self.state.tick(&self.cfg, target_expand, dt);

        let resting = target_expand == 0.0
            && self.state.expand.value <= 0.02
            && self.state.toast_progress.value <= 0.01;
        let wanted_pods = if resting {
            let slides = self.cfg.notch.effective_slides();
            let on_pill = [
                slides.get(self.state.active).copied(),
                self.state.split[0].shown,
                self.state.split[1].shown,
            ];
            let live = PodCandidates {
                agent: notify::has_activity(),
                timer: timer::view(&self.cfg.notch.timer).running,
                calendar: crate::calendar_bridge::has_upcoming_meeting(
                    self.cfg.notch.pods.calendar_lead_mins,
                ),
                media: self.media_snapshot.has_session && !self.media_snapshot.title.is_empty(),
            };
            layout::wanted_pods(&self.cfg.notch.pods, live, &on_pill)
        } else {
            [None, None]
        };
        self.state.step_pods(wanted_pods, dt);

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
        self.update_regions(qh, &shape, &scene);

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
                buf_w,
                buf_h,
                scale,
                &self.cfg,
                &self.state,
                shape,
                &scene,
                &inputs,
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

        layer.wl_surface().set_buffer_scale(scale_i);
        layer
            .wl_surface()
            .damage_buffer(0, 0, buf_w as i32, buf_h as i32);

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
    use super::layer::{compute_surface_size, MIN_SURFACE_W, SURFACE_H};
    use super::pointer::{
        matches_mouse_trigger, BTN_BACK, BTN_EXTRA, BTN_FORWARD, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT,
        BTN_SIDE,
    };
    use super::*;
    use venu_core::config::MouseTrigger;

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
}
