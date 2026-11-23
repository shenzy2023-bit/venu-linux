use std::path::PathBuf;
use std::sync::Mutex;

use venu_core::config::{AppConfig, BorderEffect, EffectScope, SlideKind};
use venu_core::i18n::Language;
use venu_core::notch::geom::NotchShape;
use venu_core::notch::layout::Rect;
use venu_core::notch::menu::{glyph as menu_glyph, Half, MenuCommand, MenuRow, MenuView};
use venu_core::notch::notify::{self, NotificationLevel, ProviderUsage, RateWindow, UsageStore};
use venu_core::notch::paint::{
    Clock, PaintArgs, PaintInputs, Painter, Scene, SegmentDraw, StatsView, ToggleStates,
};
use venu_core::notch::state::NotchState;
use venu_core::platform::{ImageData, MediaSnapshot};
use venu_platform_linux::renderer::LinuxRenderer;

/// The bundled face the hermetic renderer ships. Golden renders must resolve
/// the same glyphs on every machine, so no golden config asks for a host font.
const GOLDEN_FAMILY: &str = "Plus Jakarta Sans";

/// A config whose every text field points at the bundled face.
fn golden_config() -> AppConfig {
    let mut cfg = AppConfig::default();
    cfg.notch.font_family = GOLDEN_FAMILY.to_string();
    cfg.font.family = GOLDEN_FAMILY.to_string();
    cfg.flash.font.family = GOLDEN_FAMILY.to_string();
    cfg
}

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("docs/port/spikes/golden")
}

fn pixel_at(renderer: &LinuxRenderer, x: u32, y: u32) -> [u8; 4] {
    let w = renderer.pixmap().width();
    let idx = ((y * w + x) * 4) as usize;
    let data = renderer.pixmap().data();
    [data[idx], data[idx + 1], data[idx + 2], data[idx + 3]]
}

fn collapsed_shape(win_w: f32) -> NotchShape {
    let cx = win_w * 0.5;
    NotchShape {
        left: cx - 108.0,
        top: 0.0,
        right: cx + 108.0,
        bottom: 34.0,
        radius_top: 0.0,
        radius_bottom: 16.0,
        flare: 12.0,
    }
}

fn expanded_shape(win_w: f32) -> NotchShape {
    let cx = win_w * 0.5;
    NotchShape {
        left: cx - 260.0,
        top: 0.0,
        right: cx + 260.0,
        bottom: 240.0,
        radius_top: 0.0,
        radius_bottom: 24.0,
        flare: 14.0,
    }
}

fn fixed_test_clock() -> Clock {
    Clock {
        hour24: 14,
        minute: 30,
        second: 0,
        day: 20,
        month: 11,
        weekday: 5,
    }
}

fn verify_or_update_golden(renderer: &LinuxRenderer, filename: &str) {
    let dir = golden_dir();
    let path = dir.join(filename);
    if std::env::var("UPDATE_GOLDEN").as_deref() == Ok("1") {
        std::fs::create_dir_all(&dir).expect("create golden directory");
        renderer.pixmap().save_png(&path).expect("save golden png");
        let meta = std::fs::metadata(&path).expect("golden png metadata");
        assert!(meta.len() > 0, "{filename}: saved PNG is empty");
        return;
    }

    let expected = tiny_skia::Pixmap::load_png(&path).unwrap_or_else(|e| {
        panic!(
            "{filename}: failed to load committed golden PNG at {} ({e}); \
             run UPDATE_GOLDEN=1 cargo test -p venu-platform-linux --test golden_renders --offline",
            path.display()
        )
    });
    let actual = renderer.pixmap();
    assert_eq!(
        (actual.width(), actual.height()),
        (expected.width(), expected.height()),
        "{filename}: rendered dimensions differ from golden PNG"
    );

    let mut diff_count = 0usize;
    let mut first_diff: Option<(u32, u32, [u8; 4], [u8; 4])> = None;
    let w = actual.width();
    for (idx, (a, b)) in actual
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .zip(expected.data().as_chunks::<4>().0.iter())
        .enumerate()
    {
        if a != b {
            diff_count += 1;
            if first_diff.is_none() {
                let px = idx as u32;
                first_diff = Some((
                    px % w,
                    px / w,
                    [a[0], a[1], a[2], a[3]],
                    [b[0], b[1], b[2], b[3]],
                ));
            }
        }
    }
    assert_eq!(
        diff_count, 0,
        "{filename}: rendered output differs from committed golden PNG at {diff_count} pixels \
         (first at {:?}); set UPDATE_GOLDEN=1 only when updating goldens intentionally",
        first_diff
    );
}

fn save_and_assert_golden(
    renderer: &LinuxRenderer,
    filename: &str,
    expected_w: u32,
    expected_h: u32,
    center_px: (u32, u32),
    outside_px: (u32, u32),
) {
    assert_eq!(renderer.pixmap().width(), expected_w);
    assert_eq!(renderer.pixmap().height(), expected_h);

    let center = pixel_at(renderer, center_px.0, center_px.1);
    assert!(
        center[3] > 0,
        "{filename}: expected non-transparent pixel at center {:?}, got {center:?}",
        center_px
    );

    let outside = pixel_at(renderer, outside_px.0, outside_px.1);
    assert_eq!(
        outside[3], 0,
        "{filename}: expected transparent pixel outside silhouette at {:?}, got {outside:?}",
        outside_px
    );

    verify_or_update_golden(renderer, filename);
}

fn synthetic_album_art() -> ImageData {
    let (w, h) = (96u32, 96u32);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let fx = x as f32 / w as f32;
            let fy = y as f32 / h as f32;
            let r = (36.0 + 185.0 * fx) as u8;
            let g = (48.0 + 130.0 * (1.0 - fy)) as u8;
            let b = (110.0 + 120.0 * fy) as u8;
            rgba.extend_from_slice(&[r, g, b, 255]);
        }
    }
    ImageData {
        width: w,
        height: h,
        rgba,
    }
}

#[test]
fn golden_compact_clock() {
    let (win_w, win_h) = (460u32, 90u32);
    let mut cfg = golden_config();
    cfg.notch.set_deck(vec![SlideKind::Clock], |_| true);

    let mut state = NotchState::new(&cfg);
    state.expand.value = 0.0;
    state.active = 0;
    state.carousel.value = 0.0;

    let shape = collapsed_shape(win_w as f32);
    let scene = Scene::default();
    let inputs = PaintInputs {
        clock_override: Some(fixed_test_clock()),
        ..Default::default()
    };

    let mut painter = Painter::new();
    let mut renderer = LinuxRenderer::new_hermetic();
    painter.paint(
        &mut renderer,
        PaintArgs {
            width: win_w,
            height: win_h,
            scale: 1.0,
            cfg: &cfg,
            state: &state,
            shape,
            scene: &scene,
            inputs: &inputs,
        },
    );

    save_and_assert_golden(
        &renderer,
        "golden_compact_clock.png",
        win_w,
        win_h,
        (win_w / 2, 16),
        (4, 4),
    );
}

#[test]
fn golden_split_pill() {
    let (win_w, win_h) = (640u32, 96u32);
    let mut cfg = golden_config();
    cfg.notch.set_deck(
        vec![SlideKind::Clock, SlideKind::Media, SlideKind::Stats],
        |_| true,
    );

    let mut state = NotchState::new(&cfg);
    state.expand.value = 0.0;
    state.active = 0;
    state.carousel.value = 0.0;

    let shape = NotchShape {
        left: 90.0,
        top: 0.0,
        right: 550.0,
        bottom: 34.0,
        radius_top: 0.0,
        radius_bottom: 16.0,
        flare: 12.0,
    };
    let scene = Scene {
        segments: [
            Some(SegmentDraw {
                kind: SlideKind::Media,
                left: 102.0,
                right: 250.0,
                alpha: 1.0,
            }),
            Some(SegmentDraw {
                kind: SlideKind::Stats,
                left: 410.0,
                right: 538.0,
                alpha: 1.0,
            }),
        ],
        pods: [None, None],
    };

    let media = MediaSnapshot {
        title: "Midnight City".to_string(),
        artist: "M83".to_string(),
        album: "Hurry Up, We're Dreaming".to_string(),
        is_playing: true,
        has_session: true,
        position_secs: 92,
        duration_secs: 243,
    };
    let stats = StatsView {
        cpu_pct: Some(24.0),
        ram_pct: Some(58.0),
        gpu_pct: Some(12.0),
        ram_used: 9 * 1024 * 1024 * 1024,
        ram_total: 16 * 1024 * 1024 * 1024,
        power_value: "78%".to_string(),
    };
    let inputs = PaintInputs {
        media: Some(&media),
        stats: Some(&stats),
        clock_override: Some(fixed_test_clock()),
        ..Default::default()
    };

    let mut painter = Painter::new();
    let mut renderer = LinuxRenderer::new_hermetic();
    painter.paint(
        &mut renderer,
        PaintArgs {
            width: win_w,
            height: win_h,
            scale: 1.0,
            cfg: &cfg,
            state: &state,
            shape,
            scene: &scene,
            inputs: &inputs,
        },
    );

    save_and_assert_golden(
        &renderer,
        "golden_split_pill.png",
        win_w,
        win_h,
        (win_w / 2, 16),
        (4, 4),
    );
}

#[test]
fn golden_media_expanded() {
    let (win_w, win_h) = (640u32, 300u32);
    let mut cfg = golden_config();
    cfg.notch.set_deck(vec![SlideKind::Media], |_| true);

    let mut state = NotchState::new(&cfg);
    state.expand.value = 1.0;
    state.active = 0;
    state.carousel.value = 0.0;

    let shape = expanded_shape(win_w as f32);
    let scene = Scene::default();
    let media = MediaSnapshot {
        title: "Resonance".to_string(),
        artist: "HOME".to_string(),
        album: "Odyssey".to_string(),
        is_playing: true,
        has_session: true,
        position_secs: 112,
        duration_secs: 212,
    };
    let art = synthetic_album_art();
    let inputs = PaintInputs {
        media: Some(&media),
        media_art: Some((42, &art)),
        clock_override: Some(fixed_test_clock()),
        ..Default::default()
    };

    let mut painter = Painter::new();
    let mut renderer = LinuxRenderer::new_hermetic();
    painter.paint(
        &mut renderer,
        PaintArgs {
            width: win_w,
            height: win_h,
            scale: 1.0,
            cfg: &cfg,
            state: &state,
            shape,
            scene: &scene,
            inputs: &inputs,
        },
    );

    save_and_assert_golden(
        &renderer,
        "golden_media_expanded.png",
        win_w,
        win_h,
        (win_w / 2, 110),
        (4, 4),
    );
}

#[test]
fn golden_toggles_expanded() {
    let (win_w, win_h) = (640u32, 300u32);
    let mut cfg = golden_config();
    cfg.notch.set_deck(vec![SlideKind::Controls], |_| true);

    let mut state = NotchState::new(&cfg);
    state.expand.value = 1.0;
    state.active = 0;
    state.carousel.value = 0.0;

    let shape = expanded_shape(win_w as f32);
    let scene = Scene::default();
    let inputs = PaintInputs {
        toggles: ToggleStates {
            mic: Some(true),
            sound: Some(true),
            dark: Some(true),
            awake: false,
        },
        clock_override: Some(fixed_test_clock()),
        ..Default::default()
    };

    let mut painter = Painter::new();
    let mut renderer = LinuxRenderer::new_hermetic();
    painter.paint(
        &mut renderer,
        PaintArgs {
            width: win_w,
            height: win_h,
            scale: 1.0,
            cfg: &cfg,
            state: &state,
            shape,
            scene: &scene,
            inputs: &inputs,
        },
    );

    save_and_assert_golden(
        &renderer,
        "golden_toggles_expanded.png",
        win_w,
        win_h,
        (win_w / 2, 110),
        (4, 4),
    );
}

#[test]
fn golden_notifications_expanded() {
    let (win_w, win_h) = (640u32, 300u32);
    let mut cfg = golden_config();
    cfg.notch.set_deck(vec![SlideKind::Notifications], |_| true);

    {
        let store = notify::global_store();
        let mut center = store.write();
        center.items.clear();
        center.push_with_time(
            (
                "Build CI",
                "Pipeline #482 passed",
                "All 105 workspace checks succeeded in 14s.",
            ),
            NotificationLevel::Success,
            4.0,
            &[],
            (1_763_638_200, "02:30 PM".to_string()),
        );
        center.push_with_time(
            (
                "Mail",
                "Design review at 14:00",
                "Shared notes updated with final notch spacing.",
            ),
            NotificationLevel::Info,
            4.0,
            &[],
            (1_763_638_200, "02:30 PM".to_string()),
        );
        center.active_toast = None;
    }

    let mut state = NotchState::new(&cfg);
    state.expand.value = 1.0;
    state.active = 0;
    state.carousel.value = 0.0;

    let shape = expanded_shape(win_w as f32);
    let scene = Scene::default();
    let inputs = PaintInputs {
        clock_override: Some(fixed_test_clock()),
        ..Default::default()
    };

    let mut painter = Painter::new();
    let mut renderer = LinuxRenderer::new_hermetic();
    painter.paint(
        &mut renderer,
        PaintArgs {
            width: win_w,
            height: win_h,
            scale: 1.0,
            cfg: &cfg,
            state: &state,
            shape,
            scene: &scene,
            inputs: &inputs,
        },
    );

    save_and_assert_golden(
        &renderer,
        "golden_notifications_expanded.png",
        win_w,
        win_h,
        (win_w / 2, 110),
        (4, 4),
    );
}

#[test]
fn golden_border_rainbow() {
    let (win_w, win_h) = (460u32, 96u32);
    let mut cfg = golden_config();
    cfg.notch.set_deck(vec![SlideKind::Clock], |_| true);
    cfg.notch.border_effect.effect = BorderEffect::Rainbow;
    cfg.notch.border_effect.scope = EffectScope::Always;
    cfg.notch.border_effect.duration_secs = 2.0;

    let mut state = NotchState::new(&cfg);
    state.expand.value = 0.0;
    state.active = 0;
    state.carousel.value = 0.0;
    state.effect_time = Some(0.9);

    let shape = collapsed_shape(win_w as f32);
    let scene = Scene::default();
    let inputs = PaintInputs {
        clock_override: Some(fixed_test_clock()),
        ..Default::default()
    };

    let mut painter = Painter::new();
    let mut renderer = LinuxRenderer::new_hermetic();
    painter.paint(
        &mut renderer,
        PaintArgs {
            width: win_w,
            height: win_h,
            scale: 1.0,
            cfg: &cfg,
            state: &state,
            shape,
            scene: &scene,
            inputs: &inputs,
        },
    );

    save_and_assert_golden(
        &renderer,
        "golden_border_rainbow.png",
        win_w,
        win_h,
        (win_w / 2, 16),
        (4, 4),
    );
}

#[test]
fn golden_context_menu() {
    let (win_w, win_h) = (520u32, 320u32);
    let mut cfg = golden_config();
    cfg.notch.set_deck(vec![SlideKind::Clock], |_| true);

    let mut state = NotchState::new(&cfg);
    state.expand.value = 0.0;
    state.active = 0;
    state.carousel.value = 0.0;

    let shape = collapsed_shape(win_w as f32);
    let scene = Scene::default();

    let rows = vec![
        MenuRow::item(MenuCommand::Settings, "Settings", menu_glyph::SETTINGS),
        MenuRow::toggle(MenuCommand::TogglePin, "Pin open", menu_glyph::PIN, true),
        MenuRow::toggle(
            MenuCommand::ToggleClickThrough,
            "Click-through",
            menu_glyph::POINTER,
            false,
        ),
        MenuRow::Separator,
        MenuRow::Pair(
            Half {
                command: MenuCommand::PreviousPage,
                label: "Previous",
                glyph: menu_glyph::PREVIOUS,
            },
            Half {
                command: MenuCommand::NextPage,
                label: "Next",
                glyph: menu_glyph::NEXT,
            },
        ),
        MenuRow::Separator,
        MenuRow::danger(MenuCommand::Quit, "Quit Venu", menu_glyph::POWER),
    ];
    let frame = Rect::new(0.0, 0.0, win_w as f32, win_h as f32);
    let mut menu = MenuView::new(rows, (win_w as f32 * 0.5, 42.0), frame);
    menu.open.value = 1.0;
    // Highlight the first row so hover styling is visible in the golden render.
    let first_y = menu.rect.top + 18.0;
    let first_x = menu.rect.left + 40.0;
    menu.step(Some((first_x, first_y)), 0.05);
    menu.hl_alpha.value = 1.0;

    let inputs = PaintInputs {
        menu: Some(&menu),
        clock_override: Some(fixed_test_clock()),
        ..Default::default()
    };

    let mut painter = Painter::new();
    let mut renderer = LinuxRenderer::new_hermetic();
    painter.paint(
        &mut renderer,
        PaintArgs {
            width: win_w,
            height: win_h,
            scale: 1.0,
            cfg: &cfg,
            state: &state,
            shape,
            scene: &scene,
            inputs: &inputs,
        },
    );

    save_and_assert_golden(
        &renderer,
        "golden_context_menu.png",
        win_w,
        win_h,
        (win_w / 2, 120),
        (4, 4),
    );
}

#[test]
fn golden_flash_center() {
    use venu_core::config::{FlashAnim, FlashBackground, FlashConfig, FlashContent, FontConfig};
    use venu_core::flash::{FlashFrameState, FlashPhase};
    use venu_platform_linux::flash::render_flash_frame;

    let (win_w, win_h) = (960u32, 540u32);
    let cfg = FlashConfig {
        content: FlashContent::Text,
        texts: vec!["Stay focused!".to_string()],
        text_colors: vec![[0.98, 0.98, 1.0, 1.0], [0.45, 0.78, 1.0, 1.0]],
        gradient_text: true,
        shine: true,
        shine_speed_secs: 1.2,
        bg_kind: FlashBackground::Dark,
        bg_strength: 0.85,
        bg_padding: 48.0,
        anim: FlashAnim::ZoomCenter,
        font: FontConfig {
            family: GOLDEN_FAMILY.to_string(),
            size: 96.0,
            bold: true,
            italic: false,
        },
        ..FlashConfig::default()
    };
    let state = FlashFrameState {
        elapsed: 1.2,
        turn: 0,
        phase: FlashPhase::Hold,
        anim_progress: 1.0,
    };

    let mut renderer = LinuxRenderer::new_hermetic();
    render_flash_frame(&mut renderer, &cfg, &state, win_w, win_h);

    save_and_assert_golden(
        &renderer,
        "golden_flash_center.png",
        win_w,
        win_h,
        (win_w / 2, win_h / 2),
        (8, 8),
    );
}

#[test]
fn golden_edge_marquee() {
    use venu_core::edge_overlay::Edge;
    use venu_platform_linux::edge_overlay::render_edge_strip;

    let (strip_w, strip_h) = (960u32, 36u32);
    let mut cfg = AppConfig {
        text: "VENU EDGE MARQUEE • STAY FOCUSED".to_string(),
        phrase_spacing: 6,
        thickness: strip_h,
        ..golden_config()
    };
    cfg.colors.bg_color = [0.08, 0.08, 0.12, 0.90];
    cfg.colors.text_color = [1.0, 0.9, 0.2, 1.0];

    let mut renderer = LinuxRenderer::new_hermetic();
    let cycle_w = render_edge_strip(&mut renderer, strip_w, strip_h, &cfg, 24.0, Edge::Top);
    assert!(
        cycle_w > 10.0,
        "expected positive phrase cycle width, got {cycle_w}"
    );

    assert_eq!(renderer.pixmap().width(), strip_w);
    assert_eq!(renderer.pixmap().height(), strip_h);

    let bg_corner = pixel_at(&renderer, 0, 0);
    assert!(
        bg_corner[3] > 200,
        "golden_edge_marquee: expected opaque/semi-opaque strip background, got {bg_corner:?}"
    );

    let lit_text_pixels = renderer
        .pixmap()
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[0] > 180 && px[1] > 150 && px[3] > 200)
        .count();
    assert!(
        lit_text_pixels > 50,
        "golden_edge_marquee: expected rendered yellow text pixels, got {lit_text_pixels}"
    );

    verify_or_update_golden(&renderer, "golden_edge_marquee.png");
}

static USAGE_TEST_LOCK: Mutex<()> = Mutex::new(());

fn with_usage_fixture(fixture: UsageStore, f: impl FnOnce()) {
    let _guard = USAGE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    struct Restore(UsageStore);
    impl Drop for Restore {
        fn drop(&mut self) {
            let store = notify::provider_usage_store();
            *store.write() = self.0.clone();
        }
    }
    let store = notify::provider_usage_store();
    let prev = {
        let mut w = store.write();
        let prev = w.clone();
        *w = fixture;
        prev
    };
    let _restore = Restore(prev);
    f();
}

fn fixture_three_providers(stale: bool, last_poll_ok: bool) -> UsageStore {
    UsageStore {
        providers: vec![
            ProviderUsage {
                id: "claude".to_string(),
                label: "Claude".to_string(),
                plan: Some("Max".to_string()),
                context_used_pct: Some(24.0),
                cost_usd: Some(4.82),
                windows: vec![
                    RateWindow {
                        label: "5h".to_string(),
                        used_pct: 34.0,
                        resets_at: Some("4h 38m".to_string()),
                        resets_at_secs: None,
                        window_minutes: Some(300),
                    },
                    RateWindow {
                        label: "7d".to_string(),
                        used_pct: 18.0,
                        resets_at: Some("5d 20h".to_string()),
                        resets_at_secs: None,
                        window_minutes: Some(10_080),
                    },
                ],
                updated_at_secs: 1_795_173_265,
                stale,
            },
            ProviderUsage {
                id: "codex".to_string(),
                label: "Codex".to_string(),
                plan: Some("Pro".to_string()),
                context_used_pct: None,
                cost_usd: None,
                windows: vec![
                    RateWindow {
                        label: "5h".to_string(),
                        used_pct: 62.0,
                        resets_at: Some("2h 15m".to_string()),
                        resets_at_secs: None,
                        window_minutes: Some(300),
                    },
                    RateWindow {
                        label: "7d".to_string(),
                        used_pct: 41.0,
                        resets_at: Some("4d 12h".to_string()),
                        resets_at_secs: None,
                        window_minutes: Some(10_080),
                    },
                ],
                updated_at_secs: 1_795_173_265,
                stale,
            },
            ProviderUsage {
                id: "antigravity".to_string(),
                label: "Antigravity".to_string(),
                plan: Some("Ultra".to_string()),
                context_used_pct: None,
                cost_usd: None,
                windows: vec![
                    RateWindow {
                        label: "Claude".to_string(),
                        used_pct: 91.0,
                        resets_at: Some("42m".to_string()),
                        resets_at_secs: None,
                        window_minutes: Some(300),
                    },
                    RateWindow {
                        label: "Gemini Pro".to_string(),
                        used_pct: 12.0,
                        resets_at: Some("6d 8h".to_string()),
                        resets_at_secs: None,
                        window_minutes: Some(10_080),
                    },
                ],
                updated_at_secs: 1_795_173_265,
                stale,
            },
        ],
        last_poll_secs: 1_795_173_265,
        last_poll_ok,
    }
}

fn render_usage_golden(filename: &str, lang: Language, fixture: UsageStore) {
    let (win_w, win_h) = (640u32, 300u32);
    let mut cfg = AppConfig {
        language: lang,
        ..golden_config()
    };
    cfg.notch.set_deck(vec![SlideKind::Usage], |_| true);

    let mut state = NotchState::new(&cfg);
    state.expand.value = 1.0;
    state.active = 0;
    state.carousel.value = 0.0;

    let shape = expanded_shape(win_w as f32);
    let scene = Scene::default();
    let inputs = PaintInputs {
        clock_override: Some(fixed_test_clock()),
        ..Default::default()
    };

    with_usage_fixture(fixture, || {
        let mut painter = Painter::new();
        let mut renderer = LinuxRenderer::new_hermetic();
        painter.paint(
            &mut renderer,
            PaintArgs {
                width: win_w,
                height: win_h,
                scale: 1.0,
                cfg: &cfg,
                state: &state,
                shape,
                scene: &scene,
                inputs: &inputs,
            },
        );

        save_and_assert_golden(&renderer, filename, win_w, win_h, (win_w / 2, 110), (4, 4));
    });
}

#[test]
fn golden_usage_three_providers() {
    render_usage_golden(
        "golden_usage_three_providers.png",
        Language::En,
        fixture_three_providers(false, true),
    );
}

#[test]
fn golden_usage_stale() {
    render_usage_golden(
        "golden_usage_stale.png",
        Language::En,
        fixture_three_providers(true, false),
    );
}

#[test]
fn golden_usage_empty() {
    render_usage_golden(
        "golden_usage_empty.png",
        Language::En,
        UsageStore {
            providers: Vec::new(),
            last_poll_secs: 0,
            last_poll_ok: true,
        },
    );
}

#[test]
fn golden_usage_turkish() {
    render_usage_golden(
        "golden_usage_turkish.png",
        Language::Tr,
        fixture_three_providers(false, true),
    );
}
