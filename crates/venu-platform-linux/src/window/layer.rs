//! Wayland layer-shell surface sizing, input/blur regions, and SCTK protocol handlers.

use std::num::NonZeroU32;

use smithay_client_toolkit::{
    compositor::CompositorHandler,
    delegate_dispatch2, delegate_registry,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::SeatState,
    shell::{
        wlr_layer::{LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
        WaylandSurface,
    },
    shm::{Shm, ShmHandler},
};
use wayland_client::{
    protocol::{wl_callback, wl_output, wl_region, wl_surface},
    Connection, Dispatch, QueueHandle,
};
use wayland_protocols::ext::background_effect::v1::client::{
    ext_background_effect_manager_v1::{self, ExtBackgroundEffectManagerV1},
    ext_background_effect_surface_v1::{self, ExtBackgroundEffectSurfaceV1},
};

use venu_core::config::AppConfig;
use venu_core::notch::geom::{shape_scanline_rects, NotchShape};
use venu_core::notch::layout;
use venu_core::notch::paint::Scene;
use venu_core::notch::scene;

use super::LinuxAppLoop;

/// Minimum logical surface dimensions (wide enough for expanded panel + pods,
/// tall enough for expanded panel + context menu).
pub(super) const MIN_SURFACE_W: u32 = 1080;
pub(super) const SURFACE_H: u32 = 520;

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

impl LinuxAppLoop {
    pub(super) fn update_regions(
        &mut self,
        qh: &QueueHandle<Self>,
        shape: &NotchShape,
        scene: &Scene,
    ) {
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
}

/// Compute the logical `(width, height)` for the layer-shell surface so the
/// expanded panel, its top flares, satellite pods, and horizontal offset
/// fit without clipping.
pub(super) fn compute_surface_size(cfg: &AppConfig, output_width: Option<u32>) -> (u32, u32) {
    let mut max_expanded_w = cfg.notch.expanded_width as f32;
    let mut max_expanded_h = cfg.notch.expanded_height as f32;
    let mut widest_pill = cfg.notch.collapsed_width as f32;
    for &slide in cfg.notch.effective_slides() {
        let (ew, eh) = scene::slide_expanded_size(cfg, slide);
        let (cw, ch) = scene::slide_collapsed_size(cfg, slide);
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

impl CompositorHandler for LinuxAppLoop {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        if self
            .layer
            .as_ref()
            .is_some_and(|l| l.wl_surface() == surface)
        {
            self.scale = new_factor.max(1);
            self.request_redraw();
        }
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
            self.flash_surface
                .on_configure(configure, &self.cfg.flash, qh);
            return;
        }
        if self
            .edge_overlay
            .handle_configure(layer, &configure, &self.cfg, qh)
        {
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

pub(super) struct WakeCallback;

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
