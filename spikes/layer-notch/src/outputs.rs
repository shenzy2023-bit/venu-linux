//! Multi-monitor output enumeration and selection via `wl_output` / `xdg-output`.

use smithay_client_toolkit::output::OutputState;
use wayland_client::protocol::wl_output::WlOutput;

/// Summary of a Wayland output's identity, logical geometry, and scale factor.
#[derive(Debug, Clone)]
pub struct OutputSummary {
    pub name: String,
    pub position: Option<(i32, i32)>,
    pub size: Option<(i32, i32)>,
    pub scale: i32,
    pub wl_output: WlOutput,
}

/// Enumerate all currently known Wayland outputs from `OutputState`.
pub fn list_outputs(output_state: &OutputState) -> Vec<OutputSummary> {
    let mut out = Vec::new();
    for wl_out in output_state.outputs() {
        if let Some(info) = output_state.info(&wl_out) {
            let name = info.name.clone().unwrap_or_else(|| format!("output-{}", info.id));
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
pub fn find_output(output_state: &OutputState, name: &str) -> Option<WlOutput> {
    list_outputs(output_state)
        .into_iter()
        .find(|o| o.name == name)
        .map(|o| o.wl_output)
}
