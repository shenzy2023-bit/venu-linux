//! Auxiliary filesystem, launch, flash, wallpaper, and edge-overlay helpers.

use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use ::notify::{self as fs_notify, RecommendedWatcher, RecursiveMode, Watcher};
use wayland_client::QueueHandle;

use venu_core::config::{NotchAlign, NotchConfig};
use venu_core::notch::shelf::{FolderWatcher, Icon, ShelfBackend};

use crate::flash::consume_flash_preview;
use crate::wallpaper;

use super::layer::list_outputs;
use super::LinuxAppLoop;

pub(super) struct SmokeTempDir(Option<PathBuf>);

impl SmokeTempDir {
    pub(super) fn create() -> Result<Self, String> {
        let base = std::env::temp_dir();
        let pid = std::process::id();
        for attempt in 0..16u32 {
            let suffix = if attempt == 0 {
                format!("venu-smoke-{pid}")
            } else {
                format!("venu-smoke-{pid}-{attempt}")
            };
            let path = base.join(suffix);
            match std::fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Ok(Self(Some(path))),
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(format!("failed to create smoke directory: {err}")),
            }
        }
        Err("failed to create unique smoke directory after 16 attempts".to_owned())
    }

    pub(super) fn none() -> Self {
        Self(None)
    }

    pub(super) fn path(&self) -> Option<&Path> {
        self.0.as_deref()
    }
}

impl Drop for SmokeTempDir {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_dir_all(path);
        }
    }
}

pub(super) struct LinuxFolderWatcher {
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

pub(super) struct LinuxShelfBackend;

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

    fn extract_icon(&self, path: &str) -> Option<Icon> {
        crate::shelf_icons::extract_icon(path)
    }

    fn open(&self, path: &str) {
        spawn_xdg_open(path);
    }

    fn reveal(&self, path: &str) {
        if show_in_file_manager(path) {
            return;
        }
        let target = Path::new(path)
            .parent()
            .and_then(|p| p.to_str())
            .unwrap_or(path);
        spawn_xdg_open(target);
    }
}

pub(super) fn validate_xdg_open_target(target: &str) -> Result<String, &'static str> {
    let checked = venu_core::launch::validate_open_target(target)?;
    let lower = checked.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Ok(checked);
    }
    let canonical = std::fs::canonicalize(&checked).map_err(|_| "local path does not exist")?;
    let s = canonical
        .into_os_string()
        .into_string()
        .map_err(|_| "local path is not valid UTF-8")?;
    if !s.starts_with('/') || s.chars().any(char::is_control) {
        return Err("canonical local path is unsafe");
    }
    Ok(s)
}

pub(super) fn spawn_xdg_open(target: &str) {
    let Ok(safe_target) = validate_xdg_open_target(target) else {
        return;
    };
    let _ = Command::new("xdg-open")
        .arg(safe_target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// Ask the desktop's file manager to show and select `path`, the way
/// Windows' `explorer /select,` does.
///
/// `org.freedesktop.FileManager1.ShowItems` is implemented by Dolphin,
/// Nautilus, Nemo and Thunar. Returns whether the call was accepted; the
/// caller falls back to opening the parent folder when it was not.
fn show_in_file_manager(path: &str) -> bool {
    let canonical = match std::fs::canonicalize(path) {
        Ok(path) => path,
        Err(_) => return false,
    };
    let Some(text) = canonical.to_str() else {
        return false;
    };
    let Some(uri) = file_uri(text) else {
        return false;
    };
    let Ok(conn) = zbus::blocking::connection::Builder::session()
        .and_then(|builder| builder.method_timeout(Duration::from_millis(400)).build())
    else {
        return false;
    };
    let Ok(proxy) = zbus::blocking::Proxy::new(
        &conn,
        "org.freedesktop.FileManager1",
        "/org/freedesktop/FileManager1",
        "org.freedesktop.FileManager1",
    ) else {
        return false;
    };
    proxy
        .call_method("ShowItems", &(vec![uri], String::new()))
        .is_ok()
}

/// `file://` URI for an absolute local path, percent-encoding everything that
/// is not an unreserved URI character.
fn file_uri(path: &str) -> Option<String> {
    if !path.starts_with('/') {
        return None;
    }
    let mut out = String::with_capacity(path.len() + 8);
    out.push_str("file://");
    for byte in path.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    Some(out)
}

/// Global origin of the notch's layer surface, in logical compositor pixels.
///
/// Wayland never tells a client where its surface landed, so it has to be
/// derived: the surface is anchored TOP (plus LEFT/RIGHT for the side
/// alignments) with no margins, which means the compositor centres it
/// horizontally for [`NotchAlign::Center`] and butts the anchored edge against
/// the output edge otherwise. Comparing that origin with KWin's global window
/// rectangles is what makes "a window came near the notch" possible at all.
pub(super) fn surface_origin(
    align: NotchAlign,
    output_position: (i32, i32),
    output_size: (i32, i32),
    surface: (u32, u32),
) -> (i32, i32) {
    let surface_w = i32::try_from(surface.0).unwrap_or(i32::MAX);
    let x = match align {
        NotchAlign::Left => output_position.0,
        NotchAlign::Right => output_position
            .0
            .saturating_add(output_size.0)
            .saturating_sub(surface_w),
        NotchAlign::Center => output_position
            .0
            .saturating_add(output_size.0.saturating_sub(surface_w) / 2),
    };
    // TOP-anchored in every case, so the vertical origin is simply the output's.
    (x, output_position.1)
}

/// Upper bound for [`parse_motion_factor`]: Plasma never writes more than a
/// handful, and an absurd value must not stretch every animation to minutes.
const MAX_MOTION_FACTOR: f32 = 5.0;

/// KDE's global animation-duration factor (0 disables animations). Clamped to
/// 0..=5, defaults to 1 when unreadable.
///
/// This spawns a process, so it belongs to startup and config reload only —
/// never to the paint loop.
pub(super) fn kde_motion_factor() -> f32 {
    read_kreadconfig_motion_factor().map_or(1.0, |raw| parse_motion_factor(&raw))
}

/// Parses the raw `AnimationDurationFactor` value.
///
/// Total on purpose: the script-side reporting may be a different age than the
/// reader, and `junk` or an empty key must mean "normal speed", not a jump cut.
pub(super) fn parse_motion_factor(raw: &str) -> f32 {
    let Ok(value) = raw.trim().parse::<f32>() else {
        return 1.0;
    };
    if !value.is_finite() {
        return 1.0;
    }
    value.clamp(0.0, MAX_MOTION_FACTOR)
}

/// Runs `kreadconfig6` with a hard 200 ms budget.
///
/// `Command::output()` cannot time out, and a hung `kreadconfig6` (missing KDE
/// config backend, stuck session bus) would stall startup, so the read runs on
/// a scratch thread and the child is killed when the budget expires. `LC_ALL=C`
/// keeps a localised decimal comma out of the value.
fn read_kreadconfig_motion_factor() -> Option<String> {
    let mut child = Command::new("kreadconfig6")
        .args([
            "--file",
            "kdeglobals",
            "--group",
            "KDE",
            "--key",
            "AnimationDurationFactor",
        ])
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name("venu-kreadconfig".to_owned())
        .spawn(move || {
            let mut buf = String::new();
            let _ = std::io::Read::read_to_string(&mut stdout, &mut buf);
            let _ = tx.send(buf);
        })
        .ok()?;
    match rx.recv_timeout(Duration::from_millis(200)) {
        Ok(raw) => {
            let _ = child.wait();
            Some(raw)
        }
        Err(_) => {
            // The reader thread blocks on the pipe: killing the child closes it
            // and the thread then exits on its own.
            let _ = child.kill();
            None
        }
    }
}

impl LinuxAppLoop {
    /// Re-syncs the edge overlay only when its inputs changed.
    ///
    /// `sync` deep-compares the whole config to decide whether to redraw, and
    /// calling that on every dispatched event is real work for nothing: the
    /// revision is bumped exactly where the config, the surface or the output
    /// changed, so everything else skips it.
    pub(super) fn sync_edge_overlay_if_needed(&mut self, qh: &QueueHandle<Self>) {
        if self.overlay_sync_rev == self.last_overlay_sync_rev {
            return;
        }
        self.last_overlay_sync_rev = self.overlay_sync_rev;
        self.sync_edge_overlay(qh);
    }

    pub(super) fn sync_edge_overlay(&mut self, qh: &QueueHandle<Self>) {
        self.edge_overlay.sync(
            &self.cfg,
            &self.compositor,
            &self.layer_shell,
            &self.shm,
            self.selected_output.as_ref(),
            qh,
        );
    }

    pub(super) fn tick_flash(&mut self, qh: &QueueHandle<Self>) {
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

    pub(super) fn refresh_wallpaper_and_accent(&mut self) -> bool {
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_surface_origin_follows_the_alignment() {
        let output = (0, 0);
        let size = (1920, 1080);
        let surface = (1080, 520);

        // A plain 1920×1080 primary: centred means centred, the anchored edges
        // are flush with the output edge, and every case sits at the top.
        assert_eq!(
            surface_origin(NotchAlign::Center, output, size, surface),
            (420, 0)
        );
        assert_eq!(
            surface_origin(NotchAlign::Left, output, size, surface),
            (0, 0)
        );
        assert_eq!(
            surface_origin(NotchAlign::Right, output, size, surface),
            (840, 0)
        );

        // A monitor to the right of the primary: the output's own logical
        // position shifts every case, which is what puts the notch on it.
        let right_monitor = (1920, 0);
        assert_eq!(
            surface_origin(NotchAlign::Center, right_monitor, size, surface),
            (2340, 0)
        );
        assert_eq!(
            surface_origin(NotchAlign::Left, right_monitor, size, surface),
            (1920, 0)
        );
        assert_eq!(
            surface_origin(NotchAlign::Right, right_monitor, size, surface),
            (2760, 0)
        );

        // A surface wider than its output (tiny monitor) goes negative instead
        // of wrapping, and the vertical origin still follows the output.
        assert_eq!(
            surface_origin(NotchAlign::Center, (0, 40), (1920, 1080), (2000, 520)),
            (-40, 40)
        );
        assert_eq!(
            surface_origin(NotchAlign::Right, (0, 40), (1920, 1080), (2000, 520)),
            (-80, 40)
        );

        // Degenerate inputs must saturate, never panic in a debug build.
        assert_eq!(
            surface_origin(
                NotchAlign::Left,
                (i32::MAX, -5),
                (i32::MAX, 0),
                (u32::MAX, 0)
            ),
            (i32::MAX, -5)
        );
        assert_eq!(
            surface_origin(
                NotchAlign::Right,
                (i32::MAX, 0),
                (i32::MAX, 0),
                (u32::MAX, 0)
            ),
            (0, 0)
        );
    }

    #[test]
    fn file_uris_percent_encode_spaces_and_non_ascii() {
        assert_eq!(
            file_uri("/home/efe/My Documents/çay 100%.png").as_deref(),
            Some("file:///home/efe/My%20Documents/%C3%A7ay%20100%25.png")
        );
        assert!(file_uri("relative/x").is_none());
        assert_eq!(
            file_uri("/tmp/a-b_c.d~e").as_deref(),
            Some("file:///tmp/a-b_c.d~e")
        );
    }

    #[test]
    fn the_motion_factor_parser_is_totally_defensive() {
        assert_eq!(parse_motion_factor("0"), 0.0);
        assert_eq!(parse_motion_factor("0.5"), 0.5);
        assert_eq!(parse_motion_factor("2"), 2.0);
        // kreadconfig6 prints the key's value; an unset key and a broken config
        // backend both have to mean "normal speed".
        assert_eq!(parse_motion_factor(""), 1.0);
        assert_eq!(parse_motion_factor("junk"), 1.0);
        assert_eq!(parse_motion_factor("-3"), 0.0);
        assert_eq!(parse_motion_factor("NaN"), 1.0);
        assert_eq!(parse_motion_factor(" 0.25\n"), 0.25);
        // Clamped, so a hostile or runaway config cannot freeze the animation
        // for minutes.
        assert_eq!(parse_motion_factor("10"), MAX_MOTION_FACTOR);
    }
}
