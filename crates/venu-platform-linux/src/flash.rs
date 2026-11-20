//! Linux Wayland FlashScreen renderer, on-demand overlay surface, and
//! cross-process preview trigger.

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use cosmic_text::{Buffer, SwashContent};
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
use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, Paint, Pixmap, PixmapPaint, Stroke, Transform,
};
use wayland_client::{
    protocol::{wl_output, wl_shm, wl_surface},
    QueueHandle,
};

use venu_core::config::{FlashBackground, FlashConfig, FlashContent, FlashLayout};
use venu_core::flash::{draw_params, FlashFrameState};
use venu_core::notch::layout::Rect;
use venu_core::platform::{
    FontWeight, ImageData, ImageId, Renderer2D, TextAlign, TextStyle, TextVAlign,
};

use crate::renderer::{blend_premul, rounded_rect_path, LinuxRenderer};
use crate::window::LinuxAppLoop;

/// Corner radius of the FlashScreen background card.
pub const BG_RADIUS: f32 = 28.0;

/// Gap between the text and the image when a flash carries both.
pub const BLOCK_GAP: f32 = 32.0;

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

    pub fn render(&mut self, cfg: &FlashConfig, state: &FlashFrameState, width: u32, height: u32) {
        render_flash_frame_inner(
            &mut self.renderer,
            Some(&mut self.images),
            cfg,
            state,
            width,
            height,
        );
    }
}

/// Render a single FlashScreen frame into `renderer`'s framebuffer at
/// `(width, height)`. Suitable for both live rendering and offscreen tests.
pub fn render_flash_frame(
    renderer: &mut LinuxRenderer,
    cfg: &FlashConfig,
    state: &FlashFrameState,
    width: u32,
    height: u32,
) {
    render_flash_frame_inner(renderer, None, cfg, state, width, height);
}

struct TextPart {
    buffer: Buffer,
    box_w: f32,
    w: f32,
    h: f32,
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
) {
    renderer.begin_frame(width, height, 1.0);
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

    let card_w = (block_w + pad * 2.0).ceil().max(1.0) as u32;
    let card_h = (block_h + pad * 2.0).ceil().max(1.0) as u32;
    let Some(mut card) = Pixmap::new(card_w, card_h) else {
        renderer.end_frame();
        return;
    };

    let card_cx = card_w as f32 * 0.5;
    let card_cy = card_h as f32 * 0.5;

    paint_background(&mut card, cfg, card_w as f32, card_h as f32);

    if let Some(ip) = &image_part {
        let dst_x = card_cx + image_c.0 - ip.w * 0.5;
        let dst_y = card_cy + image_c.1 - ip.h * 0.5;
        let img_pixmap = match &ip.source {
            ImageSource::Cached(id) => renderer.get_image(*id),
            ImageSource::Transient(p) => Some(p),
        };
        if let Some(src) = img_pixmap {
            let sx = ip.w / src.width() as f32;
            let sy = ip.h / src.height() as f32;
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
            (card_cx + text_c.0, card_cy + text_c.1),
        );
    }

    let xform = Transform::from_translate(-card_cx, -card_cy)
        .post_scale(params.scale, params.scale)
        .post_translate(width as f32 * 0.5 + params.offset_x, height as f32 * 0.5);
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
    };

    let buffer = renderer.shape_text_buffer(text, &style, box_w);
    let mut max_line_w = 0.0f32;
    let mut line_count = 0usize;
    for run in buffer.layout_runs() {
        max_line_w = max_line_w.max(run.line_w);
        line_count += 1;
    }
    if line_count == 0 {
        return None;
    }
    let line_height = buffer.metrics().line_height;
    let h = (line_count as f32 * line_height).max(1.0);
    let w = max_line_w.max(1.0);

    Some(TextPart {
        buffer,
        box_w,
        w,
        h,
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

fn paint_background(card: &mut Pixmap, cfg: &FlashConfig, card_w: f32, card_h: f32) {
    let strength = cfg.bg_strength.clamp(0.0, 1.0);
    if strength <= 0.02 || cfg.bg_kind == FlashBackground::Transparent {
        return;
    }

    let rect = Rect::new(0.0, 0.0, card_w, card_h);
    let Some(path) = rounded_rect_path(rect, BG_RADIUS) else {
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
        let inset = Rect::new(0.5, 0.5, (card_w - 0.5).max(0.5), (card_h - 0.5).max(0.5));
        if let Some(stroke_path) = rounded_rect_path(inset, (BG_RADIUS - 0.5).max(0.0)) {
            let mut stroke_paint = Paint {
                anti_alias: true,
                ..Paint::default()
            };
            stroke_paint.set_color(
                Color::from_rgba(1.0, 1.0, 1.0, (strength * 0.25).clamp(0.0, 1.0))
                    .unwrap_or(Color::TRANSPARENT),
            );
            let stroke = Stroke {
                width: 1.0,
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

fn paint_text(
    renderer: &mut LinuxRenderer,
    card: &mut Pixmap,
    cfg: &FlashConfig,
    state: &FlashFrameState,
    tp: &TextPart,
    center: (f32, f32),
) {
    let origin_x = center.0 - tp.box_w * 0.5;
    let origin_y = center.1 - tp.h * 0.5;
    let text_left = center.0 - tp.w * 0.5;
    let fb_w = card.width() as i32;
    let fb_h = card.height() as i32;

    let use_gradient = cfg.gradient_text && cfg.text_colors.len() >= 2;
    let solid = cfg.color_for_turn(state.turn);

    // Shine parameters matching Windows `paint_shine`.
    let shine_u = ((state.elapsed - cfg.safe_anim_secs()) / cfg.safe_shine_secs()).clamp(0.0, 1.0);
    let band_w = (tp.w * 0.25).clamp(40.0, 300.0);
    let shine_cx = text_left - band_w + shine_u * (tp.w + band_w * 2.0);
    let tilt = tp.h * 0.4;
    let shine_sx = shine_cx - band_w * 0.5;
    let shine_sy = center.1 - tilt;
    let shine_dx = band_w;
    let shine_dy = 2.0 * tilt;
    let shine_len2 = (shine_dx * shine_dx + shine_dy * shine_dy).max(1.0);

    let (font_system, swash_cache) = renderer.font_system_and_cache();

    for run in tp.buffer.layout_runs() {
        for glyph in run.glyphs.iter() {
            let physical = glyph.physical((origin_x, origin_y), 1.0);
            let Some(image) = swash_cache.get_image(font_system, physical.cache_key) else {
                continue;
            };

            let gx = physical.x + image.placement.left;
            let gy = physical.y + run.line_y.round() as i32 - image.placement.top;
            let gw = image.placement.width as i32;
            let gh = image.placement.height as i32;

            for iy in 0..gh {
                let py = gy + iy;
                if py < 0 || py >= fb_h {
                    continue;
                }
                for ix in 0..gw {
                    let px = gx + ix;
                    if px < 0 || px >= fb_w {
                        continue;
                    }

                    let pidx = ((py as usize) * (fb_w as usize) + (px as usize)) * 4;
                    let gidx = (iy as usize) * (gw as usize) + (ix as usize);

                    let color = if use_gradient {
                        let t = (px as f32 - text_left) / tp.w.max(1.0);
                        sample_text_gradient(&cfg.text_colors, state.turn, t)
                    } else {
                        solid
                    };
                    let cr = (color[0].clamp(0.0, 1.0) * 255.0).round() as u8;
                    let cg = (color[1].clamp(0.0, 1.0) * 255.0).round() as u8;
                    let cb = (color[2].clamp(0.0, 1.0) * 255.0).round() as u8;
                    let ca = color[3].clamp(0.0, 1.0);

                    let cov = match image.content {
                        SwashContent::Mask => image.data[gidx] as f32 / 255.0,
                        SwashContent::SubpixelMask => {
                            let sidx = gidx * 3;
                            (image.data[sidx] as u16
                                + image.data[sidx + 1] as u16
                                + image.data[sidx + 2] as u16) as f32
                                / (3.0 * 255.0)
                        }
                        SwashContent::Color => {
                            let sidx = gidx * 4;
                            let sr = image.data[sidx];
                            let sg = image.data[sidx + 1];
                            let sb = image.data[sidx + 2];
                            let sa = (image.data[sidx + 3] as f32 / 255.0) * ca;
                            if sa > 0.0 {
                                blend_premul(&mut card.data_mut()[pidx..pidx + 4], sr, sg, sb, sa);
                            }
                            image.data[sidx + 3] as f32 / 255.0
                        }
                    };

                    if image.content != SwashContent::Color {
                        let a = cov * ca;
                        if a > 0.0 {
                            blend_premul(&mut card.data_mut()[pidx..pidx + 4], cr, cg, cb, a);
                        }
                    }

                    if cfg.shine && cov > 0.0 {
                        let s = ((px as f32 - shine_sx) * shine_dx
                            + (py as f32 - shine_sy) * shine_dy)
                            / shine_len2;
                        if s > 0.0 && s < 1.0 {
                            let band_alpha = (1.0 - (s - 0.5).abs() * 2.0).max(0.0);
                            let sa = 0.9 * band_alpha * cov;
                            if sa > 0.0 {
                                blend_premul(
                                    &mut card.data_mut()[pidx..pidx + 4],
                                    255,
                                    255,
                                    255,
                                    sa,
                                );
                            }
                        }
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
    width: u32,
    height: u32,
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
            width: 0,
            height: 0,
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

    pub fn ensure_mapped(
        &mut self,
        compositor: &CompositorState,
        layer_shell: &LayerShell,
        shm: &Shm,
        output: Option<&wl_output::WlOutput>,
        qh: &QueueHandle<LinuxAppLoop>,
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

        self.configured = false;
        self.frame_pending = false;
        self.layer = Some(layer);
    }

    pub fn unmap(&mut self) {
        if let Some(layer) = self.layer.take() {
            layer.wl_surface().attach(None, 0, 0);
            layer.wl_surface().commit();
        }
        self.configured = false;
        self.frame_pending = false;
        self.pending_state = None;
    }

    pub fn set_pending_state(&mut self, state: FlashFrameState) {
        self.pending_state = Some(state);
    }

    pub fn on_configure(
        &mut self,
        configure: LayerSurfaceConfigure,
        cfg: &FlashConfig,
        qh: &QueueHandle<LinuxAppLoop>,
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

    pub fn draw(
        &mut self,
        cfg: &FlashConfig,
        state: &FlashFrameState,
        qh: &QueueHandle<LinuxAppLoop>,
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

        self.renderer.render(cfg, state, self.width, self.height);

        let stride = self.width as i32 * 4;
        let Ok((buffer, canvas)) = pool.create_buffer(
            self.width as i32,
            self.height as i32,
            stride,
            wl_shm::Format::Argb8888,
        ) else {
            return;
        };

        self.renderer.renderer().write_argb8888(canvas);

        layer
            .wl_surface()
            .damage_buffer(0, 0, self.width as i32, self.height as i32);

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
