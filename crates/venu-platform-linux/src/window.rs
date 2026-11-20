//! Wayland Layer-Shell window, input loop, blur region, and frame pacing
//! for Linux (`smithay-client-toolkit` 0.21 + `ext_background_effect_v1`).

use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use ::notify::{self as fs_notify, RecommendedWatcher, RecursiveMode, Watcher};

use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData},
    delegate_dispatch2, delegate_registry,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
        Capability, SeatHandler, SeatState,
    },
    shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};
use wayland_client::{
    globals::registry_queue_init,
    protocol::{wl_callback, wl_keyboard, wl_output, wl_pointer, wl_region, wl_seat, wl_shm, wl_surface},
    Connection, Dispatch, QueueHandle,
};
use wayland_protocols::ext::background_effect::v1::client::{
    ext_background_effect_manager_v1::{self, ExtBackgroundEffectManagerV1},
    ext_background_effect_surface_v1::{self, ExtBackgroundEffectSurfaceV1},
};

use venu_core::config::{
    AppConfig, ClipboardConfig, MouseTrigger, NotchAlign, NotchConfig, SlideKind,
};
use venu_core::flash::FlashClock;
use venu_core::notch::anim::lerp;
use venu_core::notch::geom::{NotchShape, Point as GeomPoint, Segment};
use venu_core::notch::layout::{self, Hit, PodCandidates, Rect, ShelfRow, Target};
use venu_core::notch::menu::{self, MenuCommand, MenuRow, MenuView};
use venu_core::notch::notify::{self, NotificationLevel, UsageSnapshot};
use venu_core::notch::paint::{
    Motion, PaintInputs, Painter, PodDraw, Scene, SegmentDraw, StatsView, Toggle, ToggleStates,
};
use venu_core::notch::shelf::{self, FolderWatcher, Icon, ShelfBackend};
use venu_core::notch::state::{Badge, NotchState};
use venu_core::notch::timer;
use venu_core::platform::{
    AudioControl, Clipboard, GlobalHotkeys, ImageData, MediaProvider, MediaSnapshot,
    NotificationProvider, PowerProvider, PowerState, Renderer2D, SystemStats,
};

use crate::audio::LinuxAudioControl;
use crate::clipboard::LinuxClipboard;
use crate::edge_overlay::EdgeOverlayManager;
use crate::flash::{consume_flash_preview, flash_preview_signal_path, FlashSurface};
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
use crate::wallpaper;
use crate::webhook::{
    ActivityState, WebhookConfig, WebhookEvent, WebhookServer, default_unix_socket_path,
};

/// Minimum logical surface dimensions (wide enough for expanded panel + pods,
/// tall enough for expanded panel + context menu).
const MIN_SURFACE_W: u32 = 1080;
const SURFACE_H: u32 = 520;

/// Extra hover slop around the notch silhouette, in logical pixels.
const HOVER_SLOP: f32 = 4.0;
/// Peak growth of the closed pill under the cursor.
const PEEK_GROW_W: f32 = 6.0;
const PEEK_GROW_H: f32 = 2.0;

/// Linux evdev mouse button codes (`<linux/input-event-codes.h>`).
const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const BTN_MIDDLE: u32 = 0x112;

/// Samples per cubic when flattening `NotchShape` for `wl_region` scanlines.
const SCANLINE_SAMPLES: usize = 32;
/// Cadence for polling system stats, power, audio, toggles, and clipboard.
const SLOW_POLL_INTERVAL: Duration = Duration::from_secs(1);

struct LinuxFolderWatcher {
    _watcher: Option<RecommendedWatcher>,
    rx: Receiver<fs_notify::Result<fs_notify::Event>>,
}

impl FolderWatcher for LinuxFolderWatcher {
    fn is_active(&self) -> bool {
        self._watcher.is_some()
    }

    fn changed(&mut self, timeout: Duration) -> bool {
        if self.rx.recv_timeout(timeout).is_ok() {
            while self.rx.try_recv().is_ok() {}
            true
        } else {
            false
        }
    }
}

struct LinuxShelfBackend;

impl ShelfBackend for LinuxShelfBackend {
    fn open_watch(&self, folder: &str) -> Box<dyn FolderWatcher> {
        let (tx, rx) = mpsc::channel();
        let watcher = fs_notify::recommended_watcher(move |res| {
            let _ = tx.send(res);
        })
        .ok()
        .and_then(|mut w| {
            w.watch(Path::new(folder), RecursiveMode::NonRecursive)
                .ok()
                .map(|()| w)
        });
        Box::new(LinuxFolderWatcher {
            _watcher: watcher,
            rx,
        })
    }

    fn extract_icon(&self, _path: &str) -> Option<Icon> {
        None
    }

    fn open(&self, path: &str) {
        spawn_xdg_open(path);
    }

    fn reveal(&self, path: &str) {
        let target = Path::new(path)
            .parent()
            .and_then(|p| p.to_str())
            .unwrap_or(path);
        spawn_xdg_open(target);
    }
}

fn spawn_xdg_open(target: &str) {
    let trimmed = target.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return;
    }
    let _ = Command::new("xdg-open")
        .arg(trimmed)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// Summary of a Wayland output's identity, logical geometry, and scale factor.
#[derive(Debug, Clone)]
pub struct OutputSummary {
    pub name: String,
    pub position: Option<(i32, i32)>,
    pub size: Option<(i32, i32)>,
    pub scale: i32,
    pub wl_output: wl_output::WlOutput,
}

/// Enumerate all currently known Wayland outputs from `OutputState`.
pub fn list_outputs(output_state: &OutputState) -> Vec<OutputSummary> {
    let mut out = Vec::new();
    for wl_out in output_state.outputs() {
        if let Some(info) = output_state.info(&wl_out) {
            let name = info
                .name
                .clone()
                .unwrap_or_else(|| format!("output-{}", info.id));
            out.push(OutputSummary {
                name,
                position: info.logical_position,
                size: info.logical_size,
                scale: info.scale_factor,
                wl_output: wl_out,
            });
        }
    }
    out
}

/// Find a `WlOutput` matching `name` (case-sensitive, e.g. `"HDMI-A-1"`).
pub fn find_output(output_state: &OutputState, name: &str) -> Option<wl_output::WlOutput> {
    list_outputs(output_state)
        .into_iter()
        .find(|o| o.name == name)
        .map(|o| o.wl_output)
}

/// Approximate a [`NotchShape`] as merged `(x, y, width, height)` integer
/// rectangles for Wayland `wl_region` (input and blur regions).
pub fn shape_scanline_rects(shape: &NotchShape) -> Vec<(i32, i32, i32, i32)> {
    if shape.width() <= 0.0 || shape.height() <= 0.0 {
        return Vec::new();
    }
    let rim = shape.rim();
    let mut poly = Vec::with_capacity(2 + rim.segments.len() * SCANLINE_SAMPLES);
    poly.push(rim.start);
    let mut from = rim.start;
    for segment in rim.segments {
        match segment {
            Segment::Line(to) => {
                poly.push(to);
                from = to;
            }
            Segment::Cubic(c1, c2, to) => {
                for i in 1..=SCANLINE_SAMPLES {
                    let t = i as f32 / SCANLINE_SAMPLES as f32;
                    poly.push(cubic_at(from, c1, c2, to, t));
                }
                from = to;
            }
        }
    }
    poly.push(rim.start);

    let y_start = shape.top.floor() as i32;
    let y_end = shape.bottom.ceil() as i32;
    let mut rects: Vec<(i32, i32, i32, i32)> = Vec::new();

    for y in y_start..y_end {
        let ys = y as f32 + 0.5;
        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;

        for w in poly.windows(2) {
            let (x0, y0) = w[0];
            let (x1, y1) = w[1];
            if (y0 <= ys && y1 > ys) || (y1 <= ys && y0 > ys) {
                let t = (ys - y0) / (y1 - y0);
                let x = x0 + t * (x1 - x0);
                min_x = min_x.min(x);
                max_x = max_x.max(x);
            }
        }

        if min_x.is_finite() && max_x.is_finite() && max_x > min_x {
            let x0 = min_x.floor() as i32;
            let x1 = max_x.ceil() as i32;
            let w = x1 - x0;
            if w > 0 {
                if let Some(last) = rects.last_mut() {
                    if last.0 == x0 && last.2 == w && last.1 + last.3 == y {
                        last.3 += 1;
                        continue;
                    }
                }
                rects.push((x0, y, w, 1));
            }
        }
    }

    rects
}

fn cubic_at(p0: GeomPoint, p1: GeomPoint, p2: GeomPoint, p3: GeomPoint, t: f32) -> GeomPoint {
    let u = 1.0 - t;
    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    (
        a * p0.0 + b * p1.0 + c * p2.0 + d * p3.0,
        a * p0.1 + b * p1.1 + c * p2.1 + d * p3.1,
    )
}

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

    let compositor =
        CompositorState::bind(&globals, &qh).map_err(|e| format!("wl_compositor missing: {e}"))?;
    let layer_shell =
        LayerShell::bind(&globals, &qh).map_err(|e| format!("zwlr_layer_shell_v1 missing: {e}"))?;
    let shm = Shm::bind(&globals, &qh).map_err(|e| format!("wl_shm missing: {e}"))?;

    let (init_w, init_h) = compute_surface_size(&cfg, None);
    let pool = SlotPool::new((init_w * init_h * 4) as usize, &shm)
        .map_err(|e| format!("failed to create wl_shm pool: {e}"))?;

    shelf::set_backend(Arc::new(LinuxShelfBackend));

    let state = NotchState::new(&cfg);

    let media = LinuxMediaProvider::new();
    let media_snapshot = media.snapshot();
    let media_art_gen = media.art_generation();
    let media_art = media.artwork().map(|img| (media_art_gen, img));

    let mut notifications = LinuxNotificationProvider::new();
    notifications.set_enabled(cfg.notch.notifications.enabled);
    notifications.set_toast_duration_secs(
        cfg.notch.notifications.toast_duration_secs.max(1.0) as u64,
    );

    let webhook = if cfg.notch.notifications.enabled {
        match WebhookServer::start(WebhookConfig {
            port: cfg.notch.notifications.webhook_port,
            unix_socket: Some(default_unix_socket_path()),
            allowed_apps: cfg.notch.notifications.allowed_apps.clone(),
        }) {
            Ok(server) => Some(server),
            Err(err) => {
                eprintln!("[venu-webhook] failed to start server: {err}");
                None
            }
        }
    } else {
        None
    };

    let ipc_wake: Arc<dyn Fn() + Send + Sync> = {
        let wake_conn = conn.clone();
        let wake_qh = qh.clone();
        Arc::new(move || {
            let _ = wake_conn.display().sync(&wake_qh, WakeCallback);
            let _ = wake_conn.flush();
        })
    };
    let control_ipc = if options.smoke_secs.is_some() {
        let smoke_sock = std::env::temp_dir()
            .join(format!("venu-control-smoke-{}.sock", std::process::id()));
        match ControlServer::bind_at(smoke_sock, Some(ipc_wake)) {
            Ok(server) => Some(server),
            Err(err) => {
                eprintln!("[venu-ipc] smoke control server disabled: {err}");
                None
            }
        }
    } else {
        match ControlServer::bind_with_wake(Some(ipc_wake)) {
            Ok(server) => Some(server),
            Err(ControlBindError::AlreadyRunning) => {
                return Err("another venu instance is already running".to_owned());
            }
            Err(err) => {
                eprintln!("[venu-ipc] control server disabled: {err}");
                None
            }
        }
    };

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

    let config_path = AppConfig::config_path();
    let config_mtime = std::fs::metadata(&config_path).and_then(|m| m.modified()).ok();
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
                if let (Some(w), Some(parent)) = (watcher.as_mut(), flash_preview_signal_path().parent()) {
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
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    shm: Shm,

    cfg: AppConfig,
    state: NotchState,
    painter: Painter,
    renderer: LinuxRenderer,
    menu: Option<MenuView>,

    media: LinuxMediaProvider,
    media_snapshot: MediaSnapshot,
    media_art: Option<(u64, ImageData)>,
    media_art_gen: u64,
    notifications: LinuxNotificationProvider,
    webhook: Option<WebhookServer>,
    power: LinuxPowerProvider,
    stats: LinuxSystemStats,
    stats_view: StatsView,
    audio: LinuxAudioControl,
    toggles: LinuxToggles,
    toggle_states: ToggleStates,
    clipboard: LinuxClipboard,
    clipboard_history: Vec<String>,
    control_ipc: Option<ControlServer>,
    hotkeys: LinuxGlobalHotkeys,
    tray: LinuxTrayIcon,
    settings_child: Option<Child>,
    config_path: PathBuf,
    config_mtime: Option<SystemTime>,
    wallpaper_image: Option<(String, ImageData)>,
    last_wallpaper_path: String,
    last_plasma_wallpaper: Option<PathBuf>,
    adaptive_accent: Option<[f32; 4]>,
    last_slow_poll: Instant,

    exit: bool,
    first_configure: bool,
    pool: SlotPool,
    width: u32,
    height: u32,
    output_width: Option<u32>,
    scale: i32,
    start: Instant,
    last_tick: Instant,
    frames: u64,
    frame_pending: bool,
    needs_redraw: bool,

    layer: Option<LayerSurface>,
    blur_effect: Option<(ExtBackgroundEffectManagerV1, ExtBackgroundEffectSurfaceV1)>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    cursor: Option<(f32, f32)>,
    left_down: bool,
    right_down: bool,
    scroll_accum: f32,
    keyboard_interactivity: KeyboardInteractivity,

    last_input_rects: Vec<(i32, i32, i32, i32)>,
    last_blur_rects: Vec<(i32, i32, i32, i32)>,
    fullscreen_monitor: Option<FullscreenMonitor>,
    suppressed_by_fullscreen: bool,
    smoke_secs: Option<u64>,

    flash_clock: FlashClock,
    flash_surface: FlashSurface,
    last_flash_tick: Instant,
    flash_enabled_wake: Arc<AtomicBool>,
    selected_output: Option<wl_output::WlOutput>,
    edge_overlay: EdgeOverlayManager,
}

impl LinuxAppLoop {
    fn sync_edge_overlay(&mut self, qh: &QueueHandle<Self>) {
        self.edge_overlay.sync(
            &self.cfg,
            &self.compositor,
            &self.layer_shell,
            &self.shm,
            self.selected_output.as_ref(),
            qh,
        );
    }

    fn surface_center_x(&self) -> f32 {
        self.width as f32 * 0.5 + self.cfg.notch.offset_x as f32
    }

    fn surface_top(&self) -> f32 {
        self.cfg.notch.offset_y.max(0) as f32
    }

    fn blended_size(&self, of: fn(&AppConfig, SlideKind) -> (f32, f32)) -> (f32, f32) {
        let slides = self.cfg.notch.effective_slides();
        if slides.is_empty() {
            return (
                self.cfg.notch.collapsed_width as f32,
                self.cfg.notch.collapsed_height as f32,
            );
        }
        let last = slides.len().saturating_sub(1) as f32;
        let pos = self.state.carousel.value.clamp(0.0, last);
        let i0 = pos.floor() as usize;
        let i1 = (i0 + 1).min(slides.len() - 1);
        let f = pos - i0 as f32;
        let (w0, h0) = of(&self.cfg, slides[i0]);
        let (w1, h1) = of(&self.cfg, slides[i1]);
        (lerp(w0, w1, f), lerp(h0, h1, f))
    }

    fn current_shape(&self) -> NotchShape {
        let t = self.state.expand.value.clamp(0.0, 1.0);
        let (open_w, open_h) = self.blended_size(slide_expanded_size);
        let (shut_w, shut_h) = self.blended_size(slide_collapsed_size);

        let (split_l, split_r) = self.state.split_widths();
        let shut_w = shut_w + split_l + split_r;
        let open_w = open_w.max(shut_w);

        let tp = self.state.toast_progress.value.clamp(0.0, 1.0);
        let base_w = lerp(shut_w, 380.0, tp);
        let base_h = lerp(shut_h, 44.0, tp);

        let peek = self.state.peek.value.clamp(0.0, 1.2) * (1.0 - t);
        let base_w = base_w + PEEK_GROW_W * peek;
        let base_h = base_h + PEEK_GROW_H * peek;

        let w = lerp(base_w, open_w, t);
        let h = lerp(base_h, open_h, t);

        let look = &self.cfg.notch.shape;
        let radius_bottom = look.radius_at(base_h, t);
        let attached = self.cfg.notch.offset_y <= 0;
        let (flare, radius_top) = if attached {
            (look.shoulder_at(t), 0.0)
        } else {
            (0.0, radius_bottom)
        };

        let cx = self.surface_center_x();
        let top = self.surface_top();
        NotchShape {
            left: cx - w * 0.5,
            top,
            right: cx + w * 0.5,
            bottom: top + h,
            radius_top,
            radius_bottom,
            flare,
        }
    }

    fn build_scene(&self, shape: &NotchShape) -> Scene {
        let mut scene = Scene::default();
        let (split_l, split_r) = self.state.split_widths();
        if let Some(kind) = self.state.split[0].visible() {
            scene.segments[0] = Some(SegmentDraw {
                kind,
                left: shape.left,
                right: shape.left + split_l,
                alpha: self.state.split[0].amount(),
            });
        }
        if let Some(kind) = self.state.split[1].visible() {
            scene.segments[1] = Some(SegmentDraw {
                kind,
                left: shape.right - split_r,
                right: shape.right,
                alpha: self.state.split[1].amount(),
            });
        }

        let pod_shoulder = layout::pod_shoulder(shape.flare);
        for (i, slot) in self.state.pods.iter().enumerate() {
            let Some(kind) = slot.visible() else {
                continue;
            };
            let amount = slot.amount();
            let (left, right) = layout::pod_span(
                i,
                amount,
                shape.left,
                shape.right,
                shape.flare,
                kind.width(),
                pod_shoulder,
            );
            let pill_h = self.cfg.notch.collapsed_height as f32;
            let radius = self.cfg.notch.shape.radius_at(pill_h, 0.0);
            let floating = shape.flare <= 0.5;
            scene.pods[i] = Some(PodDraw {
                kind,
                shape: NotchShape {
                    left,
                    top: shape.top,
                    right,
                    bottom: shape.top + pill_h,
                    radius_top: if floating { radius } else { 0.0 },
                    radius_bottom: radius,
                    flare: if floating { 0.0 } else { pod_shoulder },
                },
                alpha: amount,
            });
        }
        scene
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
                            context_used_pct,
                            cost_usd,
                            rate_5h_pct,
                            rate_5h_resets_at,
                            rate_7d_pct,
                            rate_7d_resets_at,
                            updated_at_secs,
                        } => {
                            notify::update_usage(UsageSnapshot {
                                context_used_pct,
                                cost_usd,
                                rate_5h_pct,
                                rate_5h_resets_at,
                                rate_7d_pct,
                                rate_7d_resets_at,
                                updated_at_secs,
                            });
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

        if self.last_slow_poll.elapsed() >= SLOW_POLL_INTERVAL {
            if self.refresh_slow_poll() {
                changed = true;
            }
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
                self.notifications
                    .set_enabled(self.cfg.notch.notifications.enabled);
                self.notifications.set_toast_duration_secs(
                    self.cfg.notch.notifications.toast_duration_secs.max(1.0) as u64,
                );
                self.tray.set_click_through(self.cfg.notch.click_through);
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
        new_stats.power_value = format_power_value(power_state);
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

    fn sync_keyboard_interactivity(&mut self) {
        let desired = if self.state.editing || self.menu.is_some() {
            KeyboardInteractivity::Exclusive
        } else if self.state.is_open() {
            KeyboardInteractivity::OnDemand
        } else {
            KeyboardInteractivity::None
        };
        if desired != self.keyboard_interactivity {
            if let Some(layer) = self.layer.as_ref() {
                layer.set_keyboard_interactivity(desired);
                if !self.needs_redraw && !self.frame_pending {
                    layer.commit();
                }
            }
            self.keyboard_interactivity = desired;
        }
    }

    fn update_regions(&mut self, qh: &QueueHandle<Self>, shape: &NotchShape, scene: &Scene) {
        let Some(layer) = self.layer.as_ref() else {
            return;
        };

        // 1. Input region: empty when click-through or fullscreen-suppressed;
        //    otherwise NotchShape + pods + open menu card.
        let input_rects = if self.cfg.notch.click_through || self.suppressed_by_fullscreen {
            Vec::new()
        } else {
            let mut rects = shape_scanline_rects(shape);
            for pod in scene.pods.iter().flatten() {
                rects.extend(shape_scanline_rects(&pod.shape));
            }
            if let Some(menu) = &self.menu {
                let r = menu.rect;
                rects.push((
                    r.left.floor() as i32,
                    r.top.floor() as i32,
                    (r.right - r.left).ceil().max(1.0) as i32,
                    (r.bottom - r.top).ceil().max(1.0) as i32,
                ));
            }
            rects
        };

        if input_rects != self.last_input_rects {
            let region = self.compositor.wl_compositor().create_region(qh, ());
            for &(x, y, w, h) in &input_rects {
                region.add(x, y, w, h);
            }
            layer.wl_surface().set_input_region(Some(&region));
            region.destroy();
            self.last_input_rects = input_rects;
        }

        // 2. Blur region via ext_background_effect_v1: inset by 1px to mitigate
        //    the 1px compositor halo observed in Spike 2.
        if let Some((_, ref eff)) = self.blur_effect {
            let blur_rects = if self.suppressed_by_fullscreen {
                Vec::new()
            } else {
                let mut rects = shape_scanline_rects(&shape.inset(1.0));
                for pod in scene.pods.iter().flatten() {
                    rects.extend(shape_scanline_rects(&pod.shape.inset(1.0)));
                }
                rects
            };

            if blur_rects != self.last_blur_rects {
                if blur_rects.is_empty() {
                    eff.set_blur_region(None);
                } else {
                    let region = self.compositor.wl_compositor().create_region(qh, ());
                    for &(x, y, w, h) in &blur_rects {
                        region.add(x, y, w, h);
                    }
                    eff.set_blur_region(Some(&region));
                    region.destroy();
                }
                self.last_blur_rects = blur_rects;
            }
        }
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

        let on_pill = self
            .cursor
            .is_some_and(|(x, y)| hit_shape.contains(x, y));
        let on_pod = self.cursor.and_then(|(x, y)| pod_at(&scene, x, y));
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
        let target_expand = self
            .state
            .set_hovered(over && (hover_opens || self.state.is_open()), collapse_delay);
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
                calendar: false,
                media: self.media_snapshot.has_session && !self.media_snapshot.title.is_empty(),
            };
            layout::wanted_pods(&self.cfg.notch.pods, live, &on_pill)
        } else {
            [None, None]
        };
        self.state.step_pods(wanted_pods, dt);

        // Update hover target highlight when expanded.
        if self.state.is_open() && !menu_up {
            self.state.hot = self
                .cursor
                .and_then(|(x, y)| self.target_at(shape, x, y));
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
        };

        let scale = self.scale.max(1) as f32;
        if self.suppressed_by_fullscreen {
            self.renderer.begin_frame(self.width, self.height, scale);
            self.renderer.clear([0.0, 0.0, 0.0, 0.0]);
            self.renderer.end_frame();
        } else {
            self.painter.paint(
                &mut self.renderer,
                self.width,
                self.height,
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
        let width = self.width;
        let height = self.height;
        let stride = width as i32 * 4;

        let (buffer, canvas) = self
            .pool
            .create_buffer(width as i32, height as i32, stride, wl_shm::Format::Argb8888)
            .expect("create wl_shm buffer");

        self.renderer.write_argb8888(canvas);
        self.frames += 1;

        layer
            .wl_surface()
            .damage_buffer(0, 0, width as i32, height as i32);

        if keep_animating {
            self.frame_pending = true;
            layer
                .wl_surface()
                .frame(qh, FrameCallbackData(layer.wl_surface().clone()));
        } else {
            self.frame_pending = false;
        }

        buffer
            .attach_to(layer.wl_surface())
            .expect("buffer attach");
        layer.commit();
    }

    fn request_redraw(&mut self) {
        self.needs_redraw = true;
    }

    fn tick_flash(&mut self, qh: &QueueHandle<Self>) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_flash_tick).as_secs_f32();
        self.last_flash_tick = now;

        let preview = consume_flash_preview();
        if let Some(frame_state) = self.flash_clock.tick(&self.cfg.flash, preview, dt) {
            if !self.flash_surface.is_mapped() {
                let outputs = list_outputs(&self.output_state);
                let target_output = outputs
                    .get(
                        self.cfg
                            .flash
                            .monitor_index
                            .min(outputs.len().saturating_sub(1)),
                    )
                    .map(|o| o.wl_output.clone());
                self.flash_surface.ensure_mapped(
                    &self.compositor,
                    &self.layer_shell,
                    &self.shm,
                    target_output.as_ref(),
                    qh,
                );
            }
            self.flash_surface.draw(&self.cfg.flash, &frame_state, qh);
        } else if self.flash_surface.is_mapped() {
            self.flash_surface.unmap();
        }
    }

    fn target_at(&self, shape: NotchShape, x: f32, y: f32) -> Option<Target> {
        self.targets(shape).into_iter().find(|t| t.contains(x, y))
    }

    fn targets(&self, shape: NotchShape) -> Vec<Target> {
        use venu_core::notch::geom;
        let mut out = Vec::new();
        let slides = self.cfg.notch.effective_slides();
        let Some(slide) = slides.get(self.state.active).copied() else {
            return out;
        };
        let raw = geom::slide_body(shape);
        match slide {
            SlideKind::Media => {
                for (i, button) in geom::media_transport_buttons(raw).into_iter().enumerate() {
                    out.push(Target::round(Hit::Media(i as u8), button));
                }
            }
            SlideKind::Timer => {
                for (i, button) in geom::timer_buttons(raw).into_iter().enumerate() {
                    out.push(Target::round(Hit::Timer(i as u8), button));
                }
            }
            SlideKind::Controls => {
                for (i, tile) in geom::toggle_tiles(raw).into_iter().enumerate() {
                    out.push(Target::rect(Hit::Toggle(i as u8), tile, 12.0));
                }
            }
            SlideKind::Shelf => {
                let snap = shelf::snapshot();
                let grid = layout::shelf_layout(raw, snap.pinned.len(), snap.recent.len());
                for tile in grid.tiles {
                    out.push(Target::rect(
                        Hit::Shelf(tile.row, tile.index),
                        tile.rect,
                        10.0,
                    ));
                }
            }
            SlideKind::Clipboard if self.cfg.notch.clipboard.enabled => {
                let count = self.clipboard_history.len();
                if count > 0 {
                    out.push(Target::rect(
                        Hit::ClipClear,
                        layout::clipboard_clear_button(raw),
                        8.0,
                    ));
                }
                for (i, row) in layout::clipboard_rows(raw, count).into_iter().enumerate() {
                    out.push(Target::rect(Hit::Clip(i), row, 7.0));
                }
            }
            SlideKind::Status => {
                out.push(Target::round(Hit::StatusPlus, geom::status_plus_button(raw)));
                let list =
                    layout::status_list(geom::status_list_column(raw), self.cfg.status.items.len());
                for (i, row) in list.items.into_iter().enumerate() {
                    out.push(Target::rect(Hit::StatusRow(i), row.inset(-4.0, 0.0), 8.0));
                }
                if let Some(add) = list.add {
                    out.push(Target::rect(Hit::StatusAdd, add.inset(-4.0, 0.0), 8.0));
                }
                let split = raw.left + (raw.right - raw.left) * venu_core::notch::theme::SPLIT_RATIO;
                out.push(Target::rect(
                    Hit::Focus,
                    Rect::new(raw.left - 6.0, raw.top + 20.0, split - 12.0, raw.bottom),
                    10.0,
                ));
            }
            SlideKind::Notifications => {
                let store = notify::global_store();
                let store = store.read();
                if self.state.selected_notification_id.is_some() {
                    out.push(Target::rect(
                        Hit::NotifBack,
                        geom::notification_back_button(raw),
                        8.0,
                    ));
                    out.push(Target::rect(
                        Hit::NotifDismiss,
                        geom::notification_dismiss_button(raw),
                        8.0,
                    ));
                } else {
                    if !store.items.is_empty() {
                        out.push(Target::rect(
                            Hit::NotifClear,
                            geom::notification_clear_button(raw),
                            8.0,
                        ));
                    }
                    let rows = geom::notification_row_count(raw).min(store.items.len());
                    for i in 0..rows {
                        out.push(Target::rect(
                            Hit::NotifRow(i),
                            geom::notification_item_rect(raw, i),
                            8.0,
                        ));
                    }
                }
            }
            _ => {}
        }
        if self.state.is_open() && slides.len() > 1 {
            for (i, r) in layout::slide_dot_rects(shape, slides.len())
                .into_iter()
                .enumerate()
            {
                out.push(Target::rect(Hit::SlideDot(i), r, 6.0));
            }
        }
        out
    }

    fn handle_left_click(&mut self, x: f32, y: f32) {
        if let Some(mut menu) = self.menu.take() {
            if menu.rect.contains(x, y) {
                if let Some(cmd) = menu.choose(x, y) {
                    self.apply_menu_command(cmd);
                }
            } else {
                menu.close();
                if self.state.editing {
                    self.state.cancel_edit();
                }
            }
            self.request_redraw();
            return;
        }

        let shape = self.current_shape();
        if !self.state.is_open() {
            if self.state.editing {
                self.state.cancel_edit();
            }
            if self.cfg.notch.input.open_with.clicks()
                && self.cfg.notch.input.mouse_trigger == MouseTrigger::Off
            {
                self.state.open_sticky();
                self.request_redraw();
            }
            return;
        }

        if let Some(target) = self.target_at(shape, x, y) {
            if self.state.editing
                && !matches!(target.hit, Hit::Focus | Hit::StatusAdd | Hit::StatusPlus)
            {
                self.state.cancel_edit();
            }
            self.state.press(target, x, y);
            match target.hit {
                Hit::Pill(0) | Hit::Media(0) => self.media.prev_track(),
                Hit::Pill(1) | Hit::Media(1) => self.media.play_pause(),
                Hit::Pill(_) | Hit::Media(_) => self.media.next_track(),
                Hit::Timer(0) => timer::reset(),
                Hit::Timer(1) => timer::toggle(&self.cfg.notch.timer),
                Hit::Timer(_) => timer::skip(&self.cfg.notch.timer),
                Hit::Toggle(i) => {
                    if let Some(toggle) = Toggle::ALL.get(i as usize) {
                        self.flip_toggle(*toggle);
                    }
                }
                Hit::Shelf(row, index) => {
                    let snap = shelf::snapshot();
                    let list = match row {
                        ShelfRow::Pinned => &snap.pinned,
                        ShelfRow::Recent => &snap.recent,
                    };
                    if let Some(entry) = list.get(index) {
                        shelf::open(&entry.path);
                    }
                }
                Hit::ClipClear => self.clipboard_history.clear(),
                Hit::Clip(index) => {
                    if let Some(text) = self.clipboard_history.get(index).cloned() {
                        if self.clipboard.write_text(&text).is_ok() {
                            self.state.flash(Badge::Copied);
                        }
                    }
                }
                Hit::Focus => self.state.begin_edit(&self.cfg),
                Hit::StatusRow(idx) => {
                    if let Some(item) = self.cfg.status.items.get_mut(idx) {
                        item.done = !item.done;
                        self.state.dirty = true;
                    }
                }
                Hit::StatusAdd | Hit::StatusPlus => {
                    if self.cfg.status.items.len() < layout::STATUS_MAX_ITEMS {
                        self.state.begin_add();
                    }
                }
                Hit::NotifBack => self.state.selected_notification_id = None,
                Hit::NotifDismiss => {
                    if let Some(id) = self.state.selected_notification_id.take() {
                        notify::global_store().write().dismiss_item(id);
                    }
                }
                Hit::NotifClear => notify::global_store().write().clear_all(),
                Hit::NotifRow(index) => {
                    let store = notify::global_store();
                    let id = store.read().items.get(index).map(|item| item.id);
                    if let Some(id) = id {
                        self.state.selected_notification_id = Some(id);
                        store.write().mark_read(id);
                    }
                }
                Hit::SlideDot(idx) => {
                    self.state.cancel_edit();
                    self.state
                        .step_slide(idx as i32 - self.state.active as i32, &self.cfg);
                }
            }
            self.request_redraw();
        } else if self.state.editing {
            self.state.cancel_edit();
            self.request_redraw();
        }
    }

    fn flip_toggle(&mut self, toggle: Toggle) {
        match toggle {
            Toggle::Mic => {
                let next = !self.audio.mic_muted().unwrap_or(false);
                self.audio.set_mic_muted(next);
            }
            Toggle::Sound => {
                let next = !self.audio.is_muted().unwrap_or(false);
                self.audio.set_muted(next);
            }
            Toggle::DarkMode => {
                let next = !self.toggles.is_dark_mode().unwrap_or(false);
                if let Err(err) = self.toggles.set_dark_mode(next) {
                    eprintln!("[venu-toggles] dark mode toggle failed: {err}");
                }
            }
            Toggle::KeepAwake => {
                let next = !self.toggles.is_keep_awake();
                if let Err(err) = self.toggles.set_keep_awake(next) {
                    eprintln!("[venu-toggles] keep-awake toggle failed: {err}");
                }
            }
        }
        self.refresh_toggle_states();
    }

    fn open_context_menu(&mut self, x: f32, y: f32) {
        let mut rows = vec![
            MenuRow::toggle(
                MenuCommand::TogglePin,
                "Pin open",
                menu::glyph::PIN,
                self.state.pinned,
            ),
            if self.state.hover_paused() {
                MenuRow::item(MenuCommand::ResumeHover, "Resume hover", menu::glyph::PAUSE)
            } else {
                MenuRow::item(MenuCommand::PauseHover, "Pause hover", menu::glyph::PAUSE)
            },
            MenuRow::toggle(
                MenuCommand::ToggleClickThrough,
                "Click-through",
                menu::glyph::POINTER,
                self.cfg.notch.click_through,
            ),
            MenuRow::Pair(
                menu::Half {
                    command: MenuCommand::PreviousPage,
                    label: "Prev",
                    glyph: menu::glyph::PREVIOUS,
                },
                menu::Half {
                    command: MenuCommand::NextPage,
                    label: "Next",
                    glyph: menu::glyph::NEXT,
                },
            ),
        ];
        if self.state.is_open() {
            rows.push(MenuRow::item(
                MenuCommand::Close,
                "Close notch",
                menu::glyph::CLOSE,
            ));
        }
        rows.push(MenuRow::item(
            MenuCommand::Settings,
            "Open Settings",
            menu::glyph::SETTINGS,
        ));
        rows.push(MenuRow::Separator);
        rows.push(MenuRow::danger(
            MenuCommand::Quit,
            "Quit Venu",
            menu::glyph::POWER,
        ));

        let frame = Rect::new(
            4.0,
            4.0,
            self.width as f32 - 4.0,
            (self.height as f32 - 4.0).min(menu::MAX_H),
        );
        self.menu = Some(MenuView::new(rows, (x, y), frame));
        self.request_redraw();
    }

    fn open_settings(&mut self) {
        if let Some(mut child) = self.settings_child.take() {
            match child.try_wait() {
                Ok(None) => {
                    self.settings_child = Some(child);
                    return;
                }
                Ok(Some(_)) => {}
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        }

        // Launch the eframe Settings window in a dedicated `--settings` subprocess so
        // `winit` owns the main thread of its process without conflicting with the
        // Wayland layer-shell event loop; config edits sync back via `config.json` mtime.
        match std::env::current_exe() {
            Ok(exe) => match Command::new(exe)
                .arg("--settings")
                .env("VENU_SETTINGS_CHILD", "1")
                .stdin(Stdio::null())
                .spawn()
            {
                Ok(child) => self.settings_child = Some(child),
                Err(err) => eprintln!("[venu-settings] failed to spawn settings process: {err}"),
            },
            Err(err) => eprintln!("[venu-settings] failed to resolve current_exe: {err}"),
        }
    }

    fn refresh_wallpaper_and_accent(&mut self) -> bool {
        let mut changed = false;
        let configured = self.cfg.wallpaper.path.trim().to_owned();
        if configured != self.last_wallpaper_path {
            self.last_wallpaper_path = configured.clone();
            self.wallpaper_image = if configured.is_empty() {
                None
            } else {
                match wallpaper::load_wallpaper_preview(Path::new(&configured), 512) {
                    Ok(img) => Some((configured, img)),
                    Err(err) => {
                        eprintln!("[venu-wallpaper] failed to load {configured}: {err}");
                        None
                    }
                }
            };
            changed = true;
        }

        let default_accent = NotchConfig::default().accent;
        let uses_adaptive_slot = self.cfg.notch.accent == default_accent
            || self.adaptive_accent == Some(self.cfg.notch.accent);
        if uses_adaptive_slot {
            let active_wp = wallpaper::active_plasma_wallpaper();
            if active_wp != self.last_plasma_wallpaper {
                self.last_plasma_wallpaper = active_wp.clone();
                if let Some(wp) = active_wp {
                    if let Ok(accent) = wallpaper::extract_accent_from_path(&wp) {
                        self.adaptive_accent = Some(accent);
                        if self.cfg.notch.accent != accent {
                            self.cfg.notch.accent = accent;
                            changed = true;
                        }
                    }
                }
            }
        }

        changed
    }

    fn apply_menu_command(&mut self, cmd: MenuCommand) {
        match cmd {
            MenuCommand::Settings => self.open_settings(),
            MenuCommand::TogglePin => {
                self.state.toggle_pinned();
                self.tray.set_pinned(self.state.pinned);
            }
            MenuCommand::PauseHover => self.state.pause_hover(Some(Duration::from_secs(300))),
            MenuCommand::ResumeHover => self.state.pause_hover(None),
            MenuCommand::NextPage => self.state.step_slide(1, &self.cfg),
            MenuCommand::PreviousPage => self.state.step_slide(-1, &self.cfg),
            MenuCommand::ToggleClickThrough => {
                self.cfg.notch.click_through = !self.cfg.notch.click_through;
                self.state.dirty = true;
                self.state.flash_click_through();
                self.tray.set_click_through(self.cfg.notch.click_through);
            }
            MenuCommand::Close => self.state.close_now(),
            MenuCommand::Quit => self.exit = true,
            _ => {}
        }
        self.request_redraw();
    }
}

fn format_power_value(power: PowerState) -> String {
    match power.battery_percent {
        Some(pct) if power.charging => format!("+{:.0}%", pct),
        Some(pct) if power.on_ac => format!("AC {:.0}%", pct),
        Some(pct) => format!("{:.0}%", pct),
        None if power.on_ac => "AC".to_string(),
        None => String::new(),
    }
}

fn pod_at(scene: &Scene, x: f32, y: f32) -> Option<layout::PodKind> {
    scene
        .pods
        .iter()
        .flatten()
        .find(|p| p.shape.contains(x, y))
        .map(|p| p.kind)
}

fn override_or(value: u32, base: f32, floor: f32) -> f32 {
    if value > 0 {
        (value as f32).max(floor)
    } else {
        base
    }
}

fn slide_collapsed_size(cfg: &AppConfig, slide: SlideKind) -> (f32, f32) {
    let base_w = cfg.notch.collapsed_width as f32;
    let base_h = cfg.notch.collapsed_height as f32;
    match slide {
        SlideKind::Marquee => (
            override_or(cfg.marquee.collapsed_width, base_w, 40.0),
            override_or(cfg.marquee.collapsed_height, base_h, 16.0),
        ),
        SlideKind::Stats => (base_w.max(260.0), base_h.max(30.0)),
        SlideKind::Media => (base_w.max(300.0), base_h),
        _ => (base_w, base_h),
    }
}

fn slide_expanded_size(cfg: &AppConfig, slide: SlideKind) -> (f32, f32) {
    let (min_w, min_h) = slide_collapsed_size(cfg, slide);
    let base_w = (cfg.notch.expanded_width as f32).max(min_w);
    let base_h = (cfg.notch.expanded_height as f32).max(min_h);
    match slide {
        SlideKind::Wallpaper => (
            override_or(cfg.wallpaper.panel_width, base_w, min_w),
            override_or(cfg.wallpaper.panel_height, base_h, min_h),
        ),
        SlideKind::Marquee => (
            override_or(cfg.marquee.panel_width, base_w, min_w),
            override_or(cfg.marquee.panel_height, base_h, min_h),
        ),
        SlideKind::Stats => (base_w.max(min_w), base_h.max(164.0)),
        SlideKind::Media => (
            override_or(
                cfg.notch.media.panel_width,
                venu_core::config::MediaConfig::AUTO_WIDTH.max(min_w),
                min_w,
            ),
            override_or(
                cfg.notch.media.panel_height,
                venu_core::config::MediaConfig::AUTO_HEIGHT.max(min_h),
                min_h,
            ),
        ),
        _ => (base_w, base_h),
    }
}

/// Compute the logical `(width, height)` for the layer-shell surface so the
/// expanded panel, its top flares, satellite pods, and horizontal offset
/// fit without clipping.
fn compute_surface_size(cfg: &AppConfig, output_width: Option<u32>) -> (u32, u32) {
    let mut max_expanded_w = cfg.notch.expanded_width as f32;
    let mut max_expanded_h = cfg.notch.expanded_height as f32;
    let mut widest_pill = cfg.notch.collapsed_width as f32;
    for &slide in cfg.notch.effective_slides() {
        let (ew, eh) = slide_expanded_size(cfg, slide);
        let (cw, ch) = slide_collapsed_size(cfg, slide);
        max_expanded_w = max_expanded_w.max(ew).max(cw);
        max_expanded_h = max_expanded_h.max(eh).max(ch);
        widest_pill = widest_pill.max(cw);
    }

    let shoulder = cfg
        .notch
        .shape
        .shoulder_at(0.0)
        .max(cfg.notch.shape.shoulder_at(1.0));
    let pod_reach = layout::max_pod_reach(&cfg.notch.pods, shoulder);
    let split_extra = layout::max_split_extra(&cfg.notch.split);
    let offset_margin = cfg.notch.offset_x.unsigned_abs() as f32 * 2.0 + 32.0;

    let expanded_footprint = max_expanded_w + 2.0 * shoulder + 2.0 * pod_reach;
    let pill_footprint = widest_pill + split_extra + 2.0 * shoulder + 2.0 * pod_reach;
    let needed_w = (expanded_footprint.max(pill_footprint) + offset_margin).ceil() as u32;
    let mut w = needed_w.max(MIN_SURFACE_W);
    if let Some(out_w) = output_width.filter(|&v| v > 0) {
        w = w.min(out_w);
    }

    let needed_h = (max_expanded_h + cfg.notch.offset_y.max(0) as f32 + 32.0).ceil() as u32;
    let h = needed_h.max(SURFACE_H);
    (w, h)
}

// ---------------------------------------------------------------------------
// Wayland / SCTK handler implementations
// ---------------------------------------------------------------------------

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

impl CompositorHandler for LinuxAppLoop {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        self.scale = new_factor.max(1);
        self.request_redraw();
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        _time: u32,
    ) {
        if self.flash_surface.owns_surface(surface) {
            self.flash_surface.on_frame_callback();
            self.tick_flash(qh);
            return;
        }
        if self.edge_overlay.owns_surface(surface) {
            self.edge_overlay.on_frame_callback(surface, &self.cfg, qh);
            return;
        }
        self.frame_pending = false;
        self.draw(qh);
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for LinuxAppLoop {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
        self.sync_edge_overlay(qh);
    }

    fn update_output(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
        self.sync_edge_overlay(qh);
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
        self.sync_edge_overlay(qh);
    }
}

impl LayerShellHandler for LinuxAppLoop {
    fn closed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, layer: &LayerSurface) {
        if self.flash_surface.owns_layer(layer) {
            self.flash_surface.unmap();
            return;
        }
        if self.edge_overlay.handle_closed(layer) {
            return;
        }
        self.exit = true;
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        if self.flash_surface.owns_layer(layer) {
            self.flash_surface.on_configure(configure, &self.cfg.flash, qh);
            return;
        }
        if self.edge_overlay.handle_configure(layer, &configure, &self.cfg, qh) {
            return;
        }
        let (fallback_w, fallback_h) = compute_surface_size(&self.cfg, self.output_width);
        self.width = NonZeroU32::new(configure.new_size.0).map_or(fallback_w, NonZeroU32::get);
        self.height = NonZeroU32::new(configure.new_size.1).map_or(fallback_h, NonZeroU32::get);

        if self.first_configure {
            self.first_configure = false;
            self.draw(qh);
        } else {
            self.request_redraw();
        }
    }
}

impl SeatHandler for LinuxAppLoop {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            if let Ok(kb) = self.seat_state.get_keyboard(qh, &seat, None) {
                self.keyboard = Some(kb);
            }
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            if let Ok(ptr) = self.seat_state.get_pointer(qh, &seat) {
                self.pointer = Some(ptr);
            }
        }
    }

    fn remove_capability(
        &mut self,
        _conn: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard {
            if let Some(kb) = self.keyboard.take() {
                kb.release();
            }
        }
        if capability == Capability::Pointer {
            if let Some(ptr) = self.pointer.take() {
                ptr.release();
            }
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl KeyboardHandler for LinuxAppLoop {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _surface: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _keysyms: &[Keysym],
    ) {
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _surface: &wl_surface::WlSurface,
        _: u32,
    ) {
    }

    fn press_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        match event.keysym {
            Keysym::Escape => {
                if let Some(mut menu) = self.menu.take() {
                    menu.close();
                    self.menu = Some(menu);
                } else if self.state.editing {
                    self.state.cancel_edit();
                } else if self.state.is_open() {
                    self.state.close_now();
                }
                self.request_redraw();
            }
            Keysym::Up if self.menu.is_some() => {
                if let Some(menu) = &mut self.menu {
                    menu.step_keyboard(false);
                }
                self.request_redraw();
            }
            Keysym::Down if self.menu.is_some() => {
                if let Some(menu) = &mut self.menu {
                    menu.step_keyboard(true);
                }
                self.request_redraw();
            }
            Keysym::Left if !self.state.editing && self.menu.is_none() && self.state.is_open() => {
                self.state.step_slide(-1, &self.cfg);
                self.request_redraw();
            }
            Keysym::Right
                if !self.state.editing && self.menu.is_none() && self.state.is_open() =>
            {
                self.state.step_slide(1, &self.cfg);
                self.request_redraw();
            }
            Keysym::Return | Keysym::KP_Enter => {
                if let Some(mut menu) = self.menu.take() {
                    if let Some(cmd) = menu.choose_highlighted() {
                        self.apply_menu_command(cmd);
                    }
                    self.request_redraw();
                } else if self.state.editing {
                    self.state.commit_edit(&mut self.cfg);
                    self.request_redraw();
                }
            }
            Keysym::BackSpace if self.state.editing => {
                self.state.backspace();
                self.request_redraw();
            }
            _ if self.state.editing => {
                if let Some(utf8) = event.utf8.as_deref() {
                    for ch in utf8.chars().filter(|c| !c.is_control()) {
                        self.state.type_char(ch);
                    }
                    self.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn repeat_key(
        &mut self,
        conn: &Connection,
        qh: &QueueHandle<Self>,
        keyboard: &wl_keyboard::WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        self.press_key(conn, qh, keyboard, serial, event);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        _event: KeyEvent,
    ) {
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _serial: u32,
        _modifiers: Modifiers,
        _raw_modifiers: RawModifiers,
        _layout: u32,
    ) {
    }
}

impl PointerHandler for LinuxAppLoop {
    fn pointer_frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _pointer: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        use PointerEventKind::*;
        let Some(layer) = self.layer.as_ref() else {
            return;
        };
        let my_surface = layer.wl_surface().clone();

        for event in events {
            if event.surface != my_surface {
                continue;
            }
            let pos = (event.position.0 as f32, event.position.1 as f32);
            match event.kind {
                Enter { .. } | Motion { .. } => {
                    self.cursor = Some(pos);
                    self.request_redraw();
                }
                Leave { .. } => {
                    self.cursor = None;
                    self.state.hot = None;
                    self.request_redraw();
                }
                Press { button, .. } => {
                    self.cursor = Some(pos);
                    if button == BTN_LEFT {
                        self.left_down = true;
                    } else if button == BTN_RIGHT {
                        self.right_down = true;
                    }
                    if self.left_down && self.right_down {
                        self.cfg.notch.click_through = !self.cfg.notch.click_through;
                        self.state.dirty = true;
                        self.state.flash(Badge::ClickThrough);
                        self.request_redraw();
                    } else if button == BTN_LEFT {
                        self.handle_left_click(pos.0, pos.1);
                    } else if button == BTN_RIGHT {
                        self.open_context_menu(pos.0, pos.1);
                    } else if button == BTN_MIDDLE {
                        self.state.toggle_open();
                        self.request_redraw();
                    }
                }
                Release { button, .. } => {
                    if button == BTN_LEFT {
                        self.left_down = false;
                    } else if button == BTN_RIGHT {
                        self.right_down = false;
                    }
                    if self.state.press.is_some() {
                        self.state.press = None;
                        self.request_redraw();
                    }
                }
                Axis {
                    horizontal,
                    vertical,
                    ..
                } => {
                    if self.cfg.notch.scroll_pages().applies(self.state.is_open()) {
                        let mut steps = 0i32;
                        if vertical.discrete != 0 {
                            steps = if vertical.discrete > 0 { 1 } else { -1 };
                            self.scroll_accum = 0.0;
                        } else if horizontal.discrete != 0 {
                            steps = if horizontal.discrete > 0 { 1 } else { -1 };
                            self.scroll_accum = 0.0;
                        } else if vertical.value120 != 0 || horizontal.value120 != 0 {
                            let delta = if vertical.value120.abs() >= horizontal.value120.abs() {
                                vertical.value120
                            } else {
                                horizontal.value120
                            };
                            self.scroll_accum += delta as f32;
                            while self.scroll_accum >= 120.0 {
                                steps += 1;
                                self.scroll_accum -= 120.0;
                            }
                            while self.scroll_accum <= -120.0 {
                                steps -= 1;
                                self.scroll_accum += 120.0;
                            }
                        } else {
                            let delta = if vertical.absolute.abs() >= horizontal.absolute.abs() {
                                vertical.absolute as f32
                            } else {
                                horizontal.absolute as f32
                            };
                            self.scroll_accum += delta;
                            if self.scroll_accum.abs() >= 15.0 {
                                steps = if self.scroll_accum > 0.0 { 1 } else { -1 };
                                self.scroll_accum = 0.0;
                            }
                        }

                        if steps != 0 {
                            if !self.state.is_open() {
                                self.state.face_override = true;
                            }
                            self.state.step_slide(steps, &self.cfg);
                            self.request_redraw();
                        }
                    }
                }
            }
        }
    }
}

impl ShmHandler for LinuxAppLoop {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_registry!(LinuxAppLoop);

impl ProvidesRegistryState for LinuxAppLoop {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

delegate_dispatch2!(LinuxAppLoop);

impl Dispatch<ExtBackgroundEffectManagerV1, ()> for LinuxAppLoop {
    fn event(
        _: &mut Self,
        _: &ExtBackgroundEffectManagerV1,
        _: ext_background_effect_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtBackgroundEffectSurfaceV1, ()> for LinuxAppLoop {
    fn event(
        _: &mut Self,
        _: &ExtBackgroundEffectSurfaceV1,
        _: ext_background_effect_surface_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

struct WakeCallback;

impl Dispatch<wl_callback::WlCallback, WakeCallback> for LinuxAppLoop {
    fn event(
        _: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        _: &WakeCallback,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_region::WlRegion, ()> for LinuxAppLoop {
    fn event(
        _: &mut Self,
        _: &wl_region::WlRegion,
        _: wl_region::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scanline_rects_non_empty_and_inset_smaller() {
        let shape = NotchShape {
            left: 116.0,
            top: 0.0,
            right: 304.0,
            bottom: 34.0,
            radius_top: 0.0,
            radius_bottom: 17.0,
            flare: 16.0,
        };
        let outer = shape_scanline_rects(&shape);
        let inner = shape_scanline_rects(&shape.inset(1.0));
        assert!(!outer.is_empty());
        assert!(!inner.is_empty());

        let outer_area: i64 = outer.iter().map(|&(_, _, w, h)| (w * h) as i64).sum();
        let inner_area: i64 = inner.iter().map(|&(_, _, w, h)| (w * h) as i64).sum();
        assert!(
            inner_area < outer_area,
            "1px inset blur region ({inner_area}) should be strictly smaller than outer ({outer_area})"
        );
    }

    #[test]
    fn scanline_rects_empty_on_zero_shape() {
        let empty = NotchShape {
            left: 10.0,
            top: 10.0,
            right: 10.0,
            bottom: 10.0,
            radius_top: 0.0,
            radius_bottom: 0.0,
            flare: 0.0,
        };
        assert!(shape_scanline_rects(&empty).is_empty());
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
}
