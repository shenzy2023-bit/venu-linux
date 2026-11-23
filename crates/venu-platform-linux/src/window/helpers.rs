//! Auxiliary filesystem, launch, flash, wallpaper, and edge-overlay helpers.

use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use ::notify::{self as fs_notify, RecommendedWatcher, RecursiveMode, Watcher};
use wayland_client::QueueHandle;

use venu_core::config::NotchConfig;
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
