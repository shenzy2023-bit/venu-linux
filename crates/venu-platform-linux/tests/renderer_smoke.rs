use std::path::PathBuf;

use venu_core::notch::geom::NotchShape;
use venu_core::notch::layout::Rect;
use venu_core::platform::{
    Brush, FontWeight, ImageData, ImageId, Point, Renderer2D, StrokeStyle, TextAlign, TextStyle,
    TextVAlign,
};
use venu_platform_linux::renderer::LinuxRenderer;

fn pixel_at(renderer: &LinuxRenderer, x: u32, y: u32) -> [u8; 4] {
    let w = renderer.pixmap().width();
    let idx = ((y * w + x) * 4) as usize;
    let data = renderer.pixmap().data();
    [data[idx], data[idx + 1], data[idx + 2], data[idx + 3]]
}

fn smoke_png_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("docs/port/spikes/phase2-renderer-smoke.png")
}

#[test]
fn smoke_render_notch_and_save_png() {
    let mut r = LinuxRenderer::new();
    r.begin_frame(640, 180, 1.0);
    r.clear([0.08, 0.09, 0.12, 1.0]);

    let shape = NotchShape {
        left: 120.0,
        top: 0.0,
        right: 520.0,
        bottom: 112.0,
        radius_top: 14.0,
        radius_bottom: 22.0,
        flare: 14.0,
    };
    let notch_path = shape.to_path_cmds();

    // Fill notch silhouette.
    r.fill_path(&notch_path, &Brush::Solid([0.03, 0.03, 0.04, 1.0]));

    // Linear gradient border stroke around the notch.
    let border_brush = Brush::LinearGradient {
        start: Point::new(120.0, 0.0),
        end: Point::new(520.0, 112.0),
        stops: vec![
            (0.0, [0.95, 0.45, 0.25, 0.9]),
            (0.5, [0.95, 0.80, 0.35, 0.9]),
            (1.0, [0.35, 0.70, 0.98, 0.9]),
        ],
    };
    r.stroke_path(&notch_path, StrokeStyle::rounded(2.0), &border_brush);

    // Upload a 32x32 coral test image and draw it with rounded corners.
    let mut img_rgba = Vec::with_capacity(32 * 32 * 4);
    for y in 0..32u32 {
        for x in 0..32u32 {
            img_rgba.push(235);
            img_rgba.push((90 + x * 3) as u8);
            img_rgba.push((60 + y * 3) as u8);
            img_rgba.push(255);
        }
    }
    let img_id = ImageId(1);
    r.upload_image(
        img_id,
        &ImageData {
            width: 32,
            height: 32,
            rgba: img_rgba,
        },
    );
    r.draw_image(img_id, Rect::new(144.0, 24.0, 192.0, 72.0), 10.0, 1.0);

    // Rounded rect pill & small status dot.
    r.fill_rounded_rect(
        Rect::new(208.0, 62.0, 340.0, 86.0),
        12.0,
        &Brush::Solid([1.0, 1.0, 1.0, 0.08]),
    );
    r.stroke_rounded_rect(
        Rect::new(208.0, 62.0, 340.0, 86.0),
        12.0,
        StrokeStyle::new(1.0),
        &Brush::Solid([1.0, 1.0, 1.0, 0.18]),
    );
    r.fill_ellipse(
        222.0,
        74.0,
        4.0,
        4.0,
        &Brush::Solid([0.30, 0.88, 0.50, 1.0]),
    );

    // Clipped text with ellipsis.
    let text_rect = Rect::new(208.0, 24.0, 496.0, 52.0);
    r.push_clip_rect(text_rect);
    let style = TextStyle {
        family: None,
        size: 16.0,
        weight: FontWeight::SemiBold,
        italic: false,
        ellipsis: true,
        align: TextAlign::Left,
        valign: TextVAlign::Center,
        wrap: false,
        tracking: 0.0,
    };
    r.draw_text(
        "Venu Linux Renderer — Plus Jakarta Sans with ellipsis truncation check",
        &style,
        text_rect,
        [0.96, 0.96, 0.97, 1.0],
    );
    r.pop_clip_rect();

    r.end_frame();

    // Verify ARGB8888 export length.
    let argb = r.pixels_argb8888();
    assert_eq!(argb.len(), 640 * 180 * 4);

    // Corner outside notch should remain background slate.
    let corner = pixel_at(&r, 10, 10);
    assert!(corner[0] >= 18 && corner[0] <= 24, "corner={corner:?}");
    assert!(corner[2] >= 28 && corner[2] <= 34, "corner={corner:?}");

    // Center of notch (below text/pill) should be near-black notch fill.
    let center = pixel_at(&r, 380, 96);
    assert!(
        center[0] <= 12 && center[1] <= 12 && center[2] <= 14,
        "center={center:?}"
    );

    // Center of uploaded image should be bright coral.
    let img_px = pixel_at(&r, 168, 48);
    assert!(img_px[0] > 200, "img_px={img_px:?}");

    // Clipped text region must contain non-background/non-notch bright glyph pixels.
    let mut bright_glyph_pixels = 0usize;
    for y in 24..52 {
        for x in 208..496 {
            let p = pixel_at(&r, x, y);
            if p[0] > 120 && p[1] > 120 && p[2] > 120 {
                bright_glyph_pixels += 1;
            }
        }
    }
    assert!(
        bright_glyph_pixels > 50,
        "expected rendered text pixels, found {bright_glyph_pixels}"
    );

    let out_path = smoke_png_path();
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent).expect("create spikes dir");
    }
    r.save_png(&out_path).expect("save smoke png");
    let meta = std::fs::metadata(&out_path).expect("smoke png exists");
    assert!(meta.len() > 100, "smoke png should be non-empty");
}

#[test]
fn clip_rect_restricts_drawing() {
    let mut r = LinuxRenderer::new();
    r.begin_frame(100, 100, 1.0);
    r.clear([0.0, 0.0, 0.0, 1.0]);

    r.push_clip_rect(Rect::new(20.0, 20.0, 50.0, 50.0));
    r.fill_rect(
        Rect::new(0.0, 0.0, 100.0, 100.0),
        &Brush::Solid([1.0, 0.0, 0.0, 1.0]),
    );
    r.pop_clip_rect();
    r.end_frame();

    assert_eq!(pixel_at(&r, 35, 35), [255, 0, 0, 255]);
    assert_eq!(pixel_at(&r, 10, 10), [0, 0, 0, 255]);
    assert_eq!(pixel_at(&r, 80, 80), [0, 0, 0, 255]);
}

#[test]
fn opacity_layer_modulates_overlapping_shapes() {
    let mut r = LinuxRenderer::new();
    r.begin_frame(64, 64, 1.0);
    r.clear([0.0, 0.0, 0.0, 1.0]);

    r.push_opacity(0.5);
    r.fill_rect(
        Rect::new(0.0, 0.0, 64.0, 64.0),
        &Brush::Solid([1.0, 0.0, 0.0, 1.0]),
    );
    r.fill_rect(
        Rect::new(0.0, 0.0, 64.0, 64.0),
        &Brush::Solid([0.0, 1.0, 0.0, 1.0]),
    );
    r.pop_opacity();
    r.end_frame();

    let px = pixel_at(&r, 32, 32);
    // Group opacity 0.5 over opaque black -> green ~128, red ~0.
    assert_eq!(px[0], 0);
    assert!((125..=130).contains(&px[1]), "px={px:?}");
}

#[test]
fn transform_translates_and_resets() {
    let mut r = LinuxRenderer::new();
    r.begin_frame(100, 100, 1.0);
    r.clear([0.0, 0.0, 0.0, 1.0]);

    r.set_transform([1.0, 0.0, 0.0, 1.0, 40.0, 20.0]);
    r.fill_rect(
        Rect::new(0.0, 0.0, 20.0, 20.0),
        &Brush::Solid([0.0, 0.0, 1.0, 1.0]),
    );
    r.reset_transform();
    r.fill_rect(
        Rect::new(0.0, 0.0, 10.0, 10.0),
        &Brush::Solid([1.0, 1.0, 0.0, 1.0]),
    );
    r.end_frame();

    assert_eq!(pixel_at(&r, 50, 30), [0, 0, 255, 255]);
    assert_eq!(pixel_at(&r, 5, 5), [255, 255, 0, 255]);
    assert_eq!(pixel_at(&r, 15, 15), [0, 0, 0, 255]);
}

#[test]
fn radial_gradient_and_line_draw() {
    let mut r = LinuxRenderer::new();
    r.begin_frame(100, 100, 1.0);
    r.clear([0.0, 0.0, 0.0, 1.0]);

    r.fill_ellipse(
        50.0,
        50.0,
        30.0,
        30.0,
        &Brush::RadialGradient {
            center: Point::new(50.0, 50.0),
            radius: 30.0,
            stops: vec![(0.0, [1.0, 1.0, 1.0, 1.0]), (1.0, [0.0, 0.0, 1.0, 1.0])],
        },
    );
    r.draw_line(
        Point::new(0.0, 10.0),
        Point::new(99.0, 10.0),
        StrokeStyle::rounded(2.0),
        &Brush::Solid([0.0, 1.0, 0.0, 1.0]),
    );
    r.end_frame();

    let center = pixel_at(&r, 50, 50);
    assert!(center[0] > 240 && center[1] > 240 && center[2] > 240);
    let line_px = pixel_at(&r, 50, 10);
    assert!(line_px[1] > 200);
}

#[test]
fn measure_text_and_evict_image() {
    let mut r = LinuxRenderer::new();
    r.begin_frame(200, 80, 1.0);
    r.clear([0.0, 0.0, 0.0, 1.0]);

    let style = TextStyle {
        size: 14.0,
        ellipsis: true,
        ..Default::default()
    };
    let size = r.measure_text("Hello Venu नमस्ते", &style, 400.0);
    assert!(size.width > 20.0 && size.height > 10.0, "size={size:?}");

    let id = ImageId(42);
    r.upload_image(
        id,
        &ImageData {
            width: 2,
            height: 2,
            rgba: vec![255; 16],
        },
    );
    r.evict_image(id);
    r.draw_image(id, Rect::new(0.0, 0.0, 20.0, 20.0), 0.0, 1.0);
    r.end_frame();

    assert_eq!(pixel_at(&r, 10, 10), [0, 0, 0, 255]);
}

#[test]
fn hidpi_scales_1_25_1_5_2_0_render_unclipped_notch() {
    use venu_core::config::{AppConfig, SlideKind};
    use venu_core::notch::paint::{PaintArgs, PaintInputs, Painter};
    use venu_core::notch::scene;
    use venu_core::notch::state::NotchState;

    let mut cfg = AppConfig::default();
    cfg.notch.set_deck(vec![SlideKind::Controls], |_| true);
    let state = NotchState::new(&cfg);
    let shape = scene::current_shape(&cfg, &state, 640.0);
    let scene = scene::build_scene(&cfg, &state, &shape);
    let inputs = PaintInputs::default();
    let mut counts = Vec::new();

    for scale in [1.0_f32, 1.25, 1.5, 2.0] {
        let phys_w = (640.0 * scale).round() as u32;
        let phys_h = (240.0 * scale).round() as u32;
        let mut renderer = LinuxRenderer::new();
        Painter::new().paint(
            &mut renderer,
            PaintArgs {
                width: phys_w,
                height: phys_h,
                scale,
                cfg: &cfg,
                state: &state,
                shape,
                scene: &scene,
                inputs: &inputs,
            },
        );
        assert_eq!(
            (renderer.pixmap().width(), renderer.pixmap().height()),
            (phys_w, phys_h)
        );
        let center = pixel_at(
            &renderer,
            (320.0 * scale).round() as u32,
            (20.0 * scale).round() as u32,
        );
        assert!(
            center[3] > 200 && center[0] < 40 && center[1] < 40 && center[2] < 40,
            "scale={scale}, center={center:?}"
        );
        let outside = pixel_at(
            &renderer,
            (10.0 * scale).round() as u32,
            (10.0 * scale).round() as u32,
        );
        assert_eq!(outside, [0, 0, 0, 0], "scale={scale}, outside={outside:?}");
        let count = renderer
            .pixmap()
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] > 0)
            .count();
        counts.push((scale, count));
    }

    let count_1x = counts[0].1;
    let count_2x = counts[3].1;
    assert!(count_2x > count_1x * 3, "1x={count_1x}, 2x={count_2x}");
    let ratio = count_2x as f32 / count_1x as f32;
    assert!((3.5..=4.5).contains(&ratio), "pixel ratio={ratio}");
}
