//! Linux Wayland Edge Overlay marquee renderer and multi-strip
//! `LayerShell` manager.

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::time::Instant;

use smithay_client_toolkit::{
    compositor::{CompositorState, FrameCallbackData},
    shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerSurface, LayerSurfaceConfigure,
        },
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm},
};
use tiny_skia::{BlendMode, FilterQuality, PixmapPaint, Transform};
use wayland_client::{
    protocol::{wl_output, wl_shm, wl_surface},
    QueueHandle,
};

use venu_core::config::AppConfig;
use venu_core::edge_overlay::{
    advance_scroll_offset, compute_strip_rect, phrase_unit, repeated_phrase, wrap_scroll_offset,
    Edge, EdgeLayoutKey,
};
use venu_core::notch::layout::Rect;
use venu_core::platform::{FontWeight, Renderer2D, TextAlign, TextStyle, TextVAlign};

use crate::flash::{buffer_scale, buffer_size, render_scale, resolve_scale, OverlayDispatch};
use crate::renderer::LinuxRenderer;

/// Render one frame of an edge marquee strip at 1x into `renderer`, returning
/// the single-phrase advance width (used as the wrap period for continuous
/// scroll).
pub fn render_edge_strip(
    renderer: &mut LinuxRenderer,
    width: u32,
    height: u32,
    config: &AppConfig,
    offset: f32,
    edge: Edge,
) -> f32 {
    render_edge_strip_scaled(renderer, width, height, 1.0, config, offset, edge)
}

/// Render one frame of an edge marquee strip whose layout is `width x height`
/// logical pixels at `scale`, returning the single-phrase advance width in
/// logical pixels.
pub fn render_edge_strip_scaled(
    renderer: &mut LinuxRenderer,
    width: u32,
    height: u32,
    scale: f32,
    config: &AppConfig,
    offset: f32,
    edge: Edge,
) -> f32 {
    let scale = render_scale(scale);
    let buf_w = buffer_size(width, scale);
    let buf_h = buffer_size(height, scale);
    renderer.begin_frame(buf_w, buf_h, scale);
    renderer.clear([0.0, 0.0, 0.0, 0.0]);

    if width == 0 || height == 0 {
        renderer.end_frame();
        return 0.0;
    }

    // Fill strip background with configured color + opacity.
    renderer.clear(config.colors.bg_color);

    if config.text.is_empty() || config.colors.text_color[3] <= 0.0 {
        renderer.end_frame();
        return 0.0;
    }

    let style = TextStyle {
        family: Some(config.font.family.clone()),
        size: config.font.size.max(1.0),
        weight: if config.font.bold {
            FontWeight::Bold
        } else {
            FontWeight::Normal
        },
        italic: config.font.italic,
        align: TextAlign::Left,
        valign: TextVAlign::Center,
        wrap: false,
        ellipsis: false,
        tracking: 0.0,
    };

    // Measure `unit + text` minus `text` so trailing `phrase_spacing` spaces
    // are preserved in the advance width.
    let unit = phrase_unit(&config.text, config.phrase_spacing);
    let two_phrases = format!("{unit}{}", config.text);
    let w_two = renderer
        .measure_text(&two_phrases, &style, f32::INFINITY)
        .width;
    let w_one = renderer
        .measure_text(&config.text, &style, f32::INFINITY)
        .width;
    let single_width = (w_two - w_one).max(1.0);

    let extent = if edge.is_vertical() {
        height as f32
    } else {
        width as f32
    };
    let full_text = repeated_phrase(&config.text, config.phrase_spacing, single_width, extent);
    let current_scroll = wrap_scroll_offset(offset, single_width);
    let draw_w = extent + single_width * 3.0;

    if edge.is_vertical() {
        // Render horizontal text into a scratch surface of size (buffer height
        // x buffer width), then rotate it onto the vertical strip pixmap. Both
        // buffers are physical, so the strip thickness stays `height` at any
        // scale: the buffer is `height * scale` tall and `set_buffer_scale`
        // tells the compositor to map it back down.
        let scratch_w = buffer_size(height, scale);
        let scratch_h = buffer_size(width, scale);
        let mut scratch = LinuxRenderer::new();
        scratch.begin_frame(scratch_w, scratch_h, scale);
        scratch.clear([0.0, 0.0, 0.0, 0.0]);
        scratch.draw_text(
            &full_text,
            &style,
            Rect::new(-current_scroll, 0.0, draw_w - current_scroll, width as f32),
            config.colors.text_color,
        );
        scratch.end_frame();

        let xform = vertical_rotation(edge, buf_w, buf_h);
        let paint = PixmapPaint {
            opacity: 1.0,
            blend_mode: BlendMode::SourceOver,
            quality: FilterQuality::Bilinear,
        };
        renderer
            .pixmap_mut()
            .draw_pixmap(0, 0, scratch.pixmap().as_ref(), &paint, xform, None);
    } else {
        renderer.draw_text(
            &full_text,
            &style,
            Rect::new(-current_scroll, 0.0, draw_w - current_scroll, height as f32),
            config.colors.text_color,
        );
    }

    renderer.end_frame();
    single_width
}

/// Rotation that maps the horizontal scratch buffer onto a vertical strip.
///
/// The translations are the *physical* buffer dimensions of the strip, so the
/// rotated scratch covers it exactly at any scale and the strip thickness is
/// never applied twice.
fn vertical_rotation(edge: Edge, buf_w: u32, buf_h: u32) -> Transform {
    match edge {
        Edge::Left => Transform::from_rotate(-90.0).post_translate(0.0, buf_h as f32),
        Edge::Right => Transform::from_rotate(90.0).post_translate(buf_w as f32, 0.0),
        Edge::Top | Edge::Bottom => Transform::identity(),
    }
}

fn edge_namespace(edge: Edge) -> &'static str {
    match edge {
        Edge::Top => "venu-edge-top",
        Edge::Right => "venu-edge-right",
        Edge::Bottom => "venu-edge-bottom",
        Edge::Left => "venu-edge-left",
    }
}

fn edge_anchor(edge: Edge) -> Anchor {
    match edge {
        Edge::Top => Anchor::TOP | Anchor::LEFT | Anchor::RIGHT,
        Edge::Bottom => Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
        Edge::Left => Anchor::LEFT | Anchor::TOP | Anchor::BOTTOM,
        Edge::Right => Anchor::RIGHT | Anchor::TOP | Anchor::BOTTOM,
    }
}

fn configure_layer_geometry<D: OverlayDispatch>(
    layer: &LayerSurface,
    edge: Edge,
    config: &AppConfig,
    compositor: &CompositorState,
    qh: &QueueHandle<D>,
) {
    let rect = compute_strip_rect(edge, 1920, 1080, config.padding, config.thickness);
    let thick = if edge.is_vertical() {
        rect.width.max(1)
    } else {
        rect.height.max(1)
    };
    let pad = &config.padding;

    layer.set_layer(if config.always_on_top {
        Layer::Overlay
    } else {
        Layer::Bottom
    });
    layer.set_anchor(edge_anchor(edge));
    layer.set_exclusive_zone(-1);
    layer.set_keyboard_interactivity(KeyboardInteractivity::None);

    match edge {
        Edge::Top => {
            layer.set_margin(pad.top as i32, pad.right as i32, 0, pad.left as i32);
            layer.set_size(0, thick);
        }
        Edge::Bottom => {
            layer.set_margin(0, pad.right as i32, pad.bottom as i32, pad.left as i32);
            layer.set_size(0, thick);
        }
        Edge::Left => {
            layer.set_margin(pad.top as i32, 0, pad.bottom as i32, pad.left as i32);
            layer.set_size(thick, 0);
        }
        Edge::Right => {
            layer.set_margin(pad.top as i32, pad.right as i32, pad.bottom as i32, 0);
            layer.set_size(thick, 0);
        }
    }

    // Edge strips are decorative and have no pointer handler, so they must
    // never take input. Claiming the whole strip (the default, `None`) turned
    // every enabled screen edge into a click-swallowing dead zone while
    // click-through was off.
    let region = compositor.wl_compositor().create_region(qh, ());
    layer.wl_surface().set_input_region(Some(&region));
    region.destroy();

    layer.commit();
}

struct EdgeStripSurface {
    edge: Edge,
    layer: LayerSurface,
    pool: SlotPool,
    /// Output the strip is bound to, used to re-read its scale factor.
    output: Option<wl_output::WlOutput>,
    /// Configured size in logical pixels; the buffer is this times `scale`.
    width: u32,
    height: u32,
    /// Buffer scale currently applied to the surface; `0.0` means "not yet
    /// applied", so the first frame always sets it and sizes the buffer.
    scale: f32,
    configured: bool,
    frame_pending: bool,
    needs_redraw: bool,
    offset: f32,
    single_width: f32,
    last_frame: Instant,
}

impl EdgeStripSurface {
    fn create<D: OverlayDispatch>(
        edge: Edge,
        config: &AppConfig,
        compositor: &CompositorState,
        layer_shell: &LayerShell,
        shm: &Shm,
        output: Option<&wl_output::WlOutput>,
        qh: &QueueHandle<D>,
    ) -> Result<Self, String> {
        let wl_surface = compositor.create_surface(qh);
        let layer = layer_shell.create_layer_surface(
            qh,
            wl_surface,
            if config.always_on_top {
                Layer::Overlay
            } else {
                Layer::Bottom
            },
            Some(edge_namespace(edge)),
            output,
        );
        configure_layer_geometry(&layer, edge, config, compositor, qh);

        let initial_bytes = (1920 * config.thickness.clamp(16, 256) * 4) as usize;
        let pool = SlotPool::new(initial_bytes.max(4096), shm)
            .map_err(|e| format!("edge strip SlotPool failed: {e}"))?;

        Ok(Self {
            edge,
            layer,
            pool,
            output: output.cloned(),
            width: 0,
            height: 0,
            scale: 0.0,
            configured: false,
            frame_pending: false,
            needs_redraw: true,
            offset: 0.0,
            single_width: 0.0,
            last_frame: Instant::now(),
        })
    }

    fn unmap(&mut self) {
        self.layer.wl_surface().attach(None, 0, 0);
        self.layer.wl_surface().commit();
        self.configured = false;
        self.frame_pending = false;
        self.scale = 0.0;
    }

    fn draw<D: OverlayDispatch>(
        &mut self,
        renderer: &mut LinuxRenderer,
        config: &AppConfig,
        qh: &QueueHandle<D>,
    ) {
        if !self.configured || self.frame_pending || self.width == 0 || self.height == 0 {
            self.needs_redraw = true;
            return;
        }

        // Re-read the output scale every frame so a monitor change is picked up
        // without recreating the surface.
        let scale = render_scale(resolve_scale(self.output.as_ref(), self.layer.wl_surface()));
        if scale != self.scale {
            self.scale = scale;
            self.layer
                .wl_surface()
                .set_buffer_scale(buffer_scale(scale));
        }

        let buf_w = buffer_size(self.width, self.scale);
        let buf_h = buffer_size(self.height, self.scale);

        let single_w = render_edge_strip_scaled(
            renderer,
            self.width,
            self.height,
            self.scale,
            config,
            self.offset,
            self.edge,
        );
        if single_w > 0.0 {
            self.single_width = single_w;
        }

        let stride = buf_w as i32 * 4;
        let Ok((buffer, canvas)) =
            self.pool
                .create_buffer(buf_w as i32, buf_h as i32, stride, wl_shm::Format::Argb8888)
        else {
            return;
        };

        renderer.write_argb8888(canvas);

        let wl_surface = self.layer.wl_surface();
        wl_surface.damage_buffer(0, 0, buf_w as i32, buf_h as i32);

        self.needs_redraw = false;
        if config.animation.speed != 0.0 {
            self.frame_pending = true;
            wl_surface.frame(qh, FrameCallbackData(wl_surface.clone()));
        }

        if buffer.attach_to(wl_surface).is_ok() {
            self.layer.commit();
        }
    }
}

/// Manages 0–4 Wayland layer-shell edge marquee strips.
///
/// When `overlay_enabled` is false or no edges are selected, all strip
/// surfaces are unmapped and destroyed so idle CPU usage stays at ~0%.
///
/// Each strip is rendered at the scale of the output it is bound to. The scale
/// is re-read on every strip frame, so a scale change lands on the next
/// animation frame or configuration sync; a strip whose animation is stopped
/// and whose config never changes keeps the old scale until restart.
pub struct EdgeOverlayManager {
    strips: HashMap<Edge, EdgeStripSurface>,
    layout_key: Option<EdgeLayoutKey>,
    last_render_config: Option<AppConfig>,
    renderer: LinuxRenderer,
}

impl Default for EdgeOverlayManager {
    fn default() -> Self {
        Self::new()
    }
}

impl EdgeOverlayManager {
    pub fn new() -> Self {
        Self {
            strips: HashMap::new(),
            layout_key: None,
            last_render_config: None,
            renderer: LinuxRenderer::new(),
        }
    }

    pub fn is_active(&self) -> bool {
        !self.strips.is_empty()
    }

    pub fn owns_surface(&self, surface: &wl_surface::WlSurface) -> bool {
        self.strips
            .values()
            .any(|s| s.layer.wl_surface() == surface)
    }

    pub fn owns_layer(&self, layer: &LayerSurface) -> bool {
        self.strips
            .values()
            .any(|s| s.layer.wl_surface() == layer.wl_surface())
    }

    /// Synchronize active Wayland strip surfaces with `config` and trigger
    /// redraws when configuration changes.
    pub fn sync<D: OverlayDispatch>(
        &mut self,
        config: &AppConfig,
        compositor: &CompositorState,
        layer_shell: &LayerShell,
        shm: &Shm,
        output: Option<&wl_output::WlOutput>,
        qh: &QueueHandle<D>,
    ) {
        let key = EdgeLayoutKey::of(config);
        let layout_changed = self.layout_key != Some(key);
        let config_changed = self.last_render_config.as_ref() != Some(config);

        if layout_changed {
            for edge in Edge::ALL {
                let enabled = config.overlay_enabled
                    && match edge {
                        Edge::Top => config.edges.top,
                        Edge::Right => config.edges.right,
                        Edge::Bottom => config.edges.bottom,
                        Edge::Left => config.edges.left,
                    };

                if enabled {
                    if let Some(strip) = self.strips.get_mut(&edge) {
                        configure_layer_geometry(&strip.layer, edge, config, compositor, qh);
                        strip.needs_redraw = true;
                    } else if let Ok(strip) = EdgeStripSurface::create(
                        edge,
                        config,
                        compositor,
                        layer_shell,
                        shm,
                        output,
                        qh,
                    ) {
                        self.strips.insert(edge, strip);
                    }
                } else if let Some(mut old) = self.strips.remove(&edge) {
                    old.unmap();
                }
            }
            self.layout_key = Some(key);
        }

        if config_changed {
            self.last_render_config = Some(config.clone());
            for strip in self.strips.values_mut() {
                strip.needs_redraw = true;
                if !strip.frame_pending {
                    strip.last_frame = Instant::now();
                    strip.draw(&mut self.renderer, config, qh);
                }
            }
        }
    }

    /// Handle `LayerShellHandler::configure` for an edge strip surface.
    /// Returns `true` if `layer` belonged to this manager.
    pub fn handle_configure<D: OverlayDispatch>(
        &mut self,
        layer: &LayerSurface,
        configure: &LayerSurfaceConfigure,
        config: &AppConfig,
        qh: &QueueHandle<D>,
    ) -> bool {
        let Some(strip) = self
            .strips
            .values_mut()
            .find(|s| s.layer.wl_surface() == layer.wl_surface())
        else {
            return false;
        };

        let fallback = compute_strip_rect(strip.edge, 1920, 1080, config.padding, config.thickness);
        strip.width = NonZeroU32::new(configure.new_size.0).map_or(fallback.width, NonZeroU32::get);
        strip.height =
            NonZeroU32::new(configure.new_size.1).map_or(fallback.height, NonZeroU32::get);
        strip.configured = true;
        strip.needs_redraw = true;
        strip.last_frame = Instant::now();
        strip.draw(&mut self.renderer, config, qh);
        true
    }

    /// Handle `LayerShellHandler::closed` for an edge strip surface.
    /// Returns `true` if `layer` belonged to this manager.
    pub fn handle_closed(&mut self, layer: &LayerSurface) -> bool {
        let target_edge = self
            .strips
            .iter()
            .find(|(_, s)| s.layer.wl_surface() == layer.wl_surface())
            .map(|(&edge, _)| edge);

        if let Some(edge) = target_edge {
            if let Some(mut strip) = self.strips.remove(&edge) {
                strip.unmap();
            }
            true
        } else {
            false
        }
    }

    /// Handle `CompositorHandler::frame` for an edge strip surface.
    /// Returns `true` if `surface` belonged to this manager.
    pub fn on_frame_callback<D: OverlayDispatch>(
        &mut self,
        surface: &wl_surface::WlSurface,
        config: &AppConfig,
        qh: &QueueHandle<D>,
    ) -> bool {
        let Some(strip) = self
            .strips
            .values_mut()
            .find(|s| s.layer.wl_surface() == surface)
        else {
            return false;
        };

        strip.frame_pending = false;
        let now = Instant::now();
        let dt = now.duration_since(strip.last_frame).as_secs_f32().min(0.1);
        strip.last_frame = now;

        let moving = config.animation.speed != 0.0;
        if moving {
            strip.offset = advance_scroll_offset(
                strip.offset,
                config.animation.speed,
                config.animation.reverse,
                dt,
                strip.single_width,
            );
            strip.needs_redraw = true;
        }

        if strip.needs_redraw {
            strip.draw(&mut self.renderer, config, qh);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_skia::Point;

    #[test]
    fn vertical_strips_use_physical_buffers_without_doubling_thickness() {
        // A 36px logical strip: the buffer grows with the scale, and the
        // rotated scratch buffer still lands exactly on it, so the compositor
        // maps the strip back to 36 logical pixels instead of 72.
        for scale in [1.0f32, 1.25, 1.5, 2.0] {
            let (width, height) = (36u32, 480u32);
            let buf_w = buffer_size(width, scale);
            let buf_h = buffer_size(height, scale);
            assert_eq!(buf_w, buffer_size(36, scale));
            assert!((buf_w as f32 / scale - 36.0).abs() <= 1.0 / scale);

            let scratch_w = buffer_size(height, scale);
            let scratch_h = buffer_size(width, scale);

            for edge in [Edge::Left, Edge::Right] {
                let xform = vertical_rotation(edge, buf_w, buf_h);
                let corners: Vec<Point> = [
                    (0.0, 0.0),
                    (scratch_w as f32, 0.0),
                    (0.0, scratch_h as f32),
                    (scratch_w as f32, scratch_h as f32),
                ]
                .into_iter()
                .map(|(x, y)| {
                    let mut point = Point::from_xy(x, y);
                    xform.map_point(&mut point);
                    point
                })
                .collect();

                let min_x = corners.iter().map(|p| p.x).fold(f32::INFINITY, f32::min);
                let max_x = corners
                    .iter()
                    .map(|p| p.x)
                    .fold(f32::NEG_INFINITY, f32::max);
                let min_y = corners.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
                let max_y = corners
                    .iter()
                    .map(|p| p.y)
                    .fold(f32::NEG_INFINITY, f32::max);

                assert!(
                    (max_x - min_x - buf_w as f32).abs() < 0.01,
                    "{edge:?} at {scale}x covers {} px, buffer is {buf_w}",
                    max_x - min_x
                );
                assert!(
                    (max_y - min_y - buf_h as f32).abs() < 0.01,
                    "{edge:?} at {scale}x covers {} px, buffer is {buf_h}",
                    max_y - min_y
                );
                assert!(min_x >= -0.01 && min_y >= -0.01, "{edge:?} at {scale}x");
            }
        }
    }

    #[test]
    fn render_edge_strip_horizontal_and_vertical_produce_non_empty_pixels() {
        let mut renderer = LinuxRenderer::new();
        let mut cfg = AppConfig {
            text: "VENU EDGE MARQUEE".to_string(),
            ..Default::default()
        };
        cfg.colors.bg_color = [0.08, 0.08, 0.12, 0.90];
        cfg.colors.text_color = [1.0, 0.9, 0.2, 1.0];

        let cycle_top = render_edge_strip(&mut renderer, 640, 36, &cfg, 24.0, Edge::Top);
        assert!(cycle_top > 10.0);
        let top_lit = renderer
            .pixmap()
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[0] > 180 && px[1] > 150)
            .count();
        assert!(
            top_lit > 20,
            "expected yellow text pixels on top strip, got {top_lit}"
        );

        let cycle_left = render_edge_strip(&mut renderer, 36, 480, &cfg, 18.0, Edge::Left);
        assert!(cycle_left > 10.0);
        let left_lit = renderer
            .pixmap()
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[0] > 180 && px[1] > 150)
            .count();
        assert!(
            left_lit > 20,
            "expected rotated yellow text pixels on left strip, got {left_lit}"
        );
    }
}
