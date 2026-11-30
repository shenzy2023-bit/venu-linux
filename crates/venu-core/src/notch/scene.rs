//! Platform-independent notch geometry, scene composition, hit-target
//! calculation, and power formatting shared across OS window backends.

use crate::config::{AppConfig, MediaConfig, SlideKind};
use crate::notch::anim::lerp;
use crate::notch::geom::{self, NotchShape};
use crate::notch::layout::{self, Hit, Rect, Target};
use crate::notch::notify;
use crate::notch::paint::{PodDraw, Scene, SegmentDraw};
use crate::notch::state::NotchState;
use crate::notch::theme;
use crate::platform::{MediaSnapshot, PowerState};

/// Extra hover slop around the notch silhouette, in logical pixels.
pub const HOVER_SLOP: f32 = 4.0;
/// Peak horizontal growth of the closed pill under the cursor.
///
/// Kept in step with the Windows backend (`venu-src/src/notch/window.rs`): a
/// silent 10 → 6 drift here made the hover peek noticeably smaller on Linux.
pub const PEEK_GROW_W: f32 = 10.0;
/// Peak vertical growth of the closed pill under the cursor.
pub const PEEK_GROW_H: f32 = 2.0;

/// Platform-supplied item counts needed to lay out clickable slide targets
/// without touching global stores or OS APIs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TargetContext {
    pub shelf_pinned: usize,
    pub shelf_recent: usize,
    pub clipboard_count: usize,
    pub status_items: usize,
    pub notif_count: usize,
    /// Whether a media session owns the pill; the closed pill's transport
    /// buttons only exist when one does.
    pub media_has_session: bool,
}

/// Return `value` clamped up to `floor` when non-zero, otherwise `base`.
pub fn override_or(value: u32, base: f32, floor: f32) -> f32 {
    if value > 0 {
        (value as f32).max(floor)
    } else {
        base
    }
}

/// Collapsed `(width, height)` for `slide`, honoring per-slide minimums and
/// overrides.
pub fn slide_collapsed_size(cfg: &AppConfig, slide: SlideKind) -> (f32, f32) {
    let base_w = cfg.notch.collapsed_width as f32;
    let base_h = cfg.notch.collapsed_height as f32;
    match slide {
        SlideKind::Marquee => (
            override_or(cfg.marquee.collapsed_width, base_w, 40.0),
            override_or(cfg.marquee.collapsed_height, base_h, 16.0),
        ),
        SlideKind::Stats => (base_w.max(260.0), base_h.max(30.0)),
        SlideKind::Media => (base_w.max(300.0), base_h),
        _ => (base_w, base_h),
    }
}

/// Expanded `(width, height)` for `slide`, honoring per-slide minimums and
/// overrides.
pub fn slide_expanded_size(cfg: &AppConfig, slide: SlideKind) -> (f32, f32) {
    let (min_w, min_h) = slide_collapsed_size(cfg, slide);
    let base_w = (cfg.notch.expanded_width as f32).max(min_w);
    let base_h = (cfg.notch.expanded_height as f32).max(min_h);
    match slide {
        SlideKind::Wallpaper => (
            override_or(cfg.wallpaper.panel_width, base_w, min_w),
            override_or(cfg.wallpaper.panel_height, base_h, min_h),
        ),
        SlideKind::Marquee => (
            override_or(cfg.marquee.panel_width, base_w, min_w),
            override_or(cfg.marquee.panel_height, base_h, min_h),
        ),
        SlideKind::Stats => (base_w.max(min_w), base_h.max(164.0)),
        SlideKind::Media => (
            override_or(
                cfg.notch.media.panel_width,
                MediaConfig::AUTO_WIDTH.max(min_w),
                min_w,
            ),
            override_or(
                cfg.notch.media.panel_height,
                MediaConfig::AUTO_HEIGHT.max(min_h),
                min_h,
            ),
        ),
        _ => (base_w, base_h),
    }
}

/// Interpolate a slide size metric `of` across adjacent slides at the current
/// carousel position.
pub fn blended_size(
    cfg: &AppConfig,
    state: &NotchState,
    of: fn(&AppConfig, SlideKind) -> (f32, f32),
) -> (f32, f32) {
    let slides = cfg.notch.effective_slides();
    if slides.is_empty() {
        return (
            cfg.notch.collapsed_width as f32,
            cfg.notch.collapsed_height as f32,
        );
    }
    let last = slides.len().saturating_sub(1) as f32;
    let pos = state.carousel.value.clamp(0.0, last);
    let i0 = pos.floor() as usize;
    let i1 = (i0 + 1).min(slides.len() - 1);
    let f = pos - i0 as f32;
    let (w0, h0) = of(cfg, slides[i0]);
    let (w1, h1) = of(cfg, slides[i1]);
    (lerp(w0, w1, f), lerp(h0, h1, f))
}

/// Compute the animated `NotchShape` centered in a surface of `surface_width`
/// logical pixels.
pub fn current_shape(cfg: &AppConfig, state: &NotchState, surface_width: f32) -> NotchShape {
    let t = state.expand.value.clamp(0.0, 1.0);
    let (open_w, open_h) = blended_size(cfg, state, slide_expanded_size);
    let (shut_w, shut_h) = blended_size(cfg, state, slide_collapsed_size);

    let (split_l, split_r) = state.split_widths();
    let shut_w = shut_w + split_l + split_r;
    let open_w = open_w.max(shut_w);

    let tp = state.toast_progress.value.clamp(0.0, 1.0);
    let base_w = lerp(shut_w, 380.0, tp);
    let base_h = lerp(shut_h, 44.0, tp);

    let peek = state.peek.value.clamp(0.0, 1.2) * (1.0 - t);
    let base_w = base_w + PEEK_GROW_W * peek;
    let base_h = base_h + PEEK_GROW_H * peek;

    let w = lerp(base_w, open_w, t);
    let h = lerp(base_h, open_h, t);

    let look = &cfg.notch.shape;
    let radius_bottom = look.radius_at(base_h, t);
    let attached = cfg.notch.offset_y <= 0;
    let (flare, radius_top) = if attached {
        (look.shoulder_at(t), 0.0)
    } else {
        (0.0, radius_bottom)
    };

    let cx = surface_width * 0.5 + cfg.notch.offset_x as f32;
    let top = cfg.notch.offset_y.max(0) as f32;
    NotchShape {
        left: cx - w * 0.5,
        top,
        right: cx + w * 0.5,
        bottom: top + h,
        radius_top,
        radius_bottom,
        flare,
    }
}

/// Compose the split segments and satellite pods around `shape`.
pub fn build_scene(cfg: &AppConfig, state: &NotchState, shape: &NotchShape) -> Scene {
    let mut scene = Scene::default();
    let (split_l, split_r) = state.split_widths();
    if let Some(kind) = state.split[0].visible() {
        scene.segments[0] = Some(SegmentDraw {
            kind,
            left: shape.left,
            right: shape.left + split_l,
            alpha: state.split[0].amount(),
        });
    }
    if let Some(kind) = state.split[1].visible() {
        scene.segments[1] = Some(SegmentDraw {
            kind,
            left: shape.right - split_r,
            right: shape.right,
            alpha: state.split[1].amount(),
        });
    }

    let pod_shoulder = layout::pod_shoulder(shape.flare);
    for (i, slot) in state.pods.iter().enumerate() {
        let Some(kind) = slot.visible() else {
            continue;
        };
        let amount = slot.amount();
        let (left, right) = layout::pod_span(
            i,
            amount,
            shape.left,
            shape.right,
            shape.flare,
            kind.width(),
            pod_shoulder,
        );
        let pill_h = cfg.notch.collapsed_height as f32;
        let radius = cfg.notch.shape.radius_at(pill_h, 0.0);
        let floating = shape.flare <= 0.5;
        scene.pods[i] = Some(PodDraw {
            kind,
            shape: NotchShape {
                left,
                top: shape.top,
                right,
                bottom: shape.top + pill_h,
                radius_top: if floating { radius } else { 0.0 },
                radius_bottom: radius,
                flare: if floating { 0.0 } else { pod_shoulder },
            },
            alpha: amount,
        });
    }
    scene
}

/// Return the satellite pod containing `(x, y)`, if any.
pub fn pod_at(scene: &Scene, x: f32, y: f32) -> Option<layout::PodKind> {
    scene
        .pods
        .iter()
        .flatten()
        .find(|p| p.shape.contains(x, y))
        .map(|p| p.kind)
}

/// Compute all interactive targets on the active slide plus pagination dots.
///
/// `media` is the provider's current snapshot: the Now Playing timeline only
/// becomes a target when it has a length to seek along.
pub fn hit_targets(
    cfg: &AppConfig,
    state: &NotchState,
    shape: NotchShape,
    ctx: TargetContext,
    media: &MediaSnapshot,
) -> Vec<Target> {
    let mut out = Vec::new();
    let slides = cfg.notch.effective_slides();
    let Some(slide) = slides.get(state.active).copied() else {
        return out;
    };
    let raw = geom::slide_body(shape);

    // Closed pill: the resting Now Playing face draws prev / play-pause / next.
    // Without these targets the buttons were painted but unreachable.
    if !state.is_open() && slide == SlideKind::Media && ctx.media_has_session {
        let (split_l, split_r) = state.split_widths();
        let face = NotchShape {
            left: shape.left + split_l,
            right: shape.right - split_r,
            ..shape
        };
        if face.width() >= crate::notch::paint::PILL_CONTROLS_MIN_W {
            for (i, (x, y, r)) in geom::pill_media_buttons(face).into_iter().enumerate() {
                out.push(Target::round(Hit::Pill(i as u8), (x, y, r - 2.0)));
            }
        }
    }

    match slide {
        SlideKind::Media => {
            for (i, button) in geom::media_transport_buttons(raw).into_iter().enumerate() {
                out.push(Target::round(Hit::Media(i as u8), button));
            }
            // Seeking needs a known length: without one every pixel would be
            // a guess, so an open stream is not seekable. The resting pill has
            // no timeline at all, hence the `is_open` guard.
            if state.is_open() && media.duration_secs > 0 {
                out.push(Target::rect(Hit::MediaSeek, geom::media_timeline(raw), 8.0));
            }
        }
        SlideKind::Timer => {
            for (i, button) in geom::timer_buttons(raw).into_iter().enumerate() {
                out.push(Target::round(Hit::Timer(i as u8), button));
            }
        }
        SlideKind::Controls => {
            for (i, tile) in geom::toggle_tiles(raw).into_iter().enumerate() {
                out.push(Target::rect(Hit::Toggle(i as u8), tile, 12.0));
            }
        }
        SlideKind::Shelf => {
            let grid = layout::shelf_layout(raw, ctx.shelf_pinned, ctx.shelf_recent);
            for tile in grid.tiles {
                out.push(Target::rect(
                    Hit::Shelf(tile.row, tile.index),
                    tile.rect,
                    10.0,
                ));
            }
        }
        SlideKind::Clipboard if cfg.notch.clipboard.enabled => {
            if ctx.clipboard_count > 0 {
                out.push(Target::rect(
                    Hit::ClipClear,
                    layout::clipboard_clear_button(raw),
                    8.0,
                ));
            }
            for (i, row) in layout::clipboard_rows(raw, ctx.clipboard_count)
                .into_iter()
                .enumerate()
            {
                out.push(Target::rect(Hit::Clip(i), row, 7.0));
            }
        }
        SlideKind::Status => {
            out.push(Target::round(
                Hit::StatusPlus,
                geom::status_plus_button(raw),
            ));
            let list = layout::status_list(geom::status_list_column(raw), ctx.status_items);
            for (i, row) in list.items.into_iter().enumerate() {
                out.push(Target::rect(Hit::StatusRow(i), row.inset(-4.0, 0.0), 8.0));
            }
            if let Some(add) = list.add {
                out.push(Target::rect(Hit::StatusAdd, add.inset(-4.0, 0.0), 8.0));
            }
            let split = raw.left + (raw.right - raw.left) * theme::SPLIT_RATIO;
            out.push(Target::rect(
                Hit::Focus,
                Rect::new(raw.left - 6.0, raw.top + 20.0, split - 12.0, raw.bottom),
                10.0,
            ));
        }
        SlideKind::Notifications => {
            if state.selected_notification_id.is_some() {
                out.push(Target::rect(
                    Hit::NotifBack,
                    geom::notification_back_button(raw),
                    8.0,
                ));
                out.push(Target::rect(
                    Hit::NotifDismiss,
                    geom::notification_dismiss_button(raw),
                    8.0,
                ));
            } else {
                if ctx.notif_count > 0 {
                    out.push(Target::rect(
                        Hit::NotifClear,
                        geom::notification_clear_button(raw),
                        8.0,
                    ));
                }
                let rows = geom::notification_row_count(raw).min(ctx.notif_count);
                for i in 0..rows {
                    out.push(Target::rect(
                        Hit::NotifRow(i),
                        geom::notification_item_rect(raw, i),
                        8.0,
                    ));
                }
            }
        }
        SlideKind::Usage => {
            let store = notify::provider_usage_store();
            let guard = store.read();
            let visible = notify::visible_providers(&guard, &cfg.notch.usage.providers);
            let per_page = layout::usage_rows_per_page(raw);
            let total_pages = visible.len().div_ceil(per_page.max(1));
            if total_pages > 1 {
                let (prev, next) = layout::usage_page_rects(raw);
                out.push(Target::rect(Hit::UsagePage(-1), prev, 5.0));
                out.push(Target::rect(Hit::UsagePage(1), next, 5.0));
            }
        }
        _ => {}
    }
    if state.is_open() && slides.len() > 1 {
        for (i, r) in layout::slide_dot_rects(shape, slides.len())
            .into_iter()
            .enumerate()
        {
            out.push(Target::rect(Hit::SlideDot(i), r, 6.0));
        }
    }
    out
}

/// Return the first interactive target under `(x, y)`, if any.
pub fn target_at(
    cfg: &AppConfig,
    state: &NotchState,
    shape: NotchShape,
    ctx: TargetContext,
    media: &MediaSnapshot,
    x: f32,
    y: f32,
) -> Option<Target> {
    hit_targets(cfg, state, shape, ctx, media)
        .into_iter()
        .find(|t| t.contains(x, y))
}

/// Where a pointer at `x` on the timeline lands, in whole seconds.
///
/// The mapping is the painted one — a fraction of the drawn track's width,
/// times the track's length — so the thumb follows the cursor instead of the
/// cursor chasing the thumb. The hit row also covers the elapsed/total labels,
/// so the track is inset by the same amount the labels occupy; a click on a
/// label still clamps to the nearest end.
pub fn seek_seconds(x: f32, rect: Rect, duration_secs: u64) -> u64 {
    let width = rect.right - rect.left;
    if duration_secs == 0 || width <= 0.0 {
        return 0;
    }
    let track_left = rect.left + geom::MEDIA_TRACK_LABEL_INSET;
    let track_right = rect.right - geom::MEDIA_TRACK_LABEL_INSET;
    let (track_left, track_right) = if track_right - track_left >= 24.0 {
        (track_left, track_right)
    } else {
        (rect.left, rect.right)
    };
    let fraction = ((x - track_left) / (track_right - track_left)).clamp(0.0, 1.0);
    ((f64::from(fraction) * duration_secs as f64) as u64).min(duration_secs)
}

/// Format a `PowerState` for the Stats slide readout.
pub fn format_power_value(power: PowerState) -> String {
    match power.battery_percent {
        Some(pct) if power.charging => format!("+{:.0}%", pct),
        Some(pct) if power.on_ac => format!("AC {:.0}%", pct),
        Some(pct) => format!("{:.0}%", pct),
        None if power.on_ac => "AC".to_string(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f32, b: f32) {
        assert!((a - b).abs() < 0.001, "{a} != {b}");
    }

    fn slide_cfg(slides: Vec<SlideKind>) -> AppConfig {
        let mut cfg = AppConfig::default();
        cfg.notch.slides = slides;
        cfg
    }

    fn state_at(cfg: &AppConfig, active: usize, expand: f32) -> NotchState {
        let mut state = NotchState::new(cfg);
        state.active = active;
        state.carousel.set(active as f32);
        state.expand.set(expand);
        state
    }

    /// A media snapshot a provider would report for a track of `duration`,
    /// sitting at `position` seconds.
    fn media_at(position: u64, duration: u64) -> MediaSnapshot {
        MediaSnapshot {
            title: "Track".to_string(),
            has_session: true,
            position_secs: position,
            duration_secs: duration,
            ..MediaSnapshot::default()
        }
    }

    fn split_and_pod_state(cfg: &AppConfig) -> NotchState {
        let mut state = state_at(cfg, 0, 0.0);
        state.split[0].shown = Some(SlideKind::Clock);
        state.split[0].presence.set(1.0);
        state.split[1].shown = Some(SlideKind::Stats);
        state.split[1].presence.set(1.0);
        state.pods[0].shown = Some(layout::PodKind::Media);
        state.pods[0].presence.set(1.0);
        state
    }

    #[test]
    fn override_or_uses_base_when_zero_and_clamps_nonzero() {
        assert_eq!(override_or(0, 188.0, 40.0), 188.0);
        assert_eq!(override_or(10, 188.0, 40.0), 40.0);
        assert_eq!(override_or(120, 188.0, 40.0), 120.0);
    }

    #[test]
    fn collapsed_sizes_respect_slide_minimums_and_marquee_overrides() {
        let mut cfg = AppConfig::default();
        cfg.notch.collapsed_width = 188;
        cfg.notch.collapsed_height = 34;

        assert_eq!(slide_collapsed_size(&cfg, SlideKind::Clock), (188.0, 34.0));
        assert_eq!(
            slide_collapsed_size(&cfg, SlideKind::Wallpaper),
            (188.0, 34.0)
        );
        assert_eq!(slide_collapsed_size(&cfg, SlideKind::Stats), (260.0, 34.0));
        assert_eq!(slide_collapsed_size(&cfg, SlideKind::Media), (300.0, 34.0));
        assert_eq!(
            slide_collapsed_size(&cfg, SlideKind::Marquee),
            (188.0, 34.0)
        );

        cfg.marquee.collapsed_width = 30;
        cfg.marquee.collapsed_height = 10;
        assert_eq!(slide_collapsed_size(&cfg, SlideKind::Marquee), (40.0, 16.0));
        cfg.marquee.collapsed_width = 240;
        cfg.marquee.collapsed_height = 44;
        assert_eq!(
            slide_collapsed_size(&cfg, SlideKind::Marquee),
            (240.0, 44.0)
        );
    }

    #[test]
    fn expanded_sizes_cover_every_special_case() {
        let mut cfg = AppConfig::default();
        cfg.notch.collapsed_width = 188;
        cfg.notch.collapsed_height = 34;
        cfg.notch.expanded_width = 760;
        cfg.notch.expanded_height = 208;

        assert_eq!(slide_expanded_size(&cfg, SlideKind::Clock), (760.0, 208.0));
        assert_eq!(
            slide_expanded_size(&cfg, SlideKind::Wallpaper),
            (760.0, 208.0)
        );
        assert_eq!(
            slide_expanded_size(&cfg, SlideKind::Marquee),
            (760.0, 208.0)
        );
        assert_eq!(slide_expanded_size(&cfg, SlideKind::Stats), (760.0, 208.0));
        assert_eq!(slide_expanded_size(&cfg, SlideKind::Media), (470.0, 300.0));

        cfg.wallpaper.panel_width = 900;
        cfg.wallpaper.panel_height = 400;
        assert_eq!(
            slide_expanded_size(&cfg, SlideKind::Wallpaper),
            (900.0, 400.0)
        );
        cfg.marquee.panel_width = 500;
        cfg.marquee.panel_height = 150;
        assert_eq!(
            slide_expanded_size(&cfg, SlideKind::Marquee),
            (500.0, 150.0)
        );
        cfg.notch.media.panel_width = 600;
        cfg.notch.media.panel_height = 250;
        assert_eq!(slide_expanded_size(&cfg, SlideKind::Media), (600.0, 250.0));

        cfg.notch.expanded_width = 200;
        cfg.notch.expanded_height = 100;
        assert_eq!(slide_expanded_size(&cfg, SlideKind::Stats), (260.0, 164.0));
    }

    #[test]
    fn blended_size_interpolates_between_adjacent_slides() {
        let cfg = slide_cfg(vec![SlideKind::Clock, SlideKind::Stats]);
        let mut state = state_at(&cfg, 0, 0.0);
        state.carousel.set(0.5);

        let (w, h) = blended_size(&cfg, &state, slide_collapsed_size);
        approx(w, (188.0 + 260.0) * 0.5);
        approx(h, 34.0);

        let (ew, eh) = blended_size(&cfg, &state, slide_expanded_size);
        approx(ew, 760.0);
        approx(eh, 208.0);
    }

    #[test]
    fn current_shape_fuses_when_attached_and_floats_when_offset() {
        let mut cfg = AppConfig::default();
        cfg.notch.slides = vec![SlideKind::Clock];
        cfg.notch.offset_x = 40;
        cfg.notch.offset_y = 0;
        let mut state = state_at(&cfg, 0, 0.0);
        state.peek.set(0.0);

        let shape = current_shape(&cfg, &state, 1000.0);
        assert!(shape.flare > 0.0);
        assert_eq!(shape.radius_top, 0.0);
        assert_eq!(shape.top, 0.0);
        approx((shape.left + shape.right) * 0.5, 540.0);

        cfg.notch.offset_y = -6;
        let negative_offset = current_shape(&cfg, &state, 1000.0);
        assert!(negative_offset.flare > 0.0);
        assert_eq!(negative_offset.radius_top, 0.0);
        assert_eq!(negative_offset.top, 0.0);

        cfg.notch.offset_y = 12;
        let floating = current_shape(&cfg, &state, 1000.0);
        assert_eq!(floating.flare, 0.0);
        assert_eq!(floating.top, 12.0);
        assert_eq!(floating.radius_top, floating.radius_bottom);
        assert!(floating.radius_top > 0.0);
    }

    #[test]
    fn build_scene_fills_segments_and_pods() {
        let cfg = slide_cfg(vec![SlideKind::Wallpaper]);
        let state = split_and_pod_state(&cfg);
        let shape = current_shape(&cfg, &state, 1000.0);
        let scene = build_scene(&cfg, &state, &shape);

        let left = scene.segments[0].expect("left segment");
        assert_eq!(left.kind, SlideKind::Clock);
        approx(left.left, shape.left);
        approx(
            left.right,
            shape.left + layout::segment_width(SlideKind::Clock),
        );
        approx(left.alpha, 1.0);

        let right = scene.segments[1].expect("right segment");
        assert_eq!(right.kind, SlideKind::Stats);
        approx(
            right.left,
            shape.right - layout::segment_width(SlideKind::Stats),
        );
        approx(right.right, shape.right);

        let pod = scene.pods[0].expect("right pod");
        assert_eq!(pod.kind, layout::PodKind::Media);
        approx(pod.alpha, 1.0);
        assert_eq!(pod.shape.top, shape.top);
        assert!(pod.shape.right > shape.right);
        assert!(scene.pods[1].is_none());
    }

    #[test]
    fn pod_at_hits_only_inside_a_pod() {
        let cfg = slide_cfg(vec![SlideKind::Wallpaper]);
        let state = split_and_pod_state(&cfg);
        let shape = current_shape(&cfg, &state, 1000.0);
        let scene = build_scene(&cfg, &state, &shape);
        let pod = scene.pods[0].expect("right pod");
        let cx = (pod.shape.left + pod.shape.right) * 0.5;
        let cy = (pod.shape.top + pod.shape.bottom) * 0.5;

        assert_eq!(pod_at(&scene, cx, cy), Some(layout::PodKind::Media));
        assert_eq!(pod_at(&scene, cx, pod.shape.bottom + 10.0), None);
    }

    #[test]
    fn media_targets_cover_transport_and_target_at_finds_them() {
        let cfg = slide_cfg(vec![SlideKind::Media]);
        let state = state_at(&cfg, 0, 1.0);
        let shape = current_shape(&cfg, &state, 1000.0);
        let ctx = TargetContext::default();
        let targets = hit_targets(&cfg, &state, shape, ctx, &MediaSnapshot::default());

        for i in 0..3 {
            let target = targets
                .iter()
                .find(|t| t.hit == Hit::Media(i))
                .expect("media button");
            let cx = (target.rect.left + target.rect.right) * 0.5;
            let cy = (target.rect.top + target.rect.bottom) * 0.5;
            assert_eq!(
                target_at(&cfg, &state, shape, ctx, &MediaSnapshot::default(), cx, cy),
                Some(*target)
            );
        }
        assert_eq!(
            target_at(
                &cfg,
                &state,
                shape,
                ctx,
                &MediaSnapshot::default(),
                0.0,
                0.0
            ),
            None
        );
    }

    #[test]
    fn timer_and_controls_targets_match_their_slides() {
        let cfg = slide_cfg(vec![SlideKind::Timer]);
        let state = state_at(&cfg, 0, 1.0);
        let shape = current_shape(&cfg, &state, 1000.0);
        let targets = hit_targets(
            &cfg,
            &state,
            shape,
            TargetContext::default(),
            &MediaSnapshot::default(),
        );
        assert_eq!(
            targets
                .iter()
                .filter(|t| matches!(t.hit, Hit::Timer(_)))
                .count(),
            3
        );

        let cfg = slide_cfg(vec![SlideKind::Controls]);
        let state = state_at(&cfg, 0, 1.0);
        let shape = current_shape(&cfg, &state, 1000.0);
        let targets = hit_targets(
            &cfg,
            &state,
            shape,
            TargetContext::default(),
            &MediaSnapshot::default(),
        );
        assert_eq!(
            targets
                .iter()
                .filter(|t| matches!(t.hit, Hit::Toggle(_)))
                .count(),
            4
        );
    }

    #[test]
    fn closed_pill_media_controls_are_hit_testable() {
        let mut cfg = slide_cfg(vec![SlideKind::Media]);
        // The controls only fit from PILL_CONTROLS_MIN_W up.
        cfg.notch.collapsed_width = 320;
        let state = state_at(&cfg, 0, 0.0);
        let shape = current_shape(&cfg, &state, 1000.0);

        let without = hit_targets(
            &cfg,
            &state,
            shape,
            TargetContext::default(),
            &MediaSnapshot::default(),
        );
        assert!(!without.iter().any(|t| matches!(t.hit, Hit::Pill(_))));

        let ctx = TargetContext {
            media_has_session: true,
            ..TargetContext::default()
        };
        let with = hit_targets(&cfg, &state, shape, ctx, &MediaSnapshot::default());
        assert_eq!(
            with.iter()
                .filter(|t| matches!(t.hit, Hit::Pill(_)))
                .count(),
            3,
            "prev / play-pause / next must be clickable while resting on media"
        );

        // Opening the panel hands the transport to the Media slide's own row.
        let open = state_at(&cfg, 0, 1.0);
        let open_shape = current_shape(&cfg, &open, 1000.0);
        let open_targets = hit_targets(&cfg, &open, open_shape, ctx, &MediaSnapshot::default());
        assert!(!open_targets.iter().any(|t| matches!(t.hit, Hit::Pill(_))));
    }

    #[test]
    fn media_seek_target_needs_a_known_duration_and_an_open_panel() {
        let mut cfg = slide_cfg(vec![SlideKind::Media]);
        cfg.notch.collapsed_width = 320;
        let open = state_at(&cfg, 0, 1.0);
        let open_shape = current_shape(&cfg, &open, 1000.0);
        let ctx = TargetContext {
            media_has_session: true,
            ..TargetContext::default()
        };

        let known = hit_targets(&cfg, &open, open_shape, ctx, &media_at(30, 210));
        let seek = known
            .iter()
            .find(|t| t.hit == Hit::MediaSeek)
            .expect("a track with a length is seekable");
        // The strip stops above the drawn transport row, so a seek press is
        // never a transport press. (The buttons are also listed before the
        // strip, so their own hover slop wins the last few pixels.)
        for (_, cy, r) in geom::media_transport_buttons(geom::slide_body(open_shape)) {
            assert!(
                seek.rect.bottom <= cy - r,
                "seek strip reaches a transport button"
            );
        }
        assert!(seek.rect.contains(
            (seek.rect.left + seek.rect.right) * 0.5,
            (seek.rect.top + seek.rect.bottom) * 0.5
        ));

        // An open stream: no length, no seek.
        let unknown = hit_targets(&cfg, &open, open_shape, ctx, &media_at(30, 0));
        assert!(!unknown.iter().any(|t| t.hit == Hit::MediaSeek));

        // The resting pill has no timeline at all.
        let shut = state_at(&cfg, 0, 0.0);
        let shut_shape = current_shape(&cfg, &shut, 1000.0);
        let pill = hit_targets(&cfg, &shut, shut_shape, ctx, &media_at(30, 210));
        assert!(!pill.iter().any(|t| t.hit == Hit::MediaSeek));
    }

    #[test]
    fn seek_seconds_maps_the_strip_onto_the_track() {
        let rect = Rect::new(100.0, 40.0, 300.0, 56.0);

        assert_eq!(seek_seconds(100.0, rect, 200), 0);
        assert_eq!(seek_seconds(300.0, rect, 200), 200);
        assert_eq!(seek_seconds(200.0, rect, 200), 100);
        // A drag running off either end clamps instead of seeking past it.
        assert_eq!(seek_seconds(-50.0, rect, 200), 0);
        assert_eq!(seek_seconds(9_999.0, rect, 200), 200);
        // Degenerate inputs seek nowhere rather than dividing by zero.
        assert_eq!(
            seek_seconds(150.0, Rect::new(100.0, 40.0, 100.0, 56.0), 200),
            0
        );
        assert_eq!(seek_seconds(150.0, rect, 0), 0);
    }

    #[test]
    fn closed_pill_peek_growth_matches_windows() {
        // Silent drift from the Windows backend changes the hover feel; pin it.
        assert_eq!(PEEK_GROW_W, 10.0);
        assert_eq!(PEEK_GROW_H, 2.0);
    }

    #[test]
    fn shelf_and_clipboard_targets_use_context_counts() {
        let mut cfg = slide_cfg(vec![SlideKind::Shelf]);
        let state = state_at(&cfg, 0, 1.0);
        let shape = current_shape(&cfg, &state, 1000.0);
        let ctx = TargetContext {
            shelf_pinned: 2,
            shelf_recent: 3,
            ..TargetContext::default()
        };
        let targets = hit_targets(&cfg, &state, shape, ctx, &MediaSnapshot::default());
        assert!(targets
            .iter()
            .any(|t| t.hit == Hit::Shelf(layout::ShelfRow::Pinned, 0)));
        assert!(targets
            .iter()
            .any(|t| t.hit == Hit::Shelf(layout::ShelfRow::Recent, 0)));

        cfg = slide_cfg(vec![SlideKind::Clipboard]);
        cfg.notch.clipboard.enabled = true;
        let state = state_at(&cfg, 0, 1.0);
        let shape = current_shape(&cfg, &state, 1000.0);
        let ctx = TargetContext {
            clipboard_count: 3,
            ..TargetContext::default()
        };
        let targets = hit_targets(&cfg, &state, shape, ctx, &MediaSnapshot::default());
        assert!(targets.iter().any(|t| t.hit == Hit::ClipClear));
        assert!(targets.iter().any(|t| t.hit == Hit::Clip(0)));
        assert!(!targets.iter().any(|t| t.hit == Hit::Clip(3)));

        cfg.notch.clipboard.enabled = false;
        let targets = hit_targets(&cfg, &state, shape, ctx, &MediaSnapshot::default());
        assert!(!targets
            .iter()
            .any(|t| matches!(t.hit, Hit::Clip(_) | Hit::ClipClear)));
    }

    #[test]
    fn status_targets_include_focus_list_and_add() {
        let cfg = slide_cfg(vec![SlideKind::Status]);
        let state = state_at(&cfg, 0, 1.0);
        let shape = current_shape(&cfg, &state, 1000.0);
        let ctx = TargetContext {
            status_items: 3,
            ..TargetContext::default()
        };
        let targets = hit_targets(&cfg, &state, shape, ctx, &MediaSnapshot::default());
        assert!(targets.iter().any(|t| t.hit == Hit::StatusPlus));
        assert!(targets.iter().any(|t| t.hit == Hit::StatusRow(0)));
        assert!(targets.iter().any(|t| t.hit == Hit::StatusRow(2)));
        assert!(targets.iter().any(|t| t.hit == Hit::StatusAdd));
        assert!(targets.iter().any(|t| t.hit == Hit::Focus));

        let focus = targets.iter().find(|t| t.hit == Hit::Focus).unwrap();
        let cx = (focus.rect.left + focus.rect.right) * 0.5;
        let cy = (focus.rect.top + focus.rect.bottom) * 0.5;
        assert_eq!(
            target_at(&cfg, &state, shape, ctx, &MediaSnapshot::default(), cx, cy,),
            Some(*focus)
        );
    }

    #[test]
    fn notification_targets_switch_between_list_and_detail() {
        let cfg = slide_cfg(vec![SlideKind::Notifications]);
        let mut state = state_at(&cfg, 0, 1.0);
        let shape = current_shape(&cfg, &state, 1000.0);
        let ctx = TargetContext {
            notif_count: 2,
            ..TargetContext::default()
        };

        let list = hit_targets(&cfg, &state, shape, ctx, &MediaSnapshot::default());
        assert!(list.iter().any(|t| t.hit == Hit::NotifClear));
        assert!(list.iter().any(|t| t.hit == Hit::NotifRow(0)));
        assert!(list.iter().any(|t| t.hit == Hit::NotifRow(1)));
        assert!(!list.iter().any(|t| t.hit == Hit::NotifBack));

        state.selected_notification_id = Some(42);
        let detail = hit_targets(&cfg, &state, shape, ctx, &MediaSnapshot::default());
        assert!(detail.iter().any(|t| t.hit == Hit::NotifBack));
        assert!(detail.iter().any(|t| t.hit == Hit::NotifDismiss));
        assert!(!detail
            .iter()
            .any(|t| matches!(t.hit, Hit::NotifRow(_) | Hit::NotifClear)));

        let back = detail.iter().find(|t| t.hit == Hit::NotifBack).unwrap();
        let cx = (back.rect.left + back.rect.right) * 0.5;
        let cy = (back.rect.top + back.rect.bottom) * 0.5;
        assert_eq!(
            target_at(&cfg, &state, shape, ctx, &MediaSnapshot::default(), cx, cy,),
            Some(*back)
        );

        state.selected_notification_id = None;
        let empty = hit_targets(
            &cfg,
            &state,
            shape,
            TargetContext::default(),
            &MediaSnapshot::default(),
        );
        assert!(!empty
            .iter()
            .any(|t| matches!(t.hit, Hit::NotifClear | Hit::NotifRow(_))));
    }

    #[test]
    fn slide_dots_appear_only_while_open_with_multiple_slides() {
        let cfg = slide_cfg(vec![SlideKind::Clock, SlideKind::Media]);
        let mut state = state_at(&cfg, 0, 0.0);
        let shape = current_shape(&cfg, &state, 1000.0);
        assert!(!hit_targets(
            &cfg,
            &state,
            shape,
            TargetContext::default(),
            &MediaSnapshot::default()
        )
        .iter()
        .any(|t| matches!(t.hit, Hit::SlideDot(_))));

        state.expand.set(1.0);
        let shape = current_shape(&cfg, &state, 1000.0);
        let dots = hit_targets(
            &cfg,
            &state,
            shape,
            TargetContext::default(),
            &MediaSnapshot::default(),
        );
        let dot = dots
            .iter()
            .find(|t| t.hit == Hit::SlideDot(1))
            .expect("second dot");
        let cx = (dot.rect.left + dot.rect.right) * 0.5;
        let cy = (dot.rect.top + dot.rect.bottom) * 0.5;
        assert_eq!(
            target_at(
                &cfg,
                &state,
                shape,
                TargetContext::default(),
                &MediaSnapshot::default(),
                cx,
                cy
            ),
            Some(*dot)
        );
    }

    #[test]
    fn format_power_value_covers_all_five_states() {
        assert_eq!(
            format_power_value(PowerState {
                on_ac: false,
                battery_percent: Some(80),
                charging: true,
            }),
            "+80%"
        );
        assert_eq!(
            format_power_value(PowerState {
                on_ac: true,
                battery_percent: Some(80),
                charging: false,
            }),
            "AC 80%"
        );
        assert_eq!(
            format_power_value(PowerState {
                on_ac: false,
                battery_percent: Some(80),
                charging: false,
            }),
            "80%"
        );
        assert_eq!(
            format_power_value(PowerState {
                on_ac: true,
                battery_percent: None,
                charging: false,
            }),
            "AC"
        );
        assert_eq!(
            format_power_value(PowerState {
                on_ac: false,
                battery_percent: None,
                charging: false,
            }),
            ""
        );
    }

    #[test]
    fn usage_page_targets_appear_only_with_multiple_pages() {
        let store = notify::provider_usage_store();
        let saved = store.read().clone();

        let make = |id: &str| notify::ProviderUsage {
            id: id.to_string(),
            label: id.to_string(),
            plan: None,
            context_used_pct: Some(25.0),
            cost_usd: None,
            windows: Vec::new(),
            updated_at_secs: 100,
            stale: false,
        };
        *store.write() = notify::UsageStore {
            providers: vec![
                make("claude"),
                make("codex"),
                make("antigravity"),
                make("cursor"),
            ],
            last_poll_secs: 100,
            last_poll_ok: true,
        };

        let mut cfg = slide_cfg(vec![SlideKind::Usage]);
        cfg.notch.usage.providers = vec![
            "claude".to_string(),
            "codex".to_string(),
            "antigravity".to_string(),
            "cursor".to_string(),
        ];
        let mut state = state_at(&cfg, 0, 0.0);
        state.expand.set(1.0);
        let shape = current_shape(&cfg, &state, 1200.0);

        let hits = hit_targets(
            &cfg,
            &state,
            shape,
            TargetContext::default(),
            &MediaSnapshot::default(),
        );
        assert!(hits.iter().any(|t| t.hit == Hit::UsagePage(-1)));
        assert!(hits.iter().any(|t| t.hit == Hit::UsagePage(1)));

        cfg.notch.usage.providers.truncate(2);
        let hits_single = hit_targets(
            &cfg,
            &state,
            shape,
            TargetContext::default(),
            &MediaSnapshot::default(),
        );
        assert!(!hits_single
            .iter()
            .any(|t| matches!(t.hit, Hit::UsagePage(_))));

        *store.write() = saved;
    }
}
