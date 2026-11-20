//! Fullscreen detection on KDE Plasma 6 (KWin Wayland) via `org.kde.kwin.Scripting` D-Bus.

use std::{
    sync::mpsc,
    time::Duration,
};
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

/// Returns `true` if KWin's active window on `output` (or on any output if `output` is empty)
/// is currently fullscreen.
pub fn fullscreen_active(output: &str) -> bool {
    try_fullscreen_active(output).unwrap_or(false)
}

fn try_fullscreen_active(output: &str) -> zbus::Result<bool> {
    let (tx, rx) = mpsc::channel();
    let conn = connection::Builder::session()?
        .serve_at("/VenuFsProbe", ProbeReceiver { tx })?
        .build()?;

    let unique = conn
        .unique_name()
        .map(|n| n.as_str().to_string())
        .unwrap_or_default();

    let pid = std::process::id();
    let plugin_name = format!("venu_fs_probe_{pid}");
    let script_path = format!("/tmp/{plugin_name}.js");
    let js = format!(
        "var w = workspace.activeWindow;\n\
         var fs = w ? Boolean(w.fullScreen) : false;\n\
         var out = (w && w.output) ? String(w.output.name) : \"\";\n\
         callDBus(\"{unique}\", \"/VenuFsProbe\", \"org.venu.FsProbe\", \"Report\", fs, out);\n"
    );
    if std::fs::write(&script_path, js).is_err() {
        return Ok(false);
    }

    let scripting = zbus::blocking::Proxy::new(
        &conn,
        "org.kde.KWin",
        "/Scripting",
        "org.kde.kwin.Scripting",
    )?;

    // Ensure any stale instance with the same plugin name is unloaded first.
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

    let result = rx
        .recv_timeout(Duration::from_millis(500))
        .map(|(fs, active_out)| fs && (output.is_empty() || active_out == output))
        .unwrap_or(false);

    let _: bool = scripting.call("unloadScript", &(&plugin_name,))?;
    let _ = std::fs::remove_file(&script_path);

    Ok(result)
}
