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

struct ProbeReceiver {
    tx: mpsc::Sender<(bool, String)>,
}

#[interface(name = "org.venu.FsProbe")]
impl ProbeReceiver {
    fn report(&self, fullscreen: bool, outputs: String) {
        let _ = self.tx.send((fullscreen, outputs));
    }
}

/// Non-blocking handle to a background KWin fullscreen monitor.
pub struct FullscreenMonitor {
    active: Arc<AtomicBool>,
    target_output: Arc<Mutex<String>>,
    stop: Arc<AtomicBool>,
    status: Arc<Status>,
    handle: Option<JoinHandle<()>>,
}

impl FullscreenMonitor {
    /// Start monitoring fullscreen windows for `target_output` (empty = any output).
    pub fn start(target_output: String) -> Self {
        let active = Arc::new(AtomicBool::new(false));
        let target_output = Arc::new(Mutex::new(target_output));
        let stop = Arc::new(AtomicBool::new(false));
        let status = Arc::new(Status::default());

        let active_bg = Arc::clone(&active);
        let target_bg = Arc::clone(&target_output);
        let stop_bg = Arc::clone(&stop);
        let status_bg = Arc::clone(&status);

        let handle = thread::Builder::new()
            .name("venu-kwin-fs".to_string())
            .spawn(move || {
                run_monitor(active_bg, target_bg, stop_bg, status_bg);
            })
            .ok();

        Self {
            active,
            target_output,
            stop,
            status,
            handle,
        }
    }

    /// Returns `true` if a fullscreen window is on the target output.
    pub fn is_fullscreen(&self) -> bool {
        self.active.load(Ordering::Relaxed)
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
) {
    match try_run_monitor(active, target_output, stop, Arc::clone(&status)) {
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
    while !stop.load(Ordering::Relaxed) {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok((fs, outputs)) => {
                reported = true;
                last_state = Some((fs, outputs));
                if !status.available() {
                    status.mark_available();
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

/// Builds the KWin script that publishes fullscreen state to our D-Bus probe.
///
/// Every window in `workspace.windowList()` is tracked, not just
/// `workspace.activeWindow`: a fullscreen app on the notch's monitor keeps
/// running unfocused next to a focused window on another monitor, and watching
/// only the active window missed it. `windowAdded` hooks late windows so their
/// `fullScreenChanged`/`minimizedChanged` signals keep the state fresh.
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

function report() {
    var state = collectFullscreen();
    callDBus(UID, PROBE_PATH, PROBE_IFACE, "Report",
             state.fullscreen, state.outputs.join("\n"));
}

function hookWindow(w) {
    if (!w) return;
    try { w.fullScreenChanged.connect(report); } catch (e) {}
    try { w.minimizedChanged.connect(report); } catch (e) {}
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
