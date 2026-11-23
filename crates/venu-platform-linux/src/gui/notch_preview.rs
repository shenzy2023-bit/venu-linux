//! A live miniature of the notch for the Shape and Layout tabs.
//!
//! Rendered directly with [`venu_core::notch::paint::Painter`] and
//! [`crate::renderer::LinuxRenderer`] into a premultiplied RGBA8 framebuffer
//! and uploaded to an `egui::TextureHandle`, so what the sliders show is
//! 100% identical to the real notch.

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use eframe::egui::{
    self, Color32, ColorImage, Mesh, Pos2, Rect, Sense, Shape, TextureHandle, Vec2,
};

use venu_core::config::{AppConfig, SlideKind};
use venu_core::notch::geom::NotchShape;
use venu_core::notch::layout::{self, PodKind};
use venu_core::notch::paint::{PaintArgs, PaintInputs, Painter, PodDraw, Scene, SegmentDraw};
use venu_core::notch::state::NotchState;

use crate::renderer::LinuxRenderer;

/// Which state of the notch to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    /// The resting pill.
    Pill,
    /// The open panel (a scaled-down stand-in).
    Panel,
}

/// What to draw inside the pill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Content {
    /// A plain face, for judging the silhouette.
    Plain,
    /// Split segments and satellite pods as configured on the Layout tab.
    Layout,
}

const HEIGHT: f32 = 156.0;
const SIDE_MARGIN: f32 = 18.0;

struct PreviewCache {
    painter: Painter,
    renderer: LinuxRenderer,
    texture: Option<TextureHandle>,
    last_key: u64,
    last_size: [u32; 2],
}

impl PreviewCache {
    fn new() -> Self {
        Self {
            painter: Painter::new(),
            renderer: LinuxRenderer::new(),
            texture: None,
            last_key: 0,
            last_size: [0, 0],
        }
    }
}

thread_local! {
    static CACHE: RefCell<PreviewCache> = RefCell::new(PreviewCache::new());
}

fn config_preview_key(
    cfg: &AppConfig,
    mode: Mode,
    content: Content,
    w: u32,
    h: u32,
    scale: f32,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    mode.hash(&mut hasher);
    content.hash(&mut hasher);
    w.hash(&mut hasher);
    h.hash(&mut hasher);
    scale.to_bits().hash(&mut hasher);
    if let Ok(json) = serde_json::to_string(cfg) {
        json.hash(&mut hasher);
    }
    hasher.finish()
}

/// Draw the preview across the available width.
pub fn show(ui: &mut egui::Ui, cfg: &AppConfig, mode: Mode, content: Content) {
    let (frame, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), HEIGHT), Sense::hover());
    let egui_painter = ui.painter_at(frame);
    paint_desktop(&egui_painter, frame);

    let scale = ui.ctx().pixels_per_point().max(1.0);
    let win_w = (frame.width() * scale).round().max(1.0) as u32;
    let win_h = (frame.height() * scale).round().max(1.0) as u32;
    let key = config_preview_key(cfg, mode, content, win_w, win_h, scale);

    let tex_id = CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if cache.last_key != key || cache.last_size != [win_w, win_h] || cache.texture.is_none() {
            render_preview_frame(
                &mut cache,
                cfg,
                PreviewFrame {
                    mode,
                    content,
                    logical_size: frame.size(),
                    win_w,
                    win_h,
                    scale,
                },
            );
            let pixmap = cache.renderer.pixmap();
            let image = ColorImage::from_rgba_premultiplied(
                [pixmap.width() as usize, pixmap.height() as usize],
                pixmap.data(),
            );
            match &mut cache.texture {
                Some(tex) => tex.set(image, egui::TextureOptions::LINEAR),
                None => {
                    cache.texture = Some(ui.ctx().load_texture(
                        "notch_live_preview",
                        image,
                        egui::TextureOptions::LINEAR,
                    ));
                }
            }
            cache.last_key = key;
            cache.last_size = [win_w, win_h];
        }
        cache.texture.as_ref().map(|t| t.id())
    });

    if let Some(id) = tex_id {
        egui_painter.image(
            id,
            frame,
            Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    }
}

/// Which preview to draw, at the size it has to fill.
struct PreviewFrame {
    mode: Mode,
    content: Content,
    /// The logical size the notch is laid out against, before scaling.
    logical_size: Vec2,
    win_w: u32,
    win_h: u32,
    scale: f32,
}

fn render_preview_frame(cache: &mut PreviewCache, cfg: &AppConfig, frame: PreviewFrame) {
    let PreviewFrame {
        mode,
        content,
        logical_size,
        win_w,
        win_h,
        scale,
    } = frame;
    let look = &cfg.notch.shape;
    let floating = cfg.notch.offset_y > 0;
    let top = if floating { 12.0 } else { 0.0 };
    let cx = logical_size.x * 0.5;

    let mut preview_cfg = cfg.clone();
    // Keep border effects off in the static silhouette/layout preview.
    preview_cfg.notch.border_effect.effect = venu_core::config::BorderEffect::Off;

    let mut state = NotchState::new(&preview_cfg);
    // Use Clock as a clean, representative face when in Plain mode.
    if content == Content::Plain {
        if let Some(idx) = preview_cfg
            .notch
            .slides
            .iter()
            .position(|&s| s == SlideKind::Clock)
        {
            state.active = idx;
            state.carousel.value = idx as f32;
            state.carousel.velocity = 0.0;
        }
    }

    if mode == Mode::Panel {
        state.expand.value = 1.0;
        state.expand.velocity = 0.0;
        let (w, h) = (300.0, 104.0);
        let pill_h = cfg.notch.collapsed_height as f32;
        let shape = slab(
            cx - w * 0.5,
            top,
            w,
            h,
            look.radius_at(pill_h, 1.0) * 0.8,
            look.shoulder_at(1.0) * 0.8,
            floating,
        );
        let scene = Scene::default();
        let inputs = PaintInputs::default();
        let PreviewCache {
            painter, renderer, ..
        } = cache;
        painter.paint(
            renderer,
            PaintArgs {
                width: win_w,
                height: win_h,
                scale,
                cfg: &preview_cfg,
                state: &state,
                shape,
                scene: &scene,
                inputs: &inputs,
            },
        );
        return;
    }

    // -- the pill, with whatever the layout puts beside and around it -------
    state.expand.value = 0.0;
    state.expand.velocity = 0.0;
    let h = (cfg.notch.collapsed_height as f32).clamp(24.0, 52.0);
    let center_w = (cfg.notch.collapsed_width as f32).clamp(110.0, 240.0);
    let (left_kind, right_kind) = if content == Content::Layout {
        let [l, r] = layout::split_targets(&cfg.notch.split, None);
        (l, r)
    } else {
        (None, None)
    };
    let text_width = cache
        .painter
        .marquee_text_width(&mut cache.renderer, &preview_cfg);
    let segment_width = |kind: SlideKind| match kind {
        SlideKind::Marquee => layout::text_segment_width(text_width),
        other => layout::segment_width(other),
    };
    let left_w = left_kind.map(segment_width).unwrap_or(0.0);
    let right_w = right_kind.map(segment_width).unwrap_or(0.0);

    let shoulder = if floating { 0.0 } else { look.shoulder_at(0.0) };
    let pod_shoulder = if floating {
        0.0
    } else {
        layout::pod_shoulder(shoulder)
    };
    let pods: Vec<(usize, PodKind)> = if content == Content::Layout && cfg.notch.pods.enabled {
        [PodKind::Agent, PodKind::Timer]
            .into_iter()
            .take(cfg.notch.pods.limit())
            .enumerate()
            .collect()
    } else {
        Vec::new()
    };
    let pod_reach: f32 = pods
        .iter()
        .map(|(_, k)| k.width() + layout::POD_GAP + shoulder + pod_shoulder * 2.0)
        .fold(0.0, f32::max);

    let natural = left_w + center_w + right_w + 2.0 * (shoulder + pod_reach);
    let fit_scale = ((logical_size.x - SIDE_MARGIN * 2.0) / natural).min(1.0);
    let s = |v: f32| v * fit_scale;

    let w = s(left_w + center_w + right_w);
    let radius = look.radius_at(h, 0.0);
    let main = slab(cx - w * 0.5, top, w, h, radius, shoulder, floating);

    let mut scene = Scene::default();
    if let Some(lk) = left_kind {
        scene.segments[0] = Some(SegmentDraw {
            kind: lk,
            left: main.left,
            right: main.left + s(left_w),
            alpha: 1.0,
        });
    }
    if let Some(rk) = right_kind {
        scene.segments[1] = Some(SegmentDraw {
            kind: rk,
            left: main.right - s(right_w),
            right: main.right,
            alpha: 1.0,
        });
    }
    for (index, kind) in pods {
        if index < 2 {
            let (l, r) = layout::pod_span(
                index,
                1.0,
                main.left,
                main.right,
                main.flare,
                s(kind.width()),
                pod_shoulder,
            );
            scene.pods[index] = Some(PodDraw {
                kind,
                shape: slab(l, top, r - l, h, radius, pod_shoulder, floating),
                alpha: 1.0,
            });
        }
    }

    let inputs = PaintInputs::default();
    let PreviewCache {
        painter, renderer, ..
    } = cache;
    painter.paint(
        renderer,
        PaintArgs {
            width: win_w,
            height: win_h,
            scale,
            cfg: &preview_cfg,
            state: &state,
            shape: main,
            scene: &scene,
            inputs: &inputs,
        },
    );
}

fn slab(
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    radius: f32,
    shoulder: f32,
    floating: bool,
) -> NotchShape {
    NotchShape {
        left,
        top,
        right: left + width,
        bottom: top + height,
        radius_top: if floating { radius } else { 0.0 },
        radius_bottom: radius,
        flare: if floating { 0.0 } else { shoulder },
    }
}

/// A soft "desktop" behind the notch, so it reads as sitting on a screen.
fn paint_desktop(painter: &egui::Painter, frame: Rect) {
    let mut sky = Mesh::default();
    let top = Color32::from_rgb(38, 44, 74);
    let bottom = Color32::from_rgb(18, 20, 34);
    sky.colored_vertex(frame.left_top(), top);
    sky.colored_vertex(frame.right_top(), top);
    sky.colored_vertex(frame.right_bottom(), bottom);
    sky.colored_vertex(frame.left_bottom(), bottom);
    sky.add_triangle(0, 1, 2);
    sky.add_triangle(0, 2, 3);
    painter.add(Shape::mesh(sky));
}
