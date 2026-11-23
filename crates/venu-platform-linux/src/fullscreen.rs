//! Persistent fullscreen detection on KDE Plasma 6 (KWin Wayland) via
//! `org.kde.kwin.Scripting` D-Bus.
//!
//! Runs on a background thread so the Wayland event loop is never blocked.
//! On non-KWin compositors or when the session bus is unavailable, it
//! degrades gracefully and reports `false`, while [`FullscreenMonitor::available`]
//! and [`FullscreenMonitor::last_error`] tell the UI *why* it is not suppressing.

use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, AtomicU8, Ordering},
    mpsc, Arc, Mutex,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use zbus::{blocking::connection, interface};

/// Marker the KWin script reports when a fullscreen window exists but KWin did
/// not expose its output (`window.output` is missing on older Plasma versions).
const ANY_OUTPUT: &str = "*";

/// Minimum gap between Wayland-loop wake-ups caused by KWin reports.
const WAKE_INTERVAL: Duration = Duration::from_millis(50);

/// Pokes the Wayland event queue so the frame loop runs right after a report.
type WakeFn = Arc<dyn Fn() + Send + Sync>;
/// Filled once the window loop exists; the monitor may start before that.
type WakeSlot = Arc<Mutex<Option<WakeFn>>>;

/// How long the KWin script may stay silent after `run` before the watcher is
/// reported as unavailable — a script that fails to execute still lets
/// `loadScript`/`run` succeed, so the first report is the only real proof.
const REPORT_TIMEOUT: Duration = Duration::from_secs(10);

/// Availability of the KWin watcher, shared between the monitor thread and the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Availability {
    /// The background thread is still starting up (or the first report is pending).
    #[default]
    Starting,
    /// The script loaded, ran and reported at least once.
    Available,
    /// Setup or execution failed; `last_error` explains what.
    Unavailable,
}

impl Availability {
    fn as_u8(self) -> u8 {
        match self {
            Self::Starting => 0,
            Self::Available => 1,
            Self::Unavailable => 2,
        }
    }

    fn from_u8(raw: u8) -> Self {
        match raw {
            1 => Self::Available,
            2 => Self::Unavailable,
            _ => Self::Starting,
        }
    }
}

/// State machine behind [`FullscreenMonitor::available`]/[`last_error`].
///
/// Kept separate from the D-Bus code so transitions are unit-testable: only a
/// real report turns the watcher `Available`, and every failure of any step
/// (bus, script file, `loadScript`, `run`, silence, thread exit) makes it
/// `Unavailable` with a human-readable reason instead of looking like
/// "not fullscreen".
#[derive(Debug, Default)]
struct Status {
    availability: AtomicU8,
    last_error: Mutex<Option<String>>,
}

impl Status {
    fn availability(&self) -> Availability {
        Availability::from_u8(self.availability.load(Ordering::Relaxed))
    }

    fn available(&self) -> bool {
        self.availability() == Availability::Available
    }

    fn last_error(&self) -> Option<String> {
        self.last_error
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }

    fn mark_available(&self) {
        // Clearing the error is part of the transition: a later success must not
        // leave a stale failure visible in Settings.
        *self
            .last_error
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = None;
        self.availability
            .store(Availability::Available.as_u8(), Ordering::Relaxed);
    }

    fn mark_unavailable(&self, reason: impl Into<String>) {
        *self
            .last_error
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(reason.into());
        self.availability
            .store(Availability::Unavailable.as_u8(), Ordering::Relaxed);
    }
}

/// A window's frame in the compositor's global logical coordinates.
///
/// KWin and the notch's surface origin both talk logical pixels, so fractional
/// scaling never enters the comparison: no scale factor is applied here.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl WindowRect {
    /// True when this rect, grown by `margin`, overlaps `(left, top, right, bottom)`.
    pub fn overlaps(&self, notch: (f64, f64, f64, f64), margin: f64) -> bool {
        // A negative margin would invert the growth and answer the opposite
        // question; a non-finite one would make every comparison false. Treat
        // both as "no margin" rather than papering over a caller bug with a
        // silent always-on or always-off result.
        let margin = if margin.is_finite() {
            margin.max(0.0)
        } else {
            0.0
        };
        let left = self.x - margin;
        let top = self.y - margin;
        let right = self.x + self.width + margin;
        let bottom = self.y + self.height + margin;
        // Strict comparisons: a window that merely touches the notch's edge is
        // beside it, not over it.
        left < notch.2 && right > notch.0 && top < notch.3 && bottom > notch.1
    }
}

/// The window set KWin last published, plus whether it could measure windows.
///
/// `geometry_available = false` means the script could not read
/// `frameGeometry`/`clientGeometry` on this Plasma version: callers must then
/// fall back to plain fullscreen detection instead of believing the (empty)
/// list as "nothing is near the notch".
#[derive(Debug, Clone, Default)]
pub struct WindowReport {
    pub geometry_available: bool,
    pub windows: Vec<WindowRect>,
}

/// Parses the line-based payload produced by the KWin script.
///
/// Deliberately total: a script version mismatch has to degrade to "fewer
/// windows", never to a panic or a wrong rectangle, so malformed lines are
/// dropped and unknown lines are ignored. A missing `END` is tolerated for the
/// same reason — the receiver keeps the last complete report it can parse.
pub fn parse_window_report(payload: &str) -> WindowReport {
    let mut report = WindowReport {
        // Optimistic: scripts from before window geometry existed send neither
        // `GEO` nor `WIN`, and must not be read as "geometry is broken".
        geometry_available: true,
        windows: Vec::new(),
    };
    for line in payload.lines() {
        let mut fields = line.split('\t');
        match fields.next() {
            Some("GEO") => {
                // Anything but an explicit `ok` is a degradation, so a future
                // script can report its own reason without a Rust change.
                if fields.next() != Some("ok") {
                    report.geometry_available = false;
                }
            }
            Some("WIN") => {
                // WIN, output, x, y, w, h — six fields. The output is accepted
                // and discarded: the rectangle is already global, and dropping
                // a window that sits on another output but overlaps this one
                // would be the wrong call, not a safe one.
                let parsed = fields.next().and_then(|_output| {
                    let mut nums = [0.0f64; 4];
                    for slot in nums.iter_mut() {
                        *slot = fields.next()?.trim().parse::<f64>().ok()?;
                    }
                    Some(nums)
                });
                let Some([x, y, width, height]) = parsed else {
                    continue;
                };
                let sane = [x, y, width, height].iter().all(|value| value.is_finite())
                    && width >= 0.0
                    && height >= 0.0;
                if sane {
                    report.windows.push(WindowRect {
                        x,
                        y,
                        width,
                        height,
                    });
                }
            }
            _ => {}
        }
    }
    report
}

/// One message from the KWin probe.
///
/// Both interface members share a channel so the receiver sees the script's
/// state in the order it was published: a fullscreen report and a window report
/// from the same `report()` call can never arrive out of order.
enum ProbeMsg {
    Fullscreen(bool, String),
    Windows(String),
}

struct ProbeReceiver {
    tx: mpsc::Sender<ProbeMsg>,
}

#[interface(name = "org.venu.FsProbe")]
impl ProbeReceiver {
    fn report(&self, fullscreen: bool, outputs: String) {
        let _ = self.tx.send(ProbeMsg::Fullscreen(fullscreen, outputs));
    }

    fn report_windows(&self, payload: String) {
        let _ = self.tx.send(ProbeMsg::Windows(payload));
    }
}

/// Non-blocking handle to a background KWin fullscreen monitor.
pub struct FullscreenMonitor {
    active: Arc<AtomicBool>,
    target_output: Arc<Mutex<String>>,
    stop: Arc<AtomicBool>,
    status: Arc<Status>,
    windows: Arc<Mutex<WindowReport>>,
    /// Poked whenever KWin publishes a new window set. The Wayland loop is
    /// otherwise woken about once a second, which would make the notch fold a
    /// whole second after a window slid under it.
    wake: WakeSlot,
    handle: Option<JoinHandle<()>>,
}

impl FullscreenMonitor {
    /// Start monitoring fullscreen windows for `target_output` (empty = any output).
    pub fn start(target_output: String) -> Self {
        let active = Arc::new(AtomicBool::new(false));
        let target_output = Arc::new(Mutex::new(target_output));
        let stop = Arc::new(AtomicBool::new(false));
        let status = Arc::new(Status::default());
        let windows = Arc::new(Mutex::new(WindowReport::default()));
        let wake = Arc::new(Mutex::new(None));

        let active_bg = Arc::clone(&active);
        let target_bg = Arc::clone(&target_output);
        let stop_bg = Arc::clone(&stop);
        let status_bg = Arc::clone(&status);
        let windows_bg = Arc::clone(&windows);
        let wake_bg = Arc::clone(&wake);

        let handle = thread::Builder::new()
            .name("venu-kwin-fs".to_string())
            .spawn(move || {
                run_monitor(
                    active_bg, target_bg, stop_bg, status_bg, windows_bg, wake_bg,
                );
            })
            .ok();

        Self {
            active,
            target_output,
            stop,
            status,
            windows,
            wake,
            handle,
        }
    }

    /// Wake the Wayland loop when a new window set arrives.
    pub fn set_wake(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        if let Ok(mut slot) = self.wake.lock() {
            *slot = Some(wake);
        }
    }

    /// Returns `true` if a fullscreen window is on the target output.
    pub fn is_fullscreen(&self) -> bool {
        self.active.load(Ordering::Relaxed)
    }

    /// Latest window report; empty when the watcher is unavailable.
    ///
    /// The empty report matters: a monitor that never ran must not look like a
    /// desktop with no windows near the notch, or the notch would retract for
    /// windows it cannot even see.
    pub fn windows(&self) -> WindowReport {
        if !self.status.available() {
            return WindowReport::default();
        }
        self.windows
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    /// Update the target output name (empty string matches any output).
    pub fn set_target_output(&self, output: &str) {
        if let Ok(mut guard) = self.target_output.lock() {
            if *guard != output {
                *guard = output.to_string();
            }
        }
    }

    /// Whether the KWin script is loaded and actually reporting.
    ///
    /// `false` means fullscreen suppression is not working (non-KWin session,
    /// scripting disabled, Plasma API change); [`Self::last_error`] then says
    /// which. A `false` [`Self::is_fullscreen`] alone cannot distinguish the two.
    pub fn available(&self) -> bool {
        self.status.available()
    }

    /// Human-readable reason the watcher is not available, or `None` once it runs.
    pub fn last_error(&self) -> Option<String> {
        self.status.last_error()
    }
}

impl Drop for FullscreenMonitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Decides whether the notch should be suppressed for `target`.
///
/// `outputs` is the newline-separated output list published by the KWin script,
/// one entry per fullscreen, non-minimised window. KWin only exposes
/// `window.output` on some versions; the script reports [`ANY_OUTPUT`] then and
/// any fullscreen window counts, because guessing a specific output would hide
/// fullscreen apps on every other monitor.
fn suppression_active(fullscreen: bool, outputs: &str, target: &str) -> bool {
    if !fullscreen {
        return false;
    }
    let target = target.trim();
    if target.is_empty() {
        return true;
    }
    outputs
        .split('\n')
        .map(str::trim)
        .any(|name| name == ANY_OUTPUT || name == target)
}

fn run_monitor(
    active: Arc<AtomicBool>,
    target_output: Arc<Mutex<String>>,
    stop: Arc<AtomicBool>,
    status: Arc<Status>,
    windows: Arc<Mutex<WindowReport>>,
    wake: WakeSlot,
) {
    match try_run_monitor(
        active,
        target_output,
        stop,
        Arc::clone(&status),
        windows,
        wake,
    ) {
        Ok(()) => {
            // A setup or watchdog failure already stored a precise reason; only
            // a plain shutdown needs the generic one.
            if status.last_error().is_none() {
                status.mark_unavailable("KWin fullscreen watcher stopped");
            }
        }
        Err(err) => status.mark_unavailable(format!("KWin fullscreen watcher failed: {err}")),
    }
}

fn try_run_monitor(
    active: Arc<AtomicBool>,
    target_output: Arc<Mutex<String>>,
    stop: Arc<AtomicBool>,
    status: Arc<Status>,
    windows: Arc<Mutex<WindowReport>>,
    wake: WakeSlot,
) -> zbus::Result<()> {
    let (tx, rx) = mpsc::channel();
    let conn = connection::Builder::session()?
        .serve_at("/VenuFsProbe", ProbeReceiver { tx })?
        .build()?;

    let unique = conn
        .unique_name()
        .map(|n| n.as_str().to_string())
        .unwrap_or_default();

    let pid = std::process::id();
    let plugin_name = format!("venu_fs_watch_{pid}");
    let script_path = crate::runtime_dir::resolve_runtime_path(
        std::env::var_os("XDG_RUNTIME_DIR").as_deref(),
        std::env::var_os("XDG_CACHE_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
        &format!("venu/{plugin_name}.js"),
        crate::runtime_dir::current_uid(),
    );
    crate::runtime_dir::ensure_private_parent_dir(&script_path)?;

    let js = build_watch_script(&unique);

    if write_private_script(&script_path, &js).is_err() {
        status.mark_unavailable("could not write the KWin fullscreen script");
        return Ok(());
    }

    // From here on the file is removed on every exit path, including errors.
    let mut cleanup = ScriptCleanup {
        path: script_path.clone(),
        plugin_name: plugin_name.clone(),
        scripting: None,
    };

    let scripting = zbus::blocking::Proxy::new(
        &conn,
        "org.kde.KWin",
        "/Scripting",
        "org.kde.kwin.Scripting",
    )?;
    cleanup.scripting = Some(scripting.clone());

    let _: bool = scripting.call("unloadScript", &(&plugin_name,))?;
    let script_id: i32 = scripting.call("loadScript", &(&script_path, &plugin_name))?;
    let script_obj = format!("/Scripting/Script{script_id}");
    let script_proxy = zbus::blocking::Proxy::new(
        &conn,
        "org.kde.KWin",
        script_obj.as_str(),
        "org.kde.kwin.Script",
    )?;
    let _: () = script_proxy.call("run", &())?;

    let mut last_state: Option<(bool, String)> = None;
    let mut reported = false;
    let started = Instant::now();
    // Dragging a window emits a geometry change per frame; one wake per frame
    // is plenty for the fold, and two D-Bus calls plus two queue pokes per
    // millisecond would only make the drag jittery.
    let mut last_wake = Instant::now() - WAKE_INTERVAL;
    while !stop.load(Ordering::Relaxed) {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(ProbeMsg::Fullscreen(fs, outputs)) => {
                reported = true;
                last_state = Some((fs, outputs));
                if !status.available() {
                    status.mark_available();
                }
            }
            Ok(ProbeMsg::Windows(payload)) => {
                // Any message proves the script is alive, exactly like a
                // fullscreen report does; this one carries the window set.
                reported = true;
                let parsed = parse_window_report(&payload);
                if let Ok(mut guard) = windows.lock() {
                    *guard = parsed;
                }
                if !status.available() {
                    status.mark_available();
                }
                if last_wake.elapsed() >= WAKE_INTERVAL {
                    last_wake = Instant::now();
                    if let Ok(slot) = wake.lock() {
                        if let Some(wake) = slot.as_ref() {
                            wake();
                        }
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if !reported && started.elapsed() >= REPORT_TIMEOUT {
            // `loadScript`/`run` accept a script that throws immediately, so a
            // silent script must be reported as broken rather than "not fullscreen".
            status.mark_unavailable("KWin fullscreen script did not report");
            return Ok(());
        }
        if let Some((fs, ref outputs)) = last_state {
            let target = target_output.lock().map(|g| g.clone()).unwrap_or_default();
            active.store(suppression_active(fs, outputs, &target), Ordering::Relaxed);
        }
    }

    Ok(())
}

/// Builds the KWin script that publishes fullscreen state and window frames to
/// our D-Bus probe.
///
/// Every window in `workspace.windowList()` is tracked, not just
/// `workspace.activeWindow`: a fullscreen app on the notch's monitor keeps
/// running unfocused next to a focused window on another monitor, and watching
/// only the active window missed it. `windowAdded` hooks late windows so their
/// `fullScreenChanged`/`minimizedChanged` signals keep the state fresh, and the
/// frame-geometry signals keep the proximity report fresh while a window is
/// dragged or resized.
fn build_watch_script(unique: &str) -> String {
    const TEMPLATE: &str = r#"
var UID = "@UID@";
var PROBE_PATH = "/VenuFsProbe";
var PROBE_IFACE = "org.venu.FsProbe";
var ANY_OUTPUT = "*";

function outputName(w) {
    // KWin only exposes window.output on some Plasma versions; report the
    // wildcard so the Rust side can fall back to "any fullscreen window".
    if (!w || !w.output) return ANY_OUTPUT;
    var name = (w.output.name !== undefined) ? w.output.name : w.output;
    return name ? String(name) : ANY_OUTPUT;
}

function collectFullscreen() {
    var windows = workspace.windowList();
    var fullscreen = false;
    var outputs = [];
    for (var i = 0; i < windows.length; i++) {
        var w = windows[i];
        if (!w) continue;
        if (w.minimized) continue;
        if (!w.fullScreen) continue;
        fullscreen = true;
        outputs.push(outputName(w));
    }
    return { fullscreen: fullscreen, outputs: outputs };
}

// Venu's own layer surface is a plain window to KWin (app id "venu-notch",
// resourceClass "venu" on Plasma 6), and it by definition sits on the notch:
// reporting it would make the notch retract for itself, permanently.
function isVenuWindow(w) {
    var names = [];
    try { names = [w.resourceClass, w.resourceName, w.desktopFileName]; } catch (e) { return false; }
    for (var i = 0; i < names.length; i++) {
        var n = String(names[i] ? names[i] : "");
        if (n === "venu" || n === "venu-notch") return true;
    }
    return false;
}

// One line per normal window, in the compositor's global logical coordinates
// (the same space as the notch's computed surface origin), so the Rust side
// only has to compare rectangles. Docks, panels and the desktop are not what
// the user means by "a window came near the notch".
function collectWindowsPayload() {
    var windows = workspace.windowList();
    var lines = [];
    var geometryOk = true;
    for (var i = 0; i < windows.length; i++) {
        var w = windows[i];
        if (!w) continue;
        if (w.deleted) continue;
        if (w.minimized) continue;
        if (w.dock) continue;
        if (w.desktopWindow) continue;
        if (w.normalWindow === false) continue;
        if (isVenuWindow(w)) continue;
        var g = null;
        try { g = w.frameGeometry; } catch (e) { g = null; }
        if (!g) {
            try { g = w.clientGeometry; } catch (e) { g = null; }
        }
        if (!g) {
            // This Plasma does not expose geometry: say so once and let the
            // Rust side fall back to fullscreen-only instead of believing an
            // empty list means "nothing is close".
            geometryOk = false;
            continue;
        }
        lines.push("WIN\t" + outputName(w) + "\t" + Math.round(g.x) + "\t" +
                   Math.round(g.y) + "\t" + Math.round(g.width) + "\t" +
                   Math.round(g.height));
    }
    var body = lines.join("\n");
    return "GEO\t" + (geometryOk ? "ok" : "unavailable") + "\n" + body +
           (body ? "\n" : "") + "END\n";
}

function report() {
    var state = collectFullscreen();
    callDBus(UID, PROBE_PATH, PROBE_IFACE, "Report",
             state.fullscreen, state.outputs.join("\n"));
    callDBus(UID, PROBE_PATH, PROBE_IFACE, "ReportWindows", collectWindowsPayload());
}

function hookWindow(w) {
    if (!w) return;
    try { w.fullScreenChanged.connect(report); } catch (e) {}
    try { w.minimizedChanged.connect(report); } catch (e) {}
    // Dragging or resizing a window moves it in and out of the notch's
    // neighbourhood; these signals carry arguments, so adapt them to report().
    try { w.frameGeometryChanged.connect(function () { report(); }); } catch (e) {}
    try { w.outputChanged.connect(function () { report(); }); } catch (e) {}
}

function hookAllWindows() {
    var windows = workspace.windowList();
    for (var i = 0; i < windows.length; i++) hookWindow(windows[i]);
}

workspace.windowAdded.connect(function (w) { hookWindow(w); report(); });
workspace.windowRemoved.connect(report);
workspace.windowActivated.connect(report);
hookAllWindows();
report();
"#;
    TEMPLATE.replace("@UID@", unique)
}

/// Unloads the KWin script and deletes its file when the monitor stops, even
/// when the setup above failed half-way through.
struct ScriptCleanup<'a> {
    path: PathBuf,
    plugin_name: String,
    scripting: Option<zbus::blocking::Proxy<'a>>,
}

impl Drop for ScriptCleanup<'_> {
    fn drop(&mut self) {
        if let Some(scripting) = &self.scripting {
            let _ = scripting.call::<_, _, bool>("unloadScript", &(&self.plugin_name,));
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Writes `contents` to a fresh `0o600` regular file at `path`.
///
/// The parent must be a private `venu` directory. An existing symlink or a file
/// owned by somebody else is refused instead of followed; an owned regular file
/// is unlinked first and recreated with `O_CREAT | O_EXCL`, so a hostile
/// pre-created path can never redirect the write.
fn write_private_script(path: &Path, contents: &str) -> std::io::Result<()> {
    crate::runtime_dir::ensure_private_parent_dir(path)?;

    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("refusing to write {}: not a regular file", path.display()),
            ));
        }
        if meta.uid() != crate::runtime_dir::current_uid() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!(
                    "refusing to write {}: not owned by current user",
                    path.display()
                ),
            ));
        }
        std::fs::remove_file(path)?;
    }

    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    if let Err(err) = file
        .write_all(contents.as_bytes())
        .and_then(|()| file.sync_all())
    {
        let _ = std::fs::remove_file(path);
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    fn scratch_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "venu-fs-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn private_script_is_written_0600_inside_a_0700_venu_dir() {
        let base = scratch_dir("script");
        let venu_dir = base.join("venu");
        let path = venu_dir.join("venu_fs_watch_test.js");

        write_private_script(&path, "var a = 1;").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "var a = 1;");
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(&venu_dir).unwrap().permissions().mode() & 0o777,
            0o700
        );

        // An owned regular file is replaced cleanly, never appended to.
        write_private_script(&path, "var a = 2;").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "var a = 2;");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn private_script_refuses_to_follow_symlinks() {
        let base = scratch_dir("symlink");
        let venu_dir = base.join("venu");
        std::fs::create_dir_all(&venu_dir).unwrap();
        let victim = base.join("victim.js");
        std::fs::write(&victim, "do not touch").unwrap();
        let link = venu_dir.join("venu_fs_watch_test.js");
        symlink(&victim, &link).unwrap();

        let err = write_private_script(&link, "pwned").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "do not touch");
        assert!(link.symlink_metadata().unwrap().file_type().is_symlink());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn watch_script_tracks_every_window_not_only_the_active_one() {
        let js = build_watch_script(":1.42");

        assert!(js.contains("workspace.windowList()"), "{js}");
        assert!(
            js.contains("hookAllWindows()"),
            "every existing window must be hooked, not just the active one: {js}"
        );
        assert!(
            js.contains("workspace.windowAdded"),
            "late windows need their signals connected: {js}"
        );
        assert!(
            js.contains("w.minimized"),
            "minimised windows must be skipped: {js}"
        );
        assert!(
            js.contains("state.outputs.join(\"\\n\")"),
            "each fullscreen window's output is published: {js}"
        );
        assert!(!js.contains("workspace.activeWindow)"), "{js}");
        assert!(js.contains("\":1.42\""), "bus name is injected: {js}");
        assert!(!js.contains("@UID@"), "placeholder must be replaced: {js}");
    }

    // The dock/panel filtering happens in the script, because only KWin knows
    // what a dock is; the parser then sees normal windows only. This test
    // covers both halves of that contract.
    #[test]
    fn the_window_report_lists_normal_windows_and_skips_docks() {
        let js = build_watch_script(":1.7");
        for needle in [
            "w.dock",
            "w.desktopWindow",
            "w.deleted",
            "w.normalWindow === false",
            // Verified live on Plasma 6: KWin lists Venu's own layer surface
            // (resourceClass "venu") as a normal window at the notch's exact
            // rect, so a report without this filter would retract the notch for
            // itself.
            "isVenuWindow(w)",
            "\"venu-notch\"",
        ] {
            assert!(
                js.contains(needle),
                "the script must skip {needle} before reporting: {js}"
            );
        }

        let payload = "GEO\tok\n\
                       WIN\tHDMI-A-1\t100\t50\t800\t600\n\
                       WIN\t*\t-20\t0\t40\t30\n\
                       END\n";
        let report = parse_window_report(payload);
        assert!(report.geometry_available);
        assert_eq!(
            report.windows,
            vec![
                WindowRect {
                    x: 100.0,
                    y: 50.0,
                    width: 800.0,
                    height: 600.0,
                },
                WindowRect {
                    x: -20.0,
                    y: 0.0,
                    width: 40.0,
                    height: 30.0,
                },
            ],
            "one rect per WIN line, in payload order"
        );
    }

    #[test]
    fn a_malformed_window_line_is_dropped_not_fatal() {
        let payload = "GEO\tok\n\
                       WIN\tHDMI-A-1\n\
                       WIN\t*\tabc\t0\t10\t10\n\
                       WIN\t*\t1\t2\t-5\t10\n\
                       WIN\t*\t1\t2\t10\tinf\n\
                       WIN\t*\t1\t2\t10\tNaN\n\
                       this line is not part of the protocol\n\
                       \n\
                       WIN\t*\t5\t6\t7\t8\t9\n\
                       END\n";
        let report = parse_window_report(payload);

        // The extra trailing field is tolerated: the first four numbers are the
        // rectangle, and the script is free to add columns later.
        assert_eq!(
            report.windows,
            vec![WindowRect {
                x: 5.0,
                y: 6.0,
                width: 7.0,
                height: 8.0,
            }],
            "only the well-formed, finite, positive-size rect survives"
        );
    }

    #[test]
    fn missing_geometry_is_reported_as_unavailable() {
        let report = parse_window_report("GEO\tunavailable\nWIN\t*\t0\t0\t10\t10\nEND\n");
        assert!(
            !report.geometry_available,
            "a script without geometry must be distinguishable from an empty desktop"
        );

        // A script from before window reports existed sends nothing at all; it
        // must not be read as "geometry is broken".
        let empty = parse_window_report("");
        assert!(empty.geometry_available);
        assert!(empty.windows.is_empty());

        // The default for an unavailable monitor is the empty report.
        assert!(!WindowReport::default().geometry_available);
    }

    #[test]
    fn a_window_rect_overlaps_the_notch_only_inside_the_margin() {
        let notch = (100.0, 0.0, 200.0, 40.0);

        let inside = WindowRect {
            x: 150.0,
            y: 10.0,
            width: 20.0,
            height: 20.0,
        };
        assert!(
            inside.overlaps(notch, 0.0),
            "a window on the notch covers it"
        );

        let below = WindowRect {
            x: 120.0,
            y: 60.0,
            width: 40.0,
            height: 40.0,
        };
        assert!(!below.overlaps(notch, 0.0));
        assert!(
            !below.overlaps(notch, 16.0),
            "60 px below a 40 px-tall notch is beyond a 16 px margin"
        );
        assert!(
            below.overlaps(notch, 32.0),
            "the same window is inside a 32 px margin, so hysteresis can work"
        );

        let touching = WindowRect {
            x: 200.0,
            y: 0.0,
            width: 40.0,
            height: 40.0,
        };
        assert!(
            !touching.overlaps(notch, 0.0),
            "touching the edge is beside the notch, not over it"
        );
        assert!(touching.overlaps(notch, 1.0));

        // Degenerate margins must not turn into "always covered".
        assert!(!below.overlaps(notch, f64::NAN));
        assert!(!below.overlaps(notch, -100.0));
    }

    #[test]
    fn the_script_reports_windows_and_hooks_frame_geometry_changes() {
        let js = build_watch_script(":1.9");

        assert!(
            js.contains("callDBus(UID, PROBE_PATH, PROBE_IFACE, \"ReportWindows\", collectWindowsPayload())"),
            "the window payload must go out on the same probe interface: {js}"
        );
        assert!(js.contains("function collectWindowsPayload()"), "{js}");
        assert!(js.contains("w.frameGeometry"), "{js}");
        assert!(
            js.contains("w.clientGeometry"),
            "older Plasma fallback: {js}"
        );
        assert!(js.contains("\"GEO\\t\""), "{js}");
        assert!(js.contains("\"WIN\\t\""), "{js}");
        assert!(js.contains("\"END\\n\""), "{js}");
        // Dragging and resizing must re-report, not just fullscreen changes.
        assert!(
            js.contains("w.frameGeometryChanged.connect(function () { report(); })"),
            "{js}"
        );
        assert!(
            js.contains("w.outputChanged.connect(function () { report(); })"),
            "{js}"
        );
        assert!(
            js.contains("workspace.windowActivated.connect(report)"),
            "{js}"
        );
        // KWin's QJSEngine is ES5-ish: no arrows, no template literals.
        assert!(!js.contains("=>"), "no arrow functions: {js}");
        assert!(!js.contains('`'), "no template literals: {js}");
    }

    #[test]
    fn suppression_matches_the_target_output_and_falls_back_to_any() {
        // No fullscreen window at all.
        assert!(!suppression_active(false, "", "HDMI-A-2"));
        assert!(!suppression_active(false, "HDMI-A-2", "HDMI-A-2"));

        // An empty target means "any output".
        assert!(suppression_active(true, "DP-1", ""));

        // A fullscreen window on another output must not suppress the notch.
        assert!(!suppression_active(true, "DP-1", "HDMI-A-2"));

        // One of several fullscreen windows on the target output counts.
        assert!(suppression_active(true, "DP-1\nHDMI-A-2", "HDMI-A-2"));

        // KWin without `window.output` falls back to any fullscreen window.
        assert!(suppression_active(true, ANY_OUTPUT, "HDMI-A-2"));
    }

    #[test]
    fn availability_reports_why_fullscreen_suppression_is_off() {
        let status = Status::default();
        assert_eq!(status.availability(), Availability::Starting);
        assert!(!status.available(), "starting is not yet available");
        assert_eq!(status.last_error(), None);

        status.mark_available();
        assert!(status.available());

        // A later failure must win over the earlier success and explain itself.
        status.mark_unavailable("KWin fullscreen script did not report");
        assert_eq!(status.availability(), Availability::Unavailable);
        assert!(!status.available());
        assert_eq!(
            status.last_error().as_deref(),
            Some("KWin fullscreen script did not report")
        );

        // Recovery clears the stale error again.
        status.mark_available();
        assert!(status.available());
        assert_eq!(status.last_error(), None);
    }
}
