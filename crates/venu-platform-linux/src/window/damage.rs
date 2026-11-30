//! Frame damage maths: what rectangle each frame must repaint.

use super::*;

/// Damage rect for one frame, folding or not.
///
/// While resting, the frame's own reach is also remembered: that is the only
/// moment the satellite pods (a media pod, an agent pod) are in the scene. The
/// fold drops them from the layout immediately, so without the remembered reach
/// their pixels were never damaged away and stayed on screen next to the tab.
pub(super) fn fold_damage_bounds(
    base: Rect,
    resting_reach: Rect,
    view: &retract::RetractView,
    remember: impl FnOnce(Rect),
) -> Rect {
    let reach = if view.amount == 0.0 {
        remember(base);
        base
    } else if resting_reach.right > resting_reach.left && resting_reach.bottom > resting_reach.top {
        union_bounds(base, resting_reach)
    } else {
        base
    };
    retract::frame_reach(reach, view)
}

/// A fold direction change repaints the whole surface: the previous frame was
/// laid out for the other state, so its stale rects are not known to the new
/// frame's damage arithmetic.
pub(super) fn fold_transition_needs_full_damage(was_folded: bool, folded: bool) -> bool {
    was_folded != folded
}

/// A toast holds the notch open until its pill has actually finished animating
/// out: folding mid-fade squashes a half-dismissed toast and leaves its ghost.
pub(super) fn toast_keeps_the_notch_open(toast_visible: bool, toast_progress: f32) -> bool {
    toast_visible || toast_progress > 0.01
}

/// Logical bounds covering everything one frame can paint: the notch's own
/// shape plus the shadow, flare and border glow around it, every pod and split
/// segment, and the open menu card.
///
/// Errs wide on purpose. Under-damaging leaves last frame's pixels on screen;
/// over-damaging only costs a few wasted rows.
pub(super) fn frame_bounds(shape: &NotchShape, scene: &Scene, menu: Option<Rect>) -> Rect {
    let mut bounds = Rect::new(
        shape.left - SHADOW_SLACK,
        // The notch hangs off the top edge; nothing is painted above it.
        0.0,
        shape.right + SHADOW_SLACK,
        shape.bottom + SHADOW_SLACK,
    );

    for pod in scene.pods.iter().flatten() {
        let pod_shape = &pod.shape;
        let pod_rect = Rect::new(
            pod_shape.left,
            pod_shape.top,
            pod_shape.right,
            pod_shape.bottom,
        );
        bounds = union_bounds(bounds, inflate_bounds(pod_rect, SATELLITE_SLACK));
    }

    for segment in scene.segments.iter().flatten() {
        // Split segments share the pill's vertical extent and sit inside its
        // horizontal span; only their shadow reaches past it.
        let segment_rect = Rect::new(segment.left, shape.top, segment.right, shape.bottom);
        bounds = union_bounds(bounds, inflate_bounds(segment_rect, SATELLITE_SLACK));
    }

    if let Some(menu) = menu {
        bounds = union_bounds(bounds, inflate_bounds(menu, SATELLITE_SLACK));
    }

    bounds
}

pub(super) fn inflate_bounds(rect: Rect, slack: f32) -> Rect {
    Rect::new(
        rect.left - slack,
        rect.top - slack,
        rect.right + slack,
        rect.bottom + slack,
    )
}

pub(super) fn union_bounds(a: Rect, b: Rect) -> Rect {
    Rect::new(
        a.left.min(b.left),
        a.top.min(b.top),
        a.right.max(b.right),
        a.bottom.max(b.bottom),
    )
}

/// Converts a frame's logical bounds into a `damage_buffer` rect in buffer
/// pixels and returns it together with this frame's own bounds, ready to be
/// stored as the previous frame for the next call.
///
/// The union with `prev_px` is what makes shrinking content disappear: a menu
/// that just closed or a pill that just collapsed has to repaint the area it
/// used to cover, or the compositor keeps showing it. Everything is clamped to
/// the buffer, and `force_full` (first frame, resized buffer, a fullscreen
/// transition) simply damages all of it.
pub(super) fn compute_frame_damage_px(
    logical_bounds: Rect,
    prev_px: Option<DamagePx>,
    scale: i32,
    buf_w: u32,
    buf_h: u32,
    force_full: bool,
) -> (DamagePx, Option<DamagePx>) {
    let full = (0, 0, buf_w.max(1) as i32, buf_h.max(1) as i32);
    let scale = scale.max(1) as f32;
    let current = pixel_bounds(logical_bounds, scale);

    if force_full {
        return (full, current);
    }
    let Some(current) = current else {
        // Nothing was painted, so nothing needs to change. Wayland has no
        // "damage nothing", so damage the smallest legal rect instead of the
        // whole buffer.
        return ((0, 0, 1, 1), None);
    };

    let union = match prev_px {
        Some(prev) => union_px(current, prev),
        None => current,
    };
    match clamp_px(union, buf_w, buf_h) {
        Some(damage) => (damage, Some(current)),
        None => (full, Some(current)),
    }
}

/// Rounds a logical rect out to whole pixels, `None` when it is empty.
pub(super) fn pixel_bounds(bounds: Rect, scale: f32) -> Option<DamagePx> {
    let x0 = (bounds.left * scale).floor() as i32;
    let y0 = (bounds.top * scale).floor() as i32;
    let x1 = (bounds.right * scale).ceil() as i32;
    let y1 = (bounds.bottom * scale).ceil() as i32;
    let (w, h) = (x1 - x0, y1 - y0);
    if w <= 0 || h <= 0 {
        None
    } else {
        Some((x0, y0, w, h))
    }
}

pub(super) fn union_px(a: DamagePx, b: DamagePx) -> DamagePx {
    let x0 = a.0.min(b.0);
    let y0 = a.1.min(b.1);
    let x1 = (a.0 + a.2).max(b.0 + b.2);
    let y1 = (a.1 + a.3).max(b.1 + b.3);
    (x0, y0, x1 - x0, y1 - y0)
}

pub(super) fn clamp_px(rect: DamagePx, buf_w: u32, buf_h: u32) -> Option<DamagePx> {
    let x0 = rect.0.max(0);
    let y0 = rect.1.max(0);
    let x1 = (rect.0 + rect.2).min(buf_w as i32);
    let y1 = (rect.1 + rect.3).min(buf_h as i32);
    if x1 <= x0 || y1 <= y0 {
        None
    } else {
        Some((x0, y0, x1 - x0, y1 - y0))
    }
}
