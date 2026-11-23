//! A live, miniature notch on the Border effects tab, playing the chosen
//! effect with [`venu_core::notch::paint::Painter`] +
//! [`crate::renderer::LinuxRenderer`], so what you pick is 100% identical to
//! the real notch.
//!
//! It only animates while the tab is on screen: egui asks for frames for as
//! long as it is drawn, and stops the moment it is not.

use std::cell::RefCell;

use eframe::egui::{
    self, Color32, ColorImage, Mesh, Pos2, Rect, Sense, Shape, TextureHandle, Vec2,
};

use venu_core::config::{AppConfig, BorderEffect, BorderEffectConfig, ShapeConfig, SlideKind};
use venu_core::notch::geom::NotchShape;
use venu_core::notch::paint::{PaintArgs, PaintInputs, Painter, Scene};
use venu_core::notch::state::NotchState;

use crate::renderer::LinuxRenderer;

use super::theme;

/// Pause between runs of a periodic effect in the preview. The real
/// interval is usually far longer; nobody wants to wait thirty seconds to see
/// what they picked.
const PREVIEW_GAP_SECS: f64 = 0.9;

struct EffectPreviewCache {
    painter: Painter,
    renderer: LinuxRenderer,
    texture: Option<TextureHandle>,
}

impl EffectPreviewCache {
    fn new() -> Self {
        Self {
            painter: Painter::new(),
            renderer: LinuxRenderer::new(),
            texture: None,
        }
    }
}

thread_local! {
    static CACHE: RefCell<EffectPreviewCache> = RefCell::new(EffectPreviewCache::new());
}

/// Draw the preview. `open` previews the expanded panel rather than the pill;
/// `accent` is the notch's own accent and `look` its silhouette settings.
pub fn show(
    ui: &mut egui::Ui,
    fx: &BorderEffectConfig,
    open: bool,
    accent: [f32; 4],
    look: &ShapeConfig,
) {
    let height = 150.0;
    let (frame, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    let egui_painter = ui.painter_at(frame);

    // A soft "desktop" behind it, so the notch reads as sitting on a screen.
    let mut sky = Mesh::default();
    let top = Color32::from_rgb(38, 44, 74);
    let bottom = Color32::from_rgb(18, 20, 34);
    sky.colored_vertex(frame.left_top(), top);
    sky.colored_vertex(frame.right_top(), top);
    sky.colored_vertex(frame.right_bottom(), bottom);
    sky.colored_vertex(frame.left_bottom(), bottom);
    sky.add_triangle(0, 1, 2);
    sky.add_triangle(0, 2, 3);
    egui_painter.add(Shape::mesh(sky));

    let cx = frame.width() * 0.5;
    let (w, h) = if open { (300.0, 104.0) } else { (190.0, 36.0) };
    let shape = NotchShape {
        left: cx - w * 0.5,
        top: 0.0,
        right: cx + w * 0.5,
        bottom: h,
        radius_top: 0.0,
        radius_bottom: if open {
            look.radius_at(h, 1.0) * 0.8
        } else {
            look.radius_at(h, 0.0)
        },
        flare: if open {
            look.shoulder_at(1.0) * 0.8
        } else {
            look.shoulder_at(0.0)
        },
    };

    let shown = fx.scope.visibility(if open { 1.0 } else { 0.0 });
    let active = fx.effect != BorderEffect::Off && shown > 0.0;

    let progress = if active {
        let time = ui.input(|i| i.time);
        let duration = fx.duration_secs.max(0.1) as f64;
        let p = if fx.continuous {
            Some((time % duration / duration) as f32)
        } else {
            let t = time % (duration + PREVIEW_GAP_SECS);
            (t <= duration).then(|| (t / duration) as f32)
        };
        ui.ctx().request_repaint();
        p
    } else {
        None
    };

    let mut cfg = AppConfig::default();
    cfg.notch.accent = accent;
    cfg.notch.shape = *look;
    cfg.notch.border_effect = fx.clone();
    cfg.notch.collapsed_width = w as u32;
    cfg.notch.collapsed_height = h as u32;

    let mut state = NotchState::new(&cfg);
    if let Some(idx) = cfg.notch.slides.iter().position(|&s| s == SlideKind::Clock) {
        state.active = idx;
        state.carousel.value = idx as f32;
        state.carousel.velocity = 0.0;
    }
    state.expand.value = if open { 1.0 } else { 0.0 };
    state.expand.velocity = 0.0;
    state.effect_time = progress.map(|p| p * fx.duration_secs.max(0.1));

    let scale = ui.ctx().pixels_per_point().max(1.0);
    let win_w = (frame.width() * scale).round().max(1.0) as u32;
    let win_h = (frame.height() * scale).round().max(1.0) as u32;
    let scene = Scene::default();
    let inputs = PaintInputs::default();

    let tex_id = CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        let EffectPreviewCache {
            painter, renderer, ..
        } = &mut *cache;
        painter.paint(
            renderer,
            PaintArgs {
                width: win_w,
                height: win_h,
                scale,
                cfg: &cfg,
                state: &state,
                shape,
                scene: &scene,
                inputs: &inputs,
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
                    "effect_live_preview",
                    image,
                    egui::TextureOptions::LINEAR,
                ));
            }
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

    if !active {
        let note = if fx.effect == BorderEffect::Off {
            "Pick an effect to see it here"
        } else if open {
            "This effect only plays on the pill"
        } else {
            "This effect only plays on the open panel"
        };
        egui_painter.text(
            Pos2::new(frame.center().x, frame.bottom() - 16.0),
            egui::Align2::CENTER_CENTER,
            note,
            egui::FontId::proportional(11.0),
            theme::text_tertiary(),
        );
    }
}
