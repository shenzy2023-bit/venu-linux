//! Wayland layer-shell surface sizing, input/blur regions, and SCTK protocol handlers.

use std::num::NonZeroU32;
use std::sync::Arc;

use smithay_client_toolkit::{
    compositor::CompositorHandler,
    delegate_dispatch2, delegate_registry,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::SeatState,
    shell::{
        wlr_layer::{Anchor, Layer, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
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

use venu_core::config::{AppConfig, NotchAlign};
use venu_core::notch::geom::{shape_scanline_rects, NotchShape};
use venu_core::notch::layout;
use venu_core::notch::paint::Scene;
use venu_core::notch::scene;
use venu_core::notch::theme;

use crate::fullscreen::FullscreenMonitor;

use super::helpers::{kde_motion_factor, surface_origin};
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

/// Pick which output the notch belongs on.
///
/// An explicit `--output` name wins over `monitor_index`. A name that is no
/// longer present falls back to the index rule, and an index past the end of
/// the list falls back to the last output, so unplugging a monitor never
/// leaves the notch without a surface at all.
pub(super) fn resolve_target_index(
    names: &[&str],
    monitor_name: Option<&str>,
    monitor_index: usize,
) -> Option<usize> {
    if let Some(name) = monitor_name {
        if let Some(found) = names.iter().position(|n| *n == name) {
            return Some(found);
        }
    }
    if names.is_empty() {
        None
    } else {
        Some(monitor_index.min(names.len() - 1))
    }
}

/// [`resolve_target_index`] over the live output list.
pub(super) fn resolve_target_output<'a>(
    outputs: &'a [OutputSummary],
    monitor_name: Option<&str>,
    monitor_index: usize,
) -> Option<&'a OutputSummary> {
    let names: Vec<&str> = outputs.iter().map(|o| o.name.as_str()).collect();
    resolve_target_index(&names, monitor_name, monitor_index).map(|i| &outputs[i])
}

impl LinuxAppLoop {
    /// Create the notch's layer surface, or move the existing one to the
    /// output the configuration now points at.
    ///
    /// Used for the first bind and for every hotplug or monitor change, so
    /// there is exactly one place that knows how to set the surface up.
    /// Returns `true` when a surface was created or replaced.
    pub(super) fn create_or_rebind_layer_surface(
        &mut self,
        qh: &QueueHandle<Self>,
        force_recreate: bool,
    ) -> bool {
        let outputs = list_outputs(&self.output_state);
        let target = resolve_target_output(
            &outputs,
            self.monitor_name.as_deref(),
            self.cfg.notch.monitor_index,
        );
        let target_name = target.map(|o| o.name.clone());
        let target_wl_output = target.map(|o| o.wl_output.clone());
        let output_width = target.and_then(|o| o.size.and_then(|(w, _)| u32::try_from(w).ok()));
        let scale = target.map_or(1, |o| o.scale.max(1));

        // Nothing to do while the same output is still there at the same size.
        let needs_rebind = self.layer.is_none()
            || force_recreate
            || target_name != self.bound_output_name
            || output_width != self.output_width;
        if !needs_rebind {
            return false;
        }

        let (new_w, new_h) = compute_surface_size(&self.cfg, output_width);

        // Tear the old protocol objects down first: the blur object belongs to
        // the surface it was created for, so it has to go before the surface.
        if let Some((_, effect)) = self.blur_effect.take() {
            effect.destroy();
        }
        // Dropping the layer surface destroys the layer role and wl_surface.
        self.layer = None;
        self.frame_pending = false;
        self.last_input_rects.clear();
        self.last_blur_rects.clear();
        // A new surface has nothing painted on it yet, so the first frame has
        // to damage the whole buffer and forget the old one's bounds.
        self.last_damage_px = None;
        self.force_full_damage = true;
        // The edge overlay follows this surface's output: a rebind is exactly
        // the moment it has to be re-synced.
        self.overlay_sync_rev = self.overlay_sync_rev.wrapping_add(1);
        // Pointer state belongs to the old surface: its leave event will be
        // filtered out as stale, so forget the position rather than believe a
        // stale one, and do not carry a held button onto the new surface.
        self.cursor = None;
        self.left_down = false;
        self.right_down = false;
        // A menu card is positioned in the old surface's coordinates.
        self.menu = None;

        let surface = self.compositor.create_surface(qh);
        let layer = self.layer_shell.create_layer_surface(
            qh,
            surface,
            Layer::Overlay,
            Some("venu-notch"),
            target_wl_output.as_ref(),
        );

        let anchor = match self.cfg.notch.align {
            NotchAlign::Left => Anchor::TOP | Anchor::LEFT,
            NotchAlign::Right => Anchor::TOP | Anchor::RIGHT,
            NotchAlign::Center => Anchor::TOP,
        };
        layer.set_anchor(anchor);
        layer.set_exclusive_zone(-1);
        let keyboard = self.desired_keyboard_interactivity();
        layer.set_keyboard_interactivity(keyboard);
        layer.set_size(new_w, new_h);

        // Optional ext_background_effect_v1 blur, rebound to the new surface.
        if let Some(mgr) = self.blur_mgr.as_ref() {
            let effect = mgr.get_background_effect(layer.wl_surface(), qh, ());
            self.blur_effect = Some((mgr.clone(), effect));
        }

        layer.commit();
        self.layer = Some(layer);

        self.keyboard_interactivity = keyboard;
        self.width = new_w;
        self.height = new_h;
        self.output_width = output_width;
        self.scale = scale;
        self.selected_output = target_wl_output;
        self.bound_output_name = target_name.clone();
        self.first_configure = true;

        // Where the compositor will actually put this surface: the window
        // proximity test compares KWin's global rectangles against it, and the
        // origin is not reported by the protocol.
        let output_pos = target.and_then(|o| o.position).unwrap_or((0, 0));
        let output_size = target.and_then(|o| o.size).unwrap_or((
            i32::try_from(self.width).unwrap_or(i32::MAX),
            i32::try_from(self.height).unwrap_or(i32::MAX),
        ));
        self.surface_origin = surface_origin(
            self.cfg.notch.align,
            output_pos,
            output_size,
            (self.width, self.height),
        );
        // The proximity test reads this rect every frame; an inverted one would
        // silently never match a window, so catch it while a rebind is cheap.
        let (left, _, right, _) = self.notch_global_rect();
        debug_assert!(
            right >= left,
            "global notch rect is inverted: {left}..{right}"
        );

        // A desktop that disables animations is worth exactly one line in the
        // log: the fold will snap instead of moving, and that should not look
        // like a bug. Read once per bind — never per frame.
        let motion = kde_motion_factor();
        self.state.motion_factor = motion;
        if motion == 0.0 {
            eprintln!("[venu-motion] the desktop disables animations; transitions will snap");
        }

        // Fullscreen and window geometry have to be watched on the output the
        // notch actually sits on, not the one it started on. The watcher pokes
        // this loop, so a window arriving under the notch folds it on the next
        // frame instead of on the next idle wake-up.
        let monitor = target_name.unwrap_or_default();
        match self.fullscreen_monitor.as_mut() {
            Some(handle) => {
                handle.set_target_output(&monitor);
                handle.set_wake(Arc::clone(&self.wake));
            }
            None => {
                let watcher = FullscreenMonitor::start(monitor);
                watcher.set_wake(Arc::clone(&self.wake));
                self.fullscreen_monitor = Some(watcher);
            }
        }

        true
    }

    /// Any output hotplug: move the notch if its output went away or came
    /// back, then re-sync the edge overlay, which follows the same output.
    /// The fresh surface's own configure event asks for the first frame.
    pub(super) fn handle_output_change(&mut self, qh: &QueueHandle<Self>) {
        // Before the first bind there is nothing to move: `run` creates the
        // surface once the initial output roundtrips have settled.
        if self.layer.is_some() {
            self.create_or_rebind_layer_surface(qh, false);
        }
        // A hotplug can leave the surface where it is and still move the
        // overlay's target output, so take the revision by hand here.
        self.overlay_sync_rev = self.overlay_sync_rev.wrapping_add(1);
        self.sync_edge_overlay_if_needed(qh);
    }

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
        //
        //    Only themes that ask for a blurred backdrop get one: Dark, Light
        //    and Transparent declare `blur_backdrop: false`, and blurring them
        //    anyway is what made every theme look like the same frosted slab.
        let wants_blur = theme::Palette::for_theme(self.cfg.notch.theme).blur_backdrop;
        if let Some((_, ref eff)) = self.blur_effect {
            let blur_rects = if self.suppressed_by_fullscreen || !wants_blur {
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
        self.handle_output_change(qh);
    }

    fn update_output(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
        self.handle_output_change(qh);
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
        self.handle_output_change(qh);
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
        // A surface replaced during a monitor rebind can still have a close
        // event in flight. Only the live one means the compositor wants the
        // notch gone; a stale one must not take the whole app down.
        let is_current = self
            .layer
            .as_ref()
            .is_some_and(|cur| cur.wl_surface() == layer.wl_surface());
        if is_current {
            self.exit = true;
        }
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
            // Nothing is on the surface yet: the first frame owns all of it.
            self.force_full_damage = true;
            self.last_damage_px = None;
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
