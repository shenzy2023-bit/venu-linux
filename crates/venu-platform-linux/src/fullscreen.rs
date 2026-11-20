//! Persistent fullscreen detection on KDE Plasma 6 (KWin Wayland) via
//! `org.kde.kwin.Scripting` D-Bus.
//!
//! Runs on a background thread so the Wayland event loop is never blocked.
//! On non-KWin compositors or when the session bus is unavailable, it
//! degrades gracefully and reports `false`.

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

fn run_monitor(
    active: Arc<AtomicBool>,
    target_output: Arc<Mutex<String>>,
    stop: Arc<AtomicBool>,
) {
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
    let script_path = format!("/tmp/{plugin_name}.js");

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

    if std::fs::write(&script_path, js).is_err() {
        return Ok(());
    }

    let scripting = zbus::blocking::Proxy::new(
        &conn,
        "org.kde.KWin",
        "/Scripting",
        "org.kde.kwin.Scripting",
    )?;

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
            let target = target_output
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default();
            let is_fs = fs && (target.is_empty() || *out == target);
            active.store(is_fs, Ordering::Relaxed);
        }
    }

    let _ = scripting.call::<_, _, bool>("unloadScript", &(&plugin_name,));
    let _ = std::fs::remove_file(&script_path);
    Ok(())
}
