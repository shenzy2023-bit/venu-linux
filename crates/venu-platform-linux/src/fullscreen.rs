//! Persistent fullscreen detection on KDE Plasma 6 (KWin Wayland) via
//! `org.kde.kwin.Scripting` D-Bus.
//!
//! Runs on a background thread so the Wayland event loop is never blocked.
//! On non-KWin compositors or when the session bus is unavailable, it
//! degrades gracefully and reports `false`.

use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc, Mutex,
};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use zbus::{blocking::connection, interface};

struct ProbeReceiver {
    tx: mpsc::Sender<(bool, String)>,
}

#[interface(name = "org.venu.FsProbe")]
impl ProbeReceiver {
    fn report(&self, fullscreen: bool, output: String) {
        let _ = self.tx.send((fullscreen, output));
    }
}

/// Non-blocking handle to a background KWin fullscreen monitor.
pub struct FullscreenMonitor {
    active: Arc<AtomicBool>,
    target_output: Arc<Mutex<String>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl FullscreenMonitor {
    /// Start monitoring fullscreen windows for `target_output` (empty = any output).
    pub fn start(target_output: String) -> Self {
        let active = Arc::new(AtomicBool::new(false));
        let target_output = Arc::new(Mutex::new(target_output));
        let stop = Arc::new(AtomicBool::new(false));

        let active_bg = Arc::clone(&active);
        let target_bg = Arc::clone(&target_output);
        let stop_bg = Arc::clone(&stop);

        let handle = thread::Builder::new()
            .name("venu-kwin-fs".to_string())
            .spawn(move || {
                run_monitor(active_bg, target_bg, stop_bg);
            })
            .ok();

        Self {
            active,
            target_output,
            stop,
            handle,
        }
    }

    /// Returns `true` if the active window on the target output is fullscreen.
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
}

impl Drop for FullscreenMonitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn run_monitor(active: Arc<AtomicBool>, target_output: Arc<Mutex<String>>, stop: Arc<AtomicBool>) {
    let _ = try_run_monitor(active, target_output, stop);
}

fn try_run_monitor(
    active: Arc<AtomicBool>,
    target_output: Arc<Mutex<String>>,
    stop: Arc<AtomicBool>,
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

    let js = format!(
        "var watched = null;\n\
         function report(w) {{\n\
             var fs = w ? Boolean(w.fullScreen) : false;\n\
             var out = (w && w.output) ? String(w.output.name) : \"\";\n\
             callDBus(\"{unique}\", \"/VenuFsProbe\", \"org.venu.FsProbe\", \"Report\", fs, out);\n\
         }}\n\
         function onFsChanged() {{ report(workspace.activeWindow); }}\n\
         function hookWindow(w) {{\n\
             if (watched && watched !== w) {{\n\
                 try {{ watched.fullScreenChanged.disconnect(onFsChanged); }} catch (e) {{}}\n\
             }}\n\
             watched = w;\n\
             if (w && w.fullScreenChanged) {{\n\
                 try {{ w.fullScreenChanged.connect(onFsChanged); }} catch (e) {{}}\n\
             }}\n\
             report(w);\n\
         }}\n\
         workspace.windowActivated.connect(hookWindow);\n\
         hookWindow(workspace.activeWindow);\n"
    );

    if write_private_script(&script_path, &js).is_err() {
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
    while !stop.load(Ordering::Relaxed) {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok((fs, out)) => {
                last_state = Some((fs, out));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if let Some((fs, ref out)) = last_state {
            let target = target_output.lock().map(|g| g.clone()).unwrap_or_default();
            let is_fs = fs && (target.is_empty() || *out == target);
            active.store(is_fs, Ordering::Relaxed);
        }
    }

    Ok(())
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
}
