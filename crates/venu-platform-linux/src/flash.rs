//! Linux Wayland FlashScreen renderer, on-demand overlay surface, and
//! cross-process preview trigger.

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use cosmic_text::SwashContent;
use smithay_client_toolkit::{
    compositor::{CompositorState, FrameCallbackData, SurfaceData},
    output::OutputData,
    reexports::protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1,
    shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerSurface, LayerSurfaceConfigure,
            LayerSurfaceData,
        },
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm},
};
use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, Paint, Pixmap, PixmapPaint, Stroke, Transform,
};
use wayland_client::{
    protocol::{wl_callback, wl_output, wl_region, wl_shm, wl_surface},
    Dispatch, Proxy, QueueHandle,
};

use venu_core::config::{FlashBackground, FlashConfig, FlashContent, FlashLayout};
use venu_core::flash::{draw_params, FlashFrameState};
use venu_core::notch::layout::Rect;
use venu_core::platform::{
    FontWeight, ImageData, ImageId, Renderer2D, TextAlign, TextStyle, TextVAlign,
};

use crate::renderer::{blend_premul, rounded_rect_path, LinuxRenderer};

/// Wayland dispatch bound needed to create and drive an overlay surface.
///
/// The overlays are generic over the application state `D` instead of naming
/// `window::LinuxAppLoop`, so `flash` and `edge_overlay` stay leaves of the
/// module graph instead of importing `window`. The state only has to dispatch
/// the four object kinds a layer-shell overlay touches: the surface, its input
/// region, the layer surface itself, and its frame callback.
pub trait OverlayDispatch:
    Dispatch<wl_surface::WlSurface, SurfaceData<()>>
    + Dispatch<wl_region::WlRegion, ()>
    + Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, LayerSurfaceData>
    + Dispatch<wl_callback::WlCallback, FrameCallbackData>
    + 'static
{
}

impl<D> OverlayDispatch for D where
    D: Dispatch<wl_surface::WlSurface, SurfaceData<()>>
        + Dispatch<wl_region::WlRegion, ()>
        + Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, LayerSurfaceData>
        + Dispatch<wl_callback::WlCallback, FrameCallbackData>
        + 'static
{
}

/// Corner radius of the FlashScreen background card.
pub const BG_RADIUS: f32 = 28.0;

/// Gap between the text and the image when a flash carries both.
pub const BLOCK_GAP: f32 = 32.0;

/// Highest buffer scale either overlay will allocate a buffer for.
pub(crate) const MAX_RENDER_SCALE: f32 = 4.0;

/// Resolve a compositor-supplied scale factor into the scale the overlays
/// render at.
///
/// The factor is untrusted input: unusable values fall back to 1x, and a huge
/// one is capped instead of allocating an enormous shm buffer.
pub(crate) fn render_scale(raw: f32) -> f32 {
    if !raw.is_finite() || raw < 1.0 {
        return 1.0;
    }
    raw.min(MAX_RENDER_SCALE)
}

/// Buffer size in physical pixels for a logical size rendered at `scale`.
///
/// Layout stays in logical pixels; only the buffer (and the glyph rasteriser,
/// through `begin_frame`'s scale) is scaled. A 2x output therefore gets a 2x
/// buffer drawn natively instead of a 1x buffer the compositor has to upscale.
pub(crate) fn buffer_size(logical: u32, scale: f32) -> u32 {
    let physical = (logical as f64 * render_scale(scale) as f64).round();
    if physical < 1.0 {
        1
    } else {
        physical.min(u32::MAX as f64) as u32
    }
}

/// The integral `wl_surface.set_buffer_scale` value for `scale`.
///
/// The protocol request only takes integers, and it has to agree with the
/// ratio between the buffer and the logical size the compositor is told, so a
/// fractional factor is rounded to the ratio [`buffer_size`] allocated.
pub(crate) fn buffer_scale(scale: f32) -> i32 {
    render_scale(scale).round().max(1.0) as i32
}

/// Scale factor of the output a surface is bound to.
fn output_scale(output: &wl_output::WlOutput) -> f32 {
    output
        .data::<OutputData>()
        .map_or(1.0, |data| render_scale(data.scale_factor() as f32))
}

/// Scale factor the surface itself reports: `wl_surface.preferred_buffer_scale`
/// on protocol version 6, the output it entered on older versions.
fn surface_scale(surface: &wl_surface::WlSurface) -> f32 {
    surface
        .data::<SurfaceData<()>>()
        .map_or(1.0, |data| render_scale(data.scale_factor() as f32))
}

/// Scale to render a surface at.
///
/// The bound output wins, because that is the scale the compositor will map the
/// buffer onto; the surface's own factor is the fallback for the window between
/// the first commit and the output enter event.
pub(crate) fn resolve_scale(
    output: Option<&wl_output::WlOutput>,
    surface: &wl_surface::WlSurface,
) -> f32 {
    match output {
        Some(output) => output_scale(output),
        None => surface_scale(surface),
    }
}

/// In-process immediate preview trigger shared across GUI and overlay loop.
pub static FLASH_PREVIEW_REQUESTED: AtomicBool = AtomicBool::new(false);

const PREVIEW_SIGNAL_FILENAME: &str = "venu-flash-preview";

/// Preferred cross-process preview signal file:
/// `$XDG_RUNTIME_DIR/venu-flash-preview`, falling back to
/// `$XDG_CACHE_HOME/venu/venu-flash-preview` -> `~/.cache/venu/venu-flash-preview` ->
/// `/tmp/venu-<uid>/venu-flash-preview`.
pub fn flash_preview_signal_path() -> PathBuf {
    let xdg_runtime = std::env::var_os("XDG_RUNTIME_DIR");
    let xdg_cache = std::env::var_os("XDG_CACHE_HOME");
    let home = std::env::var_os("HOME");
    crate::runtime_dir::resolve_runtime_path(
        xdg_runtime.as_deref(),
        xdg_cache.as_deref(),
        home.as_deref(),
        PREVIEW_SIGNAL_FILENAME,
        crate::runtime_dir::current_uid(),
    )
}

/// Request an immediate flash preview both in-process and across processes.
pub fn request_flash_preview() {
    FLASH_PREVIEW_REQUESTED.store(true, Ordering::Release);
    let path = flash_preview_signal_path();
    if let Err(err) = crate::runtime_dir::ensure_private_parent_dir(&path) {
        eprintln!(
            "[venu-flash] failed to prepare runtime dir for {}: {err}",
            path.display()
        );
        return;
    }
    let _ = std::fs::write(&path, b"1");
}

/// Check and consume any pending flash preview request (in-process atomic or
/// cross-process signal file).
pub fn consume_flash_preview() -> bool {
    let mut requested = FLASH_PREVIEW_REQUESTED.swap(false, Ordering::AcqRel);
    let path = flash_preview_signal_path();
    if path.exists() {
        let _ = std::fs::remove_file(&path);
        requested = true;
    }
    requested
}

struct ImageCache {
    entries: HashMap<String, (ImageId, u32, u32)>,
    failed: HashSet<String>,
    next_id: u64,
}

impl Default for ImageCache {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            failed: HashSet::new(),
            next_id: 10_000,
        }
    }
}

impl ImageCache {
    fn ensure_image(
        &mut self,
        renderer: &mut LinuxRenderer,
        path: &str,
    ) -> Option<(ImageId, u32, u32)> {
        if let Some(&entry) = self.entries.get(path) {
            return Some(entry);
        }
        if self.failed.contains(path) {
            return None;
        }
        match load_rgba_image(path) {
            Some(data) => {
                let id = ImageId(self.next_id);
                self.next_id += 1;
                let w = data.width;
                let h = data.height;
                renderer.upload_image(id, &data);
                self.entries.insert(path.to_string(), (id, w, h));
                Some((id, w, h))
            }
            None => {
                self.failed.insert(path.to_string());
                None
            }
        }
    }
}

fn load_rgba_image(path: &str) -> Option<ImageData> {
    let img = image::open(path).ok()?.to_rgba8();
    let (width, height) = img.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    Some(ImageData {
        width,
        height,
        rgba: img.into_raw(),
    })
}

/// Stateful FlashScreen renderer with decoded image caching.
pub struct FlashRenderer {
    renderer: LinuxRenderer,
    images: ImageCache,
}

impl Default for FlashRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl FlashRenderer {
    pub fn new() -> Self {
        Self {
            renderer: LinuxRenderer::new(),
            images: ImageCache::default(),
        }
    }

    pub fn renderer(&self) -> &LinuxRenderer {
        &self.renderer
    }

    /// Render a frame whose layout is `width x height` logical pixels at
    /// `scale` (so the buffer is `width * scale` physical pixels).
    pub fn render(
        &mut self,
        cfg: &FlashConfig,
        state: &FlashFrameState,
        width: u32,
        height: u32,
        scale: f32,
    ) {
        render_flash_frame_inner(
            &mut self.renderer,
            Some(&mut self.images),
            cfg,
            state,
            width,
            height,
            scale,
        );
    }
}

/// Render a single FlashScreen frame into `renderer`'s framebuffer at
/// `(width, height)` logical pixels and 1x scale. Suitable for both offscreen
/// tests and scale-1 outputs.
pub fn render_flash_frame(
    renderer: &mut LinuxRenderer,
    cfg: &FlashConfig,
    state: &FlashFrameState,
    width: u32,
    height: u32,
) {
    render_flash_frame_inner(renderer, None, cfg, state, width, height, 1.0);
}

/// Render a single HiDPI FlashScreen frame: layout stays in `width x height`
/// logical pixels while the buffer and the glyphs are rasterised at `scale`.
pub fn render_flash_frame_scaled(
    renderer: &mut LinuxRenderer,
    cfg: &FlashConfig,
    state: &FlashFrameState,
    width: u32,
    height: u32,
    scale: f32,
) {
    render_flash_frame_inner(renderer, None, cfg, state, width, height, scale);
}

struct TextPart {
    text: String,
    style: TextStyle,
    box_w: f32,
    w: f32,
    h: f32,
    /// The shaped text contains colour glyphs (emoji), whose own palette the
    /// mask pass has to keep instead of tinting the coverage.
    colour_glyphs: bool,
}

enum ImageSource {
    Cached(ImageId),
    Transient(Pixmap),
}

struct ImagePart {
    source: ImageSource,
    w: f32,
    h: f32,
}

fn render_flash_frame_inner(
    renderer: &mut LinuxRenderer,
    image_cache: Option<&mut ImageCache>,
    cfg: &FlashConfig,
    state: &FlashFrameState,
    width: u32,
    height: u32,
    scale: f32,
) {
    let scale = render_scale(scale);
    renderer.begin_frame(buffer_size(width, scale), buffer_size(height, scale), scale);
    renderer.clear([0.0, 0.0, 0.0, 0.0]);

    if width == 0 || height == 0 {
        renderer.end_frame();
        return;
    }

    let show_text = matches!(cfg.content, FlashContent::Text | FlashContent::Both);
    let show_image = matches!(cfg.content, FlashContent::Image | FlashContent::Both);

    let text_part = if show_text {
        build_text_part(renderer, cfg, cfg.text_for_turn(state.turn), width)
    } else {
        None
    };

    let image_part = if show_image {
        build_image_part(renderer, image_cache, cfg, state.turn, width, height)
    } else {
        None
    };

    let (block_w, block_h) = match (&text_part, &image_part) {
        (Some(tp), Some(ip)) => match cfg.layout {
            FlashLayout::TextTop | FlashLayout::TextBottom => {
                (tp.w.max(ip.w), tp.h + BLOCK_GAP + ip.h)
            }
            FlashLayout::TextLeft | FlashLayout::TextRight => {
                (tp.w + BLOCK_GAP + ip.w, tp.h.max(ip.h))
            }
        },
        (Some(tp), None) => (tp.w, tp.h),
        (None, Some(ip)) => (ip.w, ip.h),
        (None, None) => {
            renderer.end_frame();
            return;
        }
    };

    let mut text_c = (0.0f32, 0.0f32);
    let mut image_c = (0.0f32, 0.0f32);
    if let (Some(tp), Some(ip)) = (&text_part, &image_part) {
        match cfg.layout {
            FlashLayout::TextTop => {
                text_c = (0.0, -block_h * 0.5 + tp.h * 0.5);
                image_c = (0.0, block_h * 0.5 - ip.h * 0.5);
            }
            FlashLayout::TextBottom => {
                image_c = (0.0, -block_h * 0.5 + ip.h * 0.5);
                text_c = (0.0, block_h * 0.5 - tp.h * 0.5);
            }
            FlashLayout::TextLeft => {
                text_c = (-block_w * 0.5 + tp.w * 0.5, 0.0);
                image_c = (block_w * 0.5 - ip.w * 0.5, 0.0);
            }
            FlashLayout::TextRight => {
                image_c = (-block_w * 0.5 + ip.w * 0.5, 0.0);
                text_c = (block_w * 0.5 - tp.w * 0.5, 0.0);
            }
        }
    }

    let pad = cfg.bg_padding.clamp(0.0, 200.0);
    let params = draw_params(cfg.anim, state.phase, width as f32, block_w + pad * 2.0);
    if params.alpha <= 0.001 {
        renderer.end_frame();
        return;
    }

    let card_w = buffer_size((block_w + pad * 2.0).ceil().max(1.0) as u32, scale);
    let card_h = buffer_size((block_h + pad * 2.0).ceil().max(1.0) as u32, scale);
    let Some(mut card) = Pixmap::new(card_w, card_h) else {
        renderer.end_frame();
        return;
    };

    let card_cx = card_w as f32 * 0.5;
    let card_cy = card_h as f32 * 0.5;

    paint_background(&mut card, cfg, card_w as f32, card_h as f32, scale);

    if let Some(ip) = &image_part {
        let dst_x = card_cx + (image_c.0 - ip.w * 0.5) * scale;
        let dst_y = card_cy + (image_c.1 - ip.h * 0.5) * scale;
        let img_pixmap = match &ip.source {
            ImageSource::Cached(id) => renderer.get_image(*id),
            ImageSource::Transient(p) => Some(p),
        };
        if let Some(src) = img_pixmap {
            let sx = ip.w * scale / src.width() as f32;
            let sy = ip.h * scale / src.height() as f32;
            let xform = Transform::from_scale(sx, sy).post_translate(dst_x, dst_y);
            let paint = PixmapPaint {
                opacity: 1.0,
                blend_mode: BlendMode::SourceOver,
                quality: FilterQuality::Bilinear,
            };
            card.draw_pixmap(0, 0, src.as_ref(), &paint, xform, None);
        }
    }

    if let Some(tp) = &text_part {
        paint_text(
            renderer,
            &mut card,
            cfg,
            state,
            tp,
            (card_cx + text_c.0 * scale, card_cy + text_c.1 * scale),
            scale,
        );
    }

    let xform = Transform::from_translate(-card_cx, -card_cy)
        .post_scale(params.scale, params.scale)
        .post_translate(
            width as f32 * 0.5 * scale + params.offset_x * scale,
            height as f32 * 0.5 * scale,
        );
    let paint = PixmapPaint {
        opacity: params.alpha.clamp(0.0, 1.0),
        blend_mode: BlendMode::SourceOver,
        quality: FilterQuality::Bilinear,
    };
    renderer
        .pixmap_mut()
        .draw_pixmap(0, 0, card.as_ref(), &paint, xform, None);

    renderer.end_frame();
}

fn build_text_part(
    renderer: &mut LinuxRenderer,
    cfg: &FlashConfig,
    text: &str,
    screen_w: u32,
) -> Option<TextPart> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }

    let box_w = (screen_w as f32 * 0.92).max(16.0);
    let style = TextStyle {
        family: Some(cfg.font.family.clone()),
        size: cfg.font.size.clamp(8.0, 512.0),
        weight: if cfg.font.bold {
            FontWeight::Bold
        } else {
            FontWeight::Normal
        },
        italic: cfg.font.italic,
        ellipsis: false,
        align: TextAlign::Center,
        valign: TextVAlign::Center,
        wrap: true,
        tracking: 0.0,
    };

    let size = renderer.measure_text(text, &style, box_w);
    if size.height <= 0.0 {
        return None;
    }

    // Styled text can still contain colour glyphs, which carry their own
    // palette; ask the renderer's font cache so the mask pass knows whether to
    // tint coverage or keep it.
    let buffer = renderer.shape_text_buffer(text, &style, box_w);
    let (font_system, swash_cache) = renderer.font_system_and_cache();
    let colour_glyphs = buffer.layout_runs().any(|run| {
        run.glyphs.iter().any(|glyph| {
            swash_cache
                .get_image(font_system, glyph.physical((0.0, 0.0), 1.0).cache_key)
                .as_ref()
                .is_some_and(|image| image.content == SwashContent::Color)
        })
    });

    Some(TextPart {
        text: text.to_string(),
        style,
        box_w,
        w: size.width.max(1.0),
        h: size.height.max(1.0),
        colour_glyphs,
    })
}

fn build_image_part(
    renderer: &mut LinuxRenderer,
    image_cache: Option<&mut ImageCache>,
    cfg: &FlashConfig,
    turn: u32,
    screen_w: u32,
    screen_h: u32,
) -> Option<ImagePart> {
    let path = cfg.image_for_turn(turn);
    if path.is_empty() {
        return None;
    }

    let (source, img_w, img_h) = if let Some(cache) = image_cache {
        let (id, w, h) = cache.ensure_image(renderer, path)?;
        (ImageSource::Cached(id), w as f32, h as f32)
    } else {
        let data = load_rgba_image(path)?;
        let mut pixmap = Pixmap::new(data.width, data.height)?;
        for (dst, src) in pixmap
            .data_mut()
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(data.rgba.as_chunks::<4>().0.iter())
        {
            let a = src[3] as f32 / 255.0;
            dst[0] = (src[0] as f32 * a).round().min(255.0) as u8;
            dst[1] = (src[1] as f32 * a).round().min(255.0) as u8;
            dst[2] = (src[2] as f32 * a).round().min(255.0) as u8;
            dst[3] = src[3];
        }
        (
            ImageSource::Transient(pixmap),
            data.width as f32,
            data.height as f32,
        )
    };

    if img_w <= 0.0 || img_h <= 0.0 {
        return None;
    }

    let max_h = screen_h as f32 * cfg.image_scale.clamp(0.1, 1.0);
    let max_w = screen_w as f32 * 0.9;
    let scale = (max_h / img_h).min(max_w / img_w);

    Some(ImagePart {
        source,
        w: img_w * scale,
        h: img_h * scale,
    })
}

fn paint_background(card: &mut Pixmap, cfg: &FlashConfig, card_w: f32, card_h: f32, scale: f32) {
    let strength = cfg.bg_strength.clamp(0.0, 1.0);
    if strength <= 0.02 || cfg.bg_kind == FlashBackground::Transparent {
        return;
    }

    let rect = Rect::new(0.0, 0.0, card_w, card_h);
    let Some(path) = rounded_rect_path(rect, BG_RADIUS * scale) else {
        return;
    };

    let fill_rgba = match cfg.bg_kind {
        FlashBackground::Transparent => return,
        FlashBackground::White => [1.0, 1.0, 1.0, strength],
        FlashBackground::Dark => [0.04, 0.05, 0.08, strength],
        FlashBackground::Frosted => [0.90, 0.93, 0.98, strength * 0.48],
        FlashBackground::Blur => [0.06, 0.08, 0.12, strength * 0.30],
    };

    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    paint.set_color(
        Color::from_rgba(
            fill_rgba[0].clamp(0.0, 1.0),
            fill_rgba[1].clamp(0.0, 1.0),
            fill_rgba[2].clamp(0.0, 1.0),
            fill_rgba[3].clamp(0.0, 1.0),
        )
        .unwrap_or(Color::TRANSPARENT),
    );
    card.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );

    if cfg.bg_kind == FlashBackground::Frosted {
        let inset_px = 0.5 * scale;
        let inset = Rect::new(
            inset_px,
            inset_px,
            (card_w - inset_px).max(inset_px),
            (card_h - inset_px).max(inset_px),
        );
        if let Some(stroke_path) = rounded_rect_path(inset, ((BG_RADIUS - 0.5) * scale).max(0.0)) {
            let mut stroke_paint = Paint {
                anti_alias: true,
                ..Paint::default()
            };
            stroke_paint.set_color(
                Color::from_rgba(1.0, 1.0, 1.0, (strength * 0.25).clamp(0.0, 1.0))
                    .unwrap_or(Color::TRANSPARENT),
            );
            let stroke = Stroke {
                width: scale,
                ..Stroke::default()
            };
            card.stroke_path(
                &stroke_path,
                &stroke_paint,
                &stroke,
                Transform::identity(),
                None,
            );
        }
    }
}

fn sample_text_gradient(colors: &[[f32; 4]], turn: u32, t: f32) -> [f32; 4] {
    let n = colors.len();
    if n == 0 {
        return [1.0, 1.0, 1.0, 1.0];
    }
    if n == 1 {
        return colors[0];
    }
    let pos = t.clamp(0.0, 1.0) * (n - 1) as f32;
    let i0 = (pos.floor() as usize).min(n - 1);
    let i1 = (i0 + 1).min(n - 1);
    let frac = pos - i0 as f32;
    let c0 = colors[(turn as usize + i0) % n];
    let c1 = colors[(turn as usize + i1) % n];
    [
        c0[0] + (c1[0] - c0[0]) * frac,
        c0[1] + (c1[1] - c0[1]) * frac,
        c0[2] + (c1[2] - c0[2]) * frac,
        c0[3] + (c1[3] - c0[3]) * frac,
    ]
}

/// Paint the flash text into `card`, which is already in buffer pixels.
///
/// The glyphs are rasterised by [`LinuxRenderer::draw_text`] through the same
/// renderer that owns the font stack, so the flash shares the notch's shaping,
/// hinting and HiDPI handling instead of keeping a second glyph loop. The
/// coverage mask it leaves behind is then tinted here, because the flash adds a
/// per-pixel gradient and a shine band that a single `draw_text` colour cannot
/// express.
fn paint_text(
    renderer: &mut LinuxRenderer,
    card: &mut Pixmap,
    cfg: &FlashConfig,
    state: &FlashFrameState,
    tp: &TextPart,
    center: (f32, f32),
    scale: f32,
) {
    let card_w = card.width();
    let card_h = card.height();
    let Some(mask) = Pixmap::new(card_w, card_h) else {
        return;
    };

    // Lend the renderer the card-sized mask while the glyph mask is drawn, then
    // hand the framebuffer back untouched. `begin_frame` is what sets the
    // renderer's scale, and it was already called for this frame with `scale`,
    // so glyphs here rasterise at the output's resolution.
    let framebuffer = std::mem::replace(renderer.pixmap_mut(), mask);
    renderer.clear([0.0, 0.0, 0.0, 0.0]);
    // `draw_text` takes the layout rect in logical pixels and scales it itself.
    let rect_left = center.0 / scale - tp.box_w * 0.5;
    let rect_top = center.1 / scale - tp.h * 0.5;
    let rect = Rect::new(rect_left, rect_top, rect_left + tp.box_w, rect_top + tp.h);
    renderer.draw_text(&tp.text, &tp.style, rect, [1.0, 1.0, 1.0, 1.0]);
    let mask = std::mem::replace(renderer.pixmap_mut(), framebuffer);

    let text_left = center.0 - tp.w * scale * 0.5;
    let text_w = (tp.w * scale).max(1.0);

    let use_gradient = cfg.gradient_text && cfg.text_colors.len() >= 2;
    let solid = cfg.color_for_turn(state.turn);

    // Shine parameters matching Windows `paint_shine`.
    let shine_u = ((state.elapsed - cfg.safe_anim_secs()) / cfg.safe_shine_secs()).clamp(0.0, 1.0);
    let band_w = (tp.w * 0.25).clamp(40.0, 300.0) * scale;
    let shine_cx = text_left - band_w + shine_u * (text_w + band_w * 2.0);
    let tilt = tp.h * scale * 0.4;
    let shine_sx = shine_cx - band_w * 0.5;
    let shine_sy = center.1 - tilt;
    let shine_dx = band_w;
    let shine_dy = 2.0 * tilt;
    let shine_len2 = (shine_dx * shine_dx + shine_dy * shine_dy).max(1.0);

    let stride = card_w as usize;
    let mask_data = mask.data();
    let card_data = card.data_mut();

    for py in 0..card_h as usize {
        for px in 0..card_w as usize {
            let pidx = (py * stride + px) * 4;
            let alpha = mask_data[pidx + 3];
            if alpha == 0 {
                continue;
            }
            let cov = alpha as f32 / 255.0;

            let (cr, cg, cb, ca) = if tp.colour_glyphs {
                // The mask holds the glyph's own colour premultiplied by its
                // coverage, so un-premultiply it instead of tinting.
                let scale_inv = 1.0 / cov;
                (
                    (mask_data[pidx] as f32 * scale_inv).round().min(255.0) as u8,
                    (mask_data[pidx + 1] as f32 * scale_inv).round().min(255.0) as u8,
                    (mask_data[pidx + 2] as f32 * scale_inv).round().min(255.0) as u8,
                    1.0,
                )
            } else {
                let color = if use_gradient {
                    sample_text_gradient(
                        &cfg.text_colors,
                        state.turn,
                        (px as f32 - text_left) / text_w,
                    )
                } else {
                    solid
                };
                (
                    (color[0].clamp(0.0, 1.0) * 255.0).round() as u8,
                    (color[1].clamp(0.0, 1.0) * 255.0).round() as u8,
                    (color[2].clamp(0.0, 1.0) * 255.0).round() as u8,
                    color[3].clamp(0.0, 1.0),
                )
            };

            let a = cov * ca;
            if a > 0.0 {
                blend_premul(&mut card_data[pidx..pidx + 4], cr, cg, cb, a);
            }

            if cfg.shine && cov > 0.0 {
                let s = ((px as f32 - shine_sx) * shine_dx + (py as f32 - shine_sy) * shine_dy)
                    / shine_len2;
                if s > 0.0 && s < 1.0 {
                    let band_alpha = (1.0 - (s - 0.5).abs() * 2.0).max(0.0);
                    let sa = 0.9 * band_alpha * cov;
                    if sa > 0.0 {
                        blend_premul(&mut card_data[pidx..pidx + 4], 255, 255, 255, sa);
                    }
                }
            }
        }
    }
}

/// On-demand Wayland `Layer::Overlay` surface for FlashScreen.
///
/// Created and mapped only while a flash is active; unmapped and destroyed as
/// soon as the flash finishes so idle CPU remains 0%.
pub struct FlashSurface {
    layer: Option<LayerSurface>,
    pool: Option<SlotPool>,
    /// Output the layer surface is bound to, as `ensure_mapped` was given it.
    output: Option<wl_output::WlOutput>,
    /// Configured size in logical pixels; the buffer is this times `scale`.
    width: u32,
    height: u32,
    /// Buffer scale currently applied to the surface; `0.0` means "not yet
    /// applied", so the first frame always sets it and sizes the buffer.
    scale: f32,
    configured: bool,
    frame_pending: bool,
    renderer: FlashRenderer,
    pending_state: Option<FlashFrameState>,
}

impl Default for FlashSurface {
    fn default() -> Self {
        Self::new()
    }
}

impl FlashSurface {
    pub fn new() -> Self {
        Self {
            layer: None,
            pool: None,
            output: None,
            width: 0,
            height: 0,
            scale: 0.0,
            configured: false,
            frame_pending: false,
            renderer: FlashRenderer::new(),
            pending_state: None,
        }
    }

    pub fn is_mapped(&self) -> bool {
        self.layer.is_some()
    }

    pub fn owns_surface(&self, surface: &wl_surface::WlSurface) -> bool {
        self.layer
            .as_ref()
            .is_some_and(|l| l.wl_surface() == surface)
    }

    pub fn owns_layer(&self, layer: &LayerSurface) -> bool {
        self.layer
            .as_ref()
            .is_some_and(|l| l.wl_surface() == layer.wl_surface())
    }

    pub fn ensure_mapped<D: OverlayDispatch>(
        &mut self,
        compositor: &CompositorState,
        layer_shell: &LayerShell,
        shm: &Shm,
        output: Option<&wl_output::WlOutput>,
        qh: &QueueHandle<D>,
    ) {
        if self.layer.is_some() {
            return;
        }

        let wl_surface = compositor.create_surface(qh);
        // Empty wl_region => 100% click-through.
        let region = compositor.wl_compositor().create_region(qh, ());
        wl_surface.set_input_region(Some(&region));
        region.destroy();

        let layer = layer_shell.create_layer_surface(
            qh,
            wl_surface,
            Layer::Overlay,
            Some("venu-flash"),
            output,
        );
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.set_size(0, 0);
        layer.commit();

        if self.pool.is_none() {
            if let Ok(pool) = SlotPool::new(1920 * 1080 * 4, shm) {
                self.pool = Some(pool);
            }
        }

        self.output = output.cloned();
        self.configured = false;
        self.frame_pending = false;
        // A fresh wl_surface starts at buffer scale 1; force the next frame to
        // re-apply the output's scale before it attaches a buffer.
        self.scale = 0.0;
        self.layer = Some(layer);
    }

    pub fn unmap(&mut self) {
        if let Some(layer) = self.layer.take() {
            layer.wl_surface().attach(None, 0, 0);
            layer.wl_surface().commit();
        }
        self.output = None;
        self.scale = 0.0;
        self.configured = false;
        self.frame_pending = false;
        self.pending_state = None;
    }

    pub fn set_pending_state(&mut self, state: FlashFrameState) {
        self.pending_state = Some(state);
    }

    pub fn on_configure<D: OverlayDispatch>(
        &mut self,
        configure: LayerSurfaceConfigure,
        cfg: &FlashConfig,
        qh: &QueueHandle<D>,
    ) {
        self.width = NonZeroU32::new(configure.new_size.0).map_or(1920, NonZeroU32::get);
        self.height = NonZeroU32::new(configure.new_size.1).map_or(1080, NonZeroU32::get);
        self.configured = true;
        if let Some(state) = self.pending_state {
            self.draw(cfg, &state, qh);
        }
    }

    pub fn on_frame_callback(&mut self) {
        self.frame_pending = false;
    }

    pub fn draw<D: OverlayDispatch>(
        &mut self,
        cfg: &FlashConfig,
        state: &FlashFrameState,
        qh: &QueueHandle<D>,
    ) {
        self.pending_state = Some(*state);
        if !self.configured || self.frame_pending || self.width == 0 || self.height == 0 {
            return;
        }
        let Some(layer) = self.layer.as_ref() else {
            return;
        };
        let Some(pool) = self.pool.as_mut() else {
            return;
        };

        // The output can change its scale factor while the flash is up, so the
        // scale is re-read per frame and pushed to the surface on change.
        let wl_surface = layer.wl_surface();
        let scale = render_scale(resolve_scale(self.output.as_ref(), wl_surface));
        if scale != self.scale {
            self.scale = scale;
            wl_surface.set_buffer_scale(buffer_scale(scale));
        }

        let buf_w = buffer_size(self.width, self.scale);
        let buf_h = buffer_size(self.height, self.scale);

        self.renderer
            .render(cfg, state, self.width, self.height, self.scale);

        let stride = buf_w as i32 * 4;
        let Ok((buffer, canvas)) =
            pool.create_buffer(buf_w as i32, buf_h as i32, stride, wl_shm::Format::Argb8888)
        else {
            return;
        };

        self.renderer.renderer().write_argb8888(canvas);

        layer
            .wl_surface()
            .damage_buffer(0, 0, buf_w as i32, buf_h as i32);

        self.frame_pending = true;
        layer
            .wl_surface()
            .frame(qh, FrameCallbackData(layer.wl_surface().clone()));

        if buffer.attach_to(layer.wl_surface()).is_ok() {
            layer.commit();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use venu_core::flash::FlashPhase;

    #[test]
    fn buffer_size_maps_logical_pixels_to_the_output_scale() {
        for (logical, scale, expected) in [
            (800u32, 1.0f32, 800u32),
            (800, 1.25, 1000),
            (800, 1.5, 1200),
            (800, 2.0, 1600),
            (36, 1.0, 36),
            (36, 2.0, 72),
            // Rounds to the nearest physical pixel instead of truncating.
            (3, 1.25, 4),
            // A logical size never produces a zero-sized buffer.
            (0, 2.0, 1),
        ] {
            assert_eq!(
                buffer_size(logical, scale),
                expected,
                "buffer_size({logical}, {scale})"
            );
        }
    }

    #[test]
    fn render_scale_accepts_valid_factors_and_sanitises_the_rest() {
        assert_eq!(render_scale(1.0), 1.0);
        assert_eq!(render_scale(1.25), 1.25);
        assert_eq!(render_scale(1.5), 1.5);
        assert_eq!(render_scale(2.0), 2.0);

        // Sub-1x, negative, zero, NaN and infinity all have to land on a scale
        // the overlays can actually allocate a sane buffer for.
        assert_eq!(render_scale(0.5), 1.0);
        assert_eq!(render_scale(0.0), 1.0);
        assert_eq!(render_scale(-2.0), 1.0);
        assert_eq!(render_scale(f32::NAN), 1.0);
        assert_eq!(render_scale(f32::INFINITY), 1.0);
        assert_eq!(render_scale(64.0), MAX_RENDER_SCALE);
    }

    #[test]
    fn buffer_scale_matches_the_allocated_buffer_ratio() {
        // `wl_surface.set_buffer_scale` is integral, so the value handed to the
        // compositor has to be the ratio `buffer_size` used.
        assert_eq!(buffer_scale(1.0), 1);
        assert_eq!(buffer_scale(1.25), 1);
        assert_eq!(buffer_scale(1.5), 2);
        assert_eq!(buffer_scale(2.0), 2);
        assert_eq!(buffer_scale(0.0), 1);
    }

    #[test]
    fn render_flash_frame_scaled_uses_a_bigger_buffer() {
        let cfg = FlashConfig {
            content: FlashContent::Text,
            texts: vec!["Stay focused!".to_string()],
            bg_kind: FlashBackground::Dark,
            bg_strength: 0.8,
            bg_padding: 40.0,
            shine: false,
            ..FlashConfig::default()
        };
        let state = FlashFrameState {
            elapsed: 1.5,
            turn: 0,
            phase: FlashPhase::Hold,
            anim_progress: 1.0,
        };

        let mut renderer = LinuxRenderer::new_hermetic();
        render_flash_frame_scaled(&mut renderer, &cfg, &state, 800, 450, 2.0);

        assert_eq!(renderer.pixmap().width(), 1600);
        assert_eq!(renderer.pixmap().height(), 900);

        let lit = renderer
            .pixmap()
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] > 0)
            .count();
        assert!(lit > 100, "expected scaled frame pixels, got {lit}");
    }

    fn lit_bounds(pixmap: &Pixmap) -> Option<(u32, u32, u32, u32)> {
        let w = pixmap.width();
        let h = pixmap.height();
        let mut bounds: Option<(u32, u32, u32, u32)> = None;
        for y in 0..h {
            for x in 0..w {
                let idx = ((y * w + x) * 4) as usize;
                if pixmap.data()[idx + 3] == 0 {
                    continue;
                }
                bounds = Some(match bounds {
                    None => (x, y, x, y),
                    Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
                });
            }
        }
        bounds
    }

    #[test]
    fn scaled_frame_keeps_the_logical_layout_and_only_grows_the_buffer() {
        let cfg = FlashConfig {
            content: FlashContent::Text,
            texts: vec!["Stay focused!".to_string()],
            bg_kind: FlashBackground::Dark,
            bg_strength: 0.8,
            bg_padding: 40.0,
            shine: false,
            ..FlashConfig::default()
        };
        let state = FlashFrameState {
            elapsed: 1.5,
            turn: 0,
            phase: FlashPhase::Hold,
            anim_progress: 1.0,
        };

        let mut one = LinuxRenderer::new_hermetic();
        render_flash_frame(&mut one, &cfg, &state, 800, 450);
        let mut two = LinuxRenderer::new_hermetic();
        render_flash_frame_scaled(&mut two, &cfg, &state, 800, 450, 2.0);

        let at_one = lit_bounds(one.pixmap()).expect("scale-1 frame is empty");
        let at_two = lit_bounds(two.pixmap()).expect("scale-2 frame is empty");

        // Same layout in logical pixels: every edge of the painted card must be
        // exactly twice as far from the origin at 2x, never twice the size it
        // should be or shifted off the card by a double scale.
        for (edge_1, edge_2) in [
            (at_one.0, at_two.0),
            (at_one.1, at_two.1),
            (at_one.2, at_two.2),
            (at_one.3, at_two.3),
        ] {
            assert!(
                (edge_2 as i64 - 2 * edge_1 as i64).abs() <= 4,
                "scale-2 edge {edge_2} should be about twice the scale-1 edge {edge_1}"
            );
        }
    }

    #[test]
    fn render_flash_frame_produces_non_empty_pixels_for_text_and_card() {
        let mut renderer = LinuxRenderer::new();
        let cfg = FlashConfig {
            content: FlashContent::Text,
            texts: vec!["Stay focused!".to_string()],
            bg_kind: FlashBackground::Dark,
            bg_strength: 0.8,
            bg_padding: 40.0,
            shine: false,
            ..FlashConfig::default()
        };
        let state = FlashFrameState {
            elapsed: 1.5,
            turn: 0,
            phase: FlashPhase::Hold,
            anim_progress: 1.0,
        };

        render_flash_frame(&mut renderer, &cfg, &state, 800, 450);

        let data = renderer.pixmap().data();
        let non_zero = data
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] > 0)
            .count();
        assert!(non_zero > 100, "expected rendered pixels, got {non_zero}");
        // Corner should remain transparent.
        assert_eq!(data[3], 0);
    }

    #[test]
    fn render_flash_frame_supports_image_and_both_layouts() {
        let dir = std::env::temp_dir().join("venu-flash-test-img");
        let _ = std::fs::create_dir_all(&dir);
        let img_path = dir.join("sample.png");
        let mut img = image::RgbaImage::new(64, 64);
        for px in img.pixels_mut() {
            *px = image::Rgba([255, 80, 40, 255]);
        }
        img.save(&img_path).expect("save sample png");

        let mut renderer = LinuxRenderer::new();
        for layout in FlashLayout::ALL {
            let cfg = FlashConfig {
                content: FlashContent::Both,
                layout,
                texts: vec!["Break time".to_string()],
                images: vec![img_path.to_string_lossy().into_owned()],
                bg_kind: FlashBackground::White,
                bg_strength: 0.7,
                ..FlashConfig::default()
            };
            let state = FlashFrameState {
                elapsed: 1.5,
                turn: 0,
                phase: FlashPhase::Hold,
                anim_progress: 1.0,
            };
            render_flash_frame(&mut renderer, &cfg, &state, 800, 450);
            let non_zero = renderer
                .pixmap()
                .data()
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|px| px[3] > 0)
                .count();
            assert!(non_zero > 100, "layout {layout:?} produced empty frame");
        }
    }
}
