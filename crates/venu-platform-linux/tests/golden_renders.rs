use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use venu_core::config::{
    AppConfig, BorderEffect, EffectScope, NotchTheme, NotificationGlowStyle, ShelfConfig,
    SlideKind, StatusItem,
};
use venu_core::i18n::Language;
use venu_core::notch::geom::NotchShape;
use venu_core::notch::icons::IconKind;
use venu_core::notch::layout::{self, PodKind, Rect};
use venu_core::notch::menu::{glyph as menu_glyph, Half, MenuCommand, MenuRow, MenuView};
use venu_core::notch::notify::{self, NotificationLevel, ProviderUsage, RateWindow, UsageStore};
use venu_core::notch::paint::{
    Clock, PaintArgs, PaintInputs, Painter, PluginSlideView, PodDraw, Scene, SegmentDraw,
    StatsView, ToggleStates,
};
use venu_core::notch::state::NotchState;
use venu_core::notch::{calendar, shelf, timer};
use venu_core::platform::{ImageData, MediaSnapshot};
use venu_core::plugin::{
    BadgeTone, ButtonStyle, PluginId, PluginPill, PluginResponse, PluginStatus, WidgetNode,
};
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

/// The notification centre is process-wide: every collapsed face reads
/// `active_toast` and the Notifications slide reads the item list. The goldens
/// that touch it take turns, so one test's alert can never leak into another
/// test's frame.
static NOTIFY_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn golden_compact_clock() {
    let _guard = NOTIFY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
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
    let _guard = NOTIFY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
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
    let _guard = NOTIFY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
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
    let _guard = NOTIFY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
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
    let _guard = NOTIFY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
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

// ---------------------------------------------------------------------------
// Slide goldens for the faces the original set did not cover. Same rules as
// above: hermetic renderer, bundled face, fixed clock, scale 1.
// ---------------------------------------------------------------------------

const EXPANDED_W: u32 = 640;
const EXPANDED_H: u32 = 300;
const COLLAPSED_W: u32 = 460;
const COLLAPSED_H: u32 = 90;

fn paint_notch(
    win: (u32, u32),
    cfg: &AppConfig,
    state: &NotchState,
    shape: NotchShape,
    scene: &Scene,
    inputs: &PaintInputs<'_>,
) -> LinuxRenderer {
    let (win_w, win_h) = win;
    let mut painter = Painter::new();
    let mut renderer = LinuxRenderer::new_hermetic();
    painter.paint(
        &mut renderer,
        PaintArgs {
            width: win_w,
            height: win_h,
            scale: 1.0,
            cfg,
            state,
            shape,
            scene,
            inputs,
        },
    );
    renderer
}

fn expanded_cfg(slide: SlideKind) -> AppConfig {
    let mut cfg = golden_config();
    cfg.notch.set_deck(vec![slide], |_| true);
    cfg
}

fn expanded_state(cfg: &AppConfig) -> NotchState {
    let mut state = NotchState::new(cfg);
    state.expand.value = 1.0;
    state.active = 0;
    state.carousel.value = 0.0;
    state
}

fn collapsed_state(cfg: &AppConfig) -> NotchState {
    let mut state = NotchState::new(cfg);
    state.expand.value = 0.0;
    state.active = 0;
    state.carousel.value = 0.0;
    state
}

fn assert_expanded_golden(renderer: &LinuxRenderer, filename: &str) {
    save_and_assert_golden(
        renderer,
        filename,
        EXPANDED_W,
        EXPANDED_H,
        (EXPANDED_W / 2, 110),
        (4, 4),
    );
}

/// A synthetic landscape, so the Wallpaper golden exercises the upload and
/// cover-fit path without shipping a photo in the repo.
fn synthetic_wallpaper() -> ImageData {
    let (w, h) = (160u32, 90u32);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let fx = x as f32 / w as f32;
            let fy = y as f32 / h as f32;
            let sky = 1.0 - fy;
            let mut r = 26.0 + 118.0 * sky + 38.0 * fx;
            let mut g = 44.0 + 148.0 * sky;
            let mut b = 86.0 + 156.0 * sky;
            let (sx, sy) = (0.72_f32, 0.30_f32);
            let d = ((fx - sx).powi(2) + ((fy - sy) * 0.6).powi(2)).sqrt();
            if d < 0.10 {
                r = 250.0;
                g = 214.0;
                b = 150.0;
            }
            let hill = 0.68 + 0.06 * (fx * 6.5).sin();
            if fy > hill {
                r = 18.0 + 30.0 * (1.0 - fy);
                g = 34.0 + 40.0 * (1.0 - fy);
                b = 46.0;
            }
            rgba.extend_from_slice(&[
                r.clamp(0.0, 255.0) as u8,
                g.clamp(0.0, 255.0) as u8,
                b.clamp(0.0, 255.0) as u8,
                255,
            ]);
        }
    }
    ImageData {
        width: w,
        height: h,
        rgba,
    }
}

#[test]
fn golden_status_expanded() {
    let mut cfg = expanded_cfg(SlideKind::Status);
    cfg.status.heading = "TODAY".to_string();
    cfg.status.focus = "Finish the golden coverage pass".to_string();
    cfg.status.items = vec![
        StatusItem::new("Check the shelf icon fallbacks"),
        StatusItem::new("Review clipboard rows"),
        StatusItem::new("Compare the theme palettes"),
    ];
    let state = expanded_state(&cfg);
    let shape = expanded_shape(EXPANDED_W as f32);
    let scene = Scene::default();
    let inputs = PaintInputs {
        clock_override: Some(fixed_test_clock()),
        ..Default::default()
    };

    let renderer = paint_notch(
        (EXPANDED_W, EXPANDED_H),
        &cfg,
        &state,
        shape,
        &scene,
        &inputs,
    );
    assert_expanded_golden(&renderer, "golden_status_expanded.png");
}

#[test]
fn golden_stats_expanded() {
    let cfg = expanded_cfg(SlideKind::Stats);
    let state = expanded_state(&cfg);
    let shape = expanded_shape(EXPANDED_W as f32);
    let scene = Scene::default();
    let stats = StatsView {
        cpu_pct: Some(37.0),
        ram_pct: Some(61.0),
        gpu_pct: Some(14.0),
        ram_used: 10u64 * 1024 * 1024 * 1024,
        ram_total: 16u64 * 1024 * 1024 * 1024,
        power_value: "92%".to_string(),
    };
    let inputs = PaintInputs {
        stats: Some(&stats),
        clock_override: Some(fixed_test_clock()),
        ..Default::default()
    };

    let renderer = paint_notch(
        (EXPANDED_W, EXPANDED_H),
        &cfg,
        &state,
        shape,
        &scene,
        &inputs,
    );
    assert_expanded_golden(&renderer, "golden_stats_expanded.png");
}

/// The focus timer lives in process-wide state, so the timer and pod goldens
/// take turns rather than toggling it under each other.
static TIMER_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn golden_timer_expanded() {
    let _guard = TIMER_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    let mut cfg = expanded_cfg(SlideKind::Timer);
    // A 13-minute focus round started at paint time: the clock reads "13:00",
    // which the public timer API keeps stable, unlike the "12:34" mid-round.
    cfg.notch.timer.focus_mins = 13;
    let state = expanded_state(&cfg);
    let shape = expanded_shape(EXPANDED_W as f32);
    let scene = Scene::default();
    let inputs = PaintInputs {
        clock_override: Some(fixed_test_clock()),
        ..Default::default()
    };

    timer::reset();
    timer::toggle(&cfg.notch.timer);
    let renderer = paint_notch(
        (EXPANDED_W, EXPANDED_H),
        &cfg,
        &state,
        shape,
        &scene,
        &inputs,
    );
    timer::reset();

    assert_expanded_golden(&renderer, "golden_timer_expanded.png");
}

/// The calendar store is filled by a background fetch thread; the fixture is a
/// generated .ics whose events are anchored to the local day, so the rendered
/// relative text stays "NOW · 6 D LEFT" / "TMRW" for the whole day.
static CALENDAR_LOCK: Mutex<()> = Mutex::new(());

fn with_calendar_fixture(f: impl FnOnce()) {
    let _guard = CALENDAR_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    let ymd = |days: i64| {
        let (y, m, d) = calendar::civil_from_days(days);
        format!("{y:04}{m:02}{d:02}")
    };
    let today = calendar::now_local().div_euclid(1440);
    let ics = format!(
        "BEGIN:VCALENDAR\n\
         VERSION:2.0\n\
         PRODID:-//Venu//golden//EN\n\
         BEGIN:VEVENT\n\
         UID:golden-sprint\n\
         DTSTART;VALUE=DATE:{}\n\
         DTEND;VALUE=DATE:{}\n\
         SUMMARY:Design sprint\n\
         END:VEVENT\n\
         BEGIN:VEVENT\n\
         UID:golden-review\n\
         DTSTART;VALUE=DATE:{}\n\
         DTEND;VALUE=DATE:{}\n\
         SUMMARY:Design review\n\
         LOCATION:Studio 4\n\
         END:VEVENT\n\
         END:VCALENDAR\n",
        ymd(today),
        ymd(today + 7),
        ymd(today + 1),
        ymd(today + 2),
    );
    let path =
        std::env::temp_dir().join(format!("venu-golden-calendar-{}.ics", std::process::id()));
    std::fs::write(&path, ics).expect("write calendar fixture");
    let source = path.to_string_lossy().into_owned();
    calendar::configure(&source, 5);

    let deadline = Instant::now() + Duration::from_secs(10);
    while calendar::upcoming(calendar::now_local(), 5).len() < 2 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        calendar::upcoming(calendar::now_local(), 5).len() >= 2,
        "calendar fetcher never published the golden fixture"
    );

    f();

    let _ = std::fs::remove_file(&path);
}

#[test]
fn golden_calendar_expanded() {
    let cfg = expanded_cfg(SlideKind::Calendar);
    let state = expanded_state(&cfg);
    let shape = expanded_shape(EXPANDED_W as f32);
    let scene = Scene::default();
    let inputs = PaintInputs {
        clock_override: Some(fixed_test_clock()),
        ..Default::default()
    };

    with_calendar_fixture(|| {
        let renderer = paint_notch(
            (EXPANDED_W, EXPANDED_H),
            &cfg,
            &state,
            shape,
            &scene,
            &inputs,
        );
        assert_expanded_golden(&renderer, "golden_calendar_expanded.png");
    });
}

#[test]
fn golden_wallpaper_expanded() {
    let mut cfg = expanded_cfg(SlideKind::Wallpaper);
    cfg.wallpaper.path = "golden://synthetic-wallpaper".to_string();
    cfg.wallpaper.caption = "Above the treeline".to_string();
    let state = expanded_state(&cfg);
    let shape = expanded_shape(EXPANDED_W as f32);
    let scene = Scene::default();
    let wallpaper = synthetic_wallpaper();
    let inputs = PaintInputs {
        wallpaper: Some((cfg.wallpaper.path.as_str(), &wallpaper)),
        clock_override: Some(fixed_test_clock()),
        ..Default::default()
    };

    let renderer = paint_notch(
        (EXPANDED_W, EXPANDED_H),
        &cfg,
        &state,
        shape,
        &scene,
        &inputs,
    );
    assert_expanded_golden(&renderer, "golden_wallpaper_expanded.png");
}

/// Three real files in a temp folder, listed by the shelf's own worker thread.
/// The tiles fall back to Venu's vector glyphs because no icon backend is
/// registered in tests, which is exactly what this golden is for.
const SHELF_FILES: [&str; 3] = ["Release notes.md", "Budget.csv", "Launch checklist.txt"];

fn with_shelf_fixture(f: impl FnOnce()) {
    let dir = std::env::temp_dir().join(format!("venu-golden-shelf-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create shelf fixture folder");
    let items: Vec<String> = SHELF_FILES
        .iter()
        .map(|name| {
            let path = dir.join(name);
            std::fs::write(&path, b"golden").expect("write shelf fixture file");
            path.to_string_lossy().into_owned()
        })
        .collect();
    let cfg = ShelfConfig {
        items,
        folder: String::new(),
        folder_count: 0,
    };

    shelf::sync(&cfg, true, true);
    let deadline = Instant::now() + Duration::from_secs(10);
    while shelf::snapshot().pinned.len() != SHELF_FILES.len() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        shelf::snapshot().pinned.len(),
        SHELF_FILES.len(),
        "shelf worker never published the golden fixture"
    );
    assert!(
        shelf::snapshot().pinned.iter().all(|entry| entry.exists),
        "shelf fixture files must exist so the tiles render at full opacity"
    );

    f();

    shelf::sync(&cfg, false, false);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn golden_shelf_expanded() {
    let cfg = expanded_cfg(SlideKind::Shelf);
    let state = expanded_state(&cfg);
    let shape = expanded_shape(EXPANDED_W as f32);
    let scene = Scene::default();
    let inputs = PaintInputs {
        clock_override: Some(fixed_test_clock()),
        ..Default::default()
    };

    with_shelf_fixture(|| {
        let renderer = paint_notch(
            (EXPANDED_W, EXPANDED_H),
            &cfg,
            &state,
            shape,
            &scene,
            &inputs,
        );
        assert_expanded_golden(&renderer, "golden_shelf_expanded.png");
    });
}

#[test]
fn golden_clipboard_expanded() {
    let mut cfg = expanded_cfg(SlideKind::Clipboard);
    cfg.notch.clipboard.enabled = true;
    cfg.notch.clipboard.max_items = 15;
    let state = expanded_state(&cfg);
    let shape = expanded_shape(EXPANDED_W as f32);
    let scene = Scene::default();
    let history: Vec<String> = vec![
        "git push origin main --force-with-lease".to_string(),
        "cargo clippy --all-targets -- -D warnings".to_string(),
        "docs/port/parity-ledger.md".to_string(),
    ];
    let inputs = PaintInputs {
        clipboard_latest: history.first().map(String::as_str),
        clipboard_history: &history,
        clock_override: Some(fixed_test_clock()),
        ..Default::default()
    };

    let renderer = paint_notch(
        (EXPANDED_W, EXPANDED_H),
        &cfg,
        &state,
        shape,
        &scene,
        &inputs,
    );
    assert_expanded_golden(&renderer, "golden_clipboard_expanded.png");
}

#[test]
fn golden_marquee_expanded() {
    let mut cfg = expanded_cfg(SlideKind::Marquee);
    cfg.text = "STAY FOCUSED \u{2022} SHIP THE PATCH \u{2022} DRINK WATER".to_string();
    cfg.phrase_spacing = 6;
    let mut state = expanded_state(&cfg);
    state.marquee_offset = 36.0;
    let shape = expanded_shape(EXPANDED_W as f32);
    let scene = Scene::default();
    let inputs = PaintInputs {
        clock_override: Some(fixed_test_clock()),
        ..Default::default()
    };

    let renderer = paint_notch(
        (EXPANDED_W, EXPANDED_H),
        &cfg,
        &state,
        shape,
        &scene,
        &inputs,
    );
    assert_expanded_golden(&renderer, "golden_marquee_expanded.png");
}

#[test]
fn golden_pods() {
    let _guard = NOTIFY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _timer = TIMER_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    let mut cfg = golden_config();
    cfg.notch.set_deck(vec![SlideKind::Clock], |_| true);
    cfg.notch.timer.focus_mins = 13;
    cfg.notch.pods.enabled = true;
    cfg.notch.pods.max = 2;

    let mut state = collapsed_state(&cfg);
    // A fixed meter reading keeps the media pod's wave out of the audio thread.
    state.wave = [0.34, 0.61, 0.88];

    let shape = collapsed_shape(COLLAPSED_W as f32);
    let shoulder = layout::pod_shoulder(shape.flare);
    let pod_side = |index: usize, kind: PodKind| {
        let (left, right) = layout::pod_span(
            index,
            1.0,
            shape.left,
            shape.right,
            shape.flare,
            kind.width(),
            shoulder,
        );
        NotchShape {
            left,
            top: shape.top,
            right,
            bottom: shape.bottom,
            radius_top: 0.0,
            radius_bottom: 12.0,
            flare: shoulder,
        }
    };
    let scene = Scene {
        segments: [None, None],
        pods: [
            Some(PodDraw {
                kind: PodKind::Media,
                shape: pod_side(0, PodKind::Media),
                alpha: 1.0,
            }),
            Some(PodDraw {
                kind: PodKind::Timer,
                shape: pod_side(1, PodKind::Timer),
                alpha: 1.0,
            }),
        ],
    };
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

    timer::reset();
    timer::toggle(&cfg.notch.timer);
    let renderer = paint_notch(
        (COLLAPSED_W, COLLAPSED_H),
        &cfg,
        &state,
        shape,
        &scene,
        &inputs,
    );
    timer::reset();

    save_and_assert_golden(
        &renderer,
        "golden_pods.png",
        COLLAPSED_W,
        COLLAPSED_H,
        (COLLAPSED_W / 2, 16),
        (4, 4),
    );
}

fn render_clock_theme_golden(filename: &str, theme: NotchTheme) {
    let mut cfg = expanded_cfg(SlideKind::Clock);
    cfg.notch.theme = theme;
    // Switching theme also swaps the panel colour, the way Settings does.
    cfg.notch.surface = theme.default_surface();
    let state = expanded_state(&cfg);
    let shape = expanded_shape(EXPANDED_W as f32);
    let scene = Scene::default();
    let inputs = PaintInputs {
        clock_override: Some(fixed_test_clock()),
        ..Default::default()
    };

    let renderer = paint_notch(
        (EXPANDED_W, EXPANDED_H),
        &cfg,
        &state,
        shape,
        &scene,
        &inputs,
    );
    assert_expanded_golden(&renderer, filename);
}

#[test]
fn golden_theme_light() {
    render_clock_theme_golden("golden_theme_light.png", NotchTheme::Light);
}

#[test]
fn golden_theme_frosted() {
    render_clock_theme_golden("golden_theme_frosted.png", NotchTheme::Frosted);
}

#[test]
fn golden_clock_expanded() {
    let cfg = expanded_cfg(SlideKind::Clock);
    let state = expanded_state(&cfg);
    let shape = expanded_shape(EXPANDED_W as f32);
    let scene = Scene::default();
    let inputs = PaintInputs {
        clock_override: Some(fixed_test_clock()),
        ..Default::default()
    };

    let renderer = paint_notch(
        (EXPANDED_W, EXPANDED_H),
        &cfg,
        &state,
        shape,
        &scene,
        &inputs,
    );
    assert_expanded_golden(&renderer, "golden_clock_expanded.png");
}

#[test]
fn golden_toast_glow() {
    // The notification store is process-wide, so this test takes the same
    // lock as the other notification-sensitive goldens and dismisses its
    // alert before comparing.
    let _guard = NOTIFY_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    let mut cfg = golden_config();
    cfg.notch.set_deck(vec![SlideKind::Clock], |_| true);
    cfg.notch.notifications.glow_style = NotificationGlowStyle::NeonGlow;
    let mut state = collapsed_state(&cfg);
    state.toast_progress.value = 1.0;
    state.elapsed = 0.0;
    let shape = collapsed_shape(COLLAPSED_W as f32);
    let scene = Scene::default();
    let inputs = PaintInputs {
        clock_override: Some(fixed_test_clock()),
        ..Default::default()
    };

    {
        let store = notify::global_store();
        let mut center = store.write();
        center.active_toast = None;
        center.push_with_time(
            (
                "Terminal",
                "Build finished",
                "cargo build --release in 18.4s",
            ),
            NotificationLevel::Success,
            6.0,
            &[],
            (1_763_638_200, "02:30 PM".to_string()),
        );
        assert!(
            center.active_toast.is_some(),
            "golden_toast_glow: the fixture notification did not raise a toast"
        );
    }

    let renderer = paint_notch(
        (COLLAPSED_W, COLLAPSED_H),
        &cfg,
        &state,
        shape,
        &scene,
        &inputs,
    );
    notify::global_store().write().dismiss_toast();

    save_and_assert_golden(
        &renderer,
        "golden_toast_glow.png",
        COLLAPSED_W,
        COLLAPSED_H,
        (COLLAPSED_W / 2, 16),
        (4, 4),
    );
}

// ---------------------------------------------------------------------------
// Auto-retract. The fold is a post-composite of the finished frame, so the
// goldens pin the springs instead of stepping them: a spring's value depends
// on frame timing, and a golden must not.
// ---------------------------------------------------------------------------

/// A closed Clock slide folded by `amount`, with the reveal halo at `bloom`.
fn paint_retract(amount: f32, bloom: f32) -> LinuxRenderer {
    let cfg = expanded_cfg(SlideKind::Clock);
    let mut state = NotchState::new(&cfg);
    // The fold only ever starts once the panel has shut, so the fixture starts
    // there too.
    state.expand.set(0.0);
    state.retract.set(amount);
    state.bloom = bloom;

    let shape = expanded_shape(EXPANDED_W as f32);
    let scene = Scene::default();
    let inputs = PaintInputs {
        clock_override: Some(fixed_test_clock()),
        ..Default::default()
    };
    paint_notch(
        (EXPANDED_W, EXPANDED_H),
        &cfg,
        &state,
        shape,
        &scene,
        &inputs,
    )
}

/// The tab draws an unread dot from the process-wide notification store, and
/// the collapsed face behind the fold reads its toast. Both are pinned to
/// "nothing" so these goldens cannot depend on which test ran first.
fn with_empty_notifications() -> std::sync::MutexGuard<'static, ()> {
    let guard = NOTIFY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let store = notify::global_store();
    let mut center = store.write();
    center.items.clear();
    center.active_toast = None;
    drop(center);
    guard
}

#[test]
fn golden_retract_handle() {
    let _guard = with_empty_notifications();

    let renderer = paint_retract(1.0, 0.0);

    // Fully folded: the content is gone (the squash zeroes the frame alpha) and
    // the tab is all that is left, sitting on the screen edge at the notch's
    // centre.
    save_and_assert_golden(
        &renderer,
        "golden_retract_handle.png",
        EXPANDED_W,
        EXPANDED_H,
        (EXPANDED_W / 2, 3),
        (4, 4),
    );
}

#[test]
fn golden_retract_midpoint() {
    let _guard = with_empty_notifications();

    let renderer = paint_retract(0.5, 0.0);

    // Halfway: the silhouette is roughly a third of its height, the content is
    // still faintly there, and the tab has not appeared yet.
    save_and_assert_golden(
        &renderer,
        "golden_retract_midpoint.png",
        EXPANDED_W,
        EXPANDED_H,
        (EXPANDED_W / 2, 17),
        (4, 4),
    );
}

#[test]
fn golden_retract_reveal_bloom() {
    let _guard = with_empty_notifications();

    let renderer = paint_retract(0.15, 1.0);

    // Early in the reveal: the panel is almost at full size and the one-shot
    // halo is at its brightest, so the ring is visible around the silhouette.
    save_and_assert_golden(
        &renderer,
        "golden_retract_reveal_bloom.png",
        EXPANDED_W,
        EXPANDED_H,
        (EXPANDED_W / 2, 110),
        (4, 4),
    );
}

// ---------------------------------------------------------------------------
// Plugin slide goldens. A plugin panel is the one face whose height the
// manifest asks for (`preferred_height: 340`), and the approved layout stacks a
// context row, three metric tiles, a progress bar and two forecast rows: at the
// built-in 240 px slab the last rows would be clipped. These two use a taller
// shape, and a three-slide deck so the carousel's pagination dots sit under the
// panel exactly as they do in the approved design. Hermetic renderer, bundled
// face, fixed clock, scale 1 as usual.
// ---------------------------------------------------------------------------

const PLUGIN_W: u32 = 640;
const PLUGIN_H: u32 = 330;

fn plugin_shape(win_w: f32) -> NotchShape {
    let cx = win_w * 0.5;
    NotchShape {
        left: cx - 260.0,
        top: 0.0,
        right: cx + 260.0,
        bottom: 305.0,
        radius_top: 0.0,
        radius_bottom: 24.0,
        flare: 14.0,
    }
}

/// The approved `weather-demo` panel: context line, action button, three
/// metric tiles, disk progress and a two-day forecast.
fn weather_panel() -> Vec<WidgetNode> {
    vec![
        WidgetNode::Row {
            gap: Some(10.0),
            children: vec![
                WidgetNode::Heading {
                    text: "Today".to_string(),
                },
                WidgetNode::Badge {
                    text: "Istanbul \u{00B7} metric".to_string(),
                    tone: BadgeTone::Neutral,
                },
                WidgetNode::Button {
                    id: "refresh".to_string(),
                    label: "Refresh".to_string(),
                    icon: Some("refresh".to_string()),
                    style: ButtonStyle::Default,
                },
            ],
        },
        WidgetNode::Row {
            gap: Some(8.0),
            children: vec![
                WidgetNode::Metric {
                    label: "TEMP".to_string(),
                    value: "18".to_string(),
                    unit: Some("\u{00B0}C".to_string()),
                },
                WidgetNode::Metric {
                    label: "HUMIDITY".to_string(),
                    value: "62".to_string(),
                    unit: Some("%".to_string()),
                },
                WidgetNode::Metric {
                    label: "WIND".to_string(),
                    value: "14".to_string(),
                    unit: Some("km/h".to_string()),
                },
            ],
        },
        WidgetNode::Progress {
            label: "Disk /".to_string(),
            fraction: 0.42,
        },
        WidgetNode::ListItem {
            title: "Tomorrow".to_string(),
            subtitle: Some("20\u{00B0} / 13\u{00B0} Sunny".to_string()),
            trailing: None,
            action_id: None,
        },
        WidgetNode::ListItem {
            title: "Tuesday".to_string(),
            subtitle: Some("17\u{00B0} / 11\u{00B0} Light Rain".to_string()),
            trailing: None,
            action_id: None,
        },
    ]
}

fn weather_response() -> PluginResponse {
    PluginResponse {
        status: Some(PluginStatus::Ok),
        pill: Some(PluginPill {
            icon: Some("sparkle".to_string()),
            title: "Weather Demo".to_string(),
            subtitle: Some("Istanbul".to_string()),
            badge: Some("18\u{00B0}".to_string()),
            accent: None,
        }),
        panel: weather_panel(),
        ..PluginResponse::default()
    }
}

fn render_plugin_golden(filename: &str, view: PluginSlideView<'_>) {
    let mut cfg = golden_config();
    // Three slots so the pagination dots (first slot active) are part of the
    // frame; the plugin replaces the face of whichever slide owns the stage.
    cfg.notch.set_deck(
        vec![SlideKind::Status, SlideKind::Clock, SlideKind::Media],
        |_| true,
    );

    let mut state = NotchState::new(&cfg);
    state.expand.set(1.0);
    state.active = 0;
    state.carousel.set(0.0);

    let shape = plugin_shape(PLUGIN_W as f32);
    let scene = Scene::default();
    let inputs = PaintInputs {
        plugin_slide: Some(view),
        clock_override: Some(fixed_test_clock()),
        ..Default::default()
    };

    let renderer = paint_notch((PLUGIN_W, PLUGIN_H), &cfg, &state, shape, &scene, &inputs);
    save_and_assert_golden(
        &renderer,
        filename,
        PLUGIN_W,
        PLUGIN_H,
        (PLUGIN_W / 2, 110),
        (4, 4),
    );
}

#[test]
fn golden_plugin_panel() {
    let id = PluginId::parse("weather-demo").expect("valid plugin id");
    let response = weather_response();
    let view = PluginSlideView {
        id: &id,
        title: "Weather Demo",
        icon: Some(IconKind::Sparkle),
        response: Some(&response),
        last_error: None,
        consecutive_failures: 0,
    };

    render_plugin_golden("golden_plugin_panel.png", view);
}

#[test]
fn golden_plugin_error() {
    let id = PluginId::parse("weather-demo").expect("valid plugin id");
    let response = weather_response();
    let view = PluginSlideView {
        id: &id,
        title: "Weather Demo",
        icon: Some(IconKind::Sparkle),
        response: Some(&response),
        last_error: Some("Plugin weather-demo did not respond within 3000ms (exit 1)"),
        consecutive_failures: 2,
    };

    render_plugin_golden("golden_plugin_error.png", view);
}
