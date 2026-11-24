//! When the notch folds itself away, and what is left behind.
//!
//! Two things can make the notch get out of the way: a full-screen window on
//! its monitor, or any window frame coming close to it. Both end the same way
//! — the whole silhouette squashes into a small tab on the screen edge, with a
//! tab that stays visible and clickable so the notch is never lost.
//!
//! This module is the decision and the mapping only: what to fold for, what
//! the handle looks like, and where the silhouette ends up. Drawing, window
//! watching and input regions live in the platform backends.

use std::time::{Duration, Instant};

use crate::config::{AppConfig, RetractConfig};
use crate::notch::anim::{ease_in_out_cubic, ease_out_cubic, lerp, smoothstep};
use crate::notch::geom::NotchShape;
use crate::notch::layout::Rect;
use crate::notch::state::NotchState;
use crate::platform::Point;

// ---------------------------------------------------------------------------
// Decision
// ---------------------------------------------------------------------------

/// Why the notch is folded, if it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Fold {
    #[default]
    None,
    /// A full-screen window owns this monitor.
    Fullscreen,
    /// Another window's frame is on or next to the notch.
    Covered,
}

impl Fold {
    pub fn is_folded(self) -> bool {
        self != Fold::None
    }
}

/// Everything the fold decision is allowed to look at, gathered by the caller
/// so this stays a pure function.
#[derive(Debug, Clone, Copy, Default)]
pub struct Signals {
    /// A full-screen window is on this output. From the KWin script.
    pub fullscreen: bool,
    /// A window frame is close, after [`Coverage`]'s hysteresis.
    pub covered: bool,
    /// The cursor is on the notch, or on the tab while folded.
    pub hovered: bool,
    /// The user is working in the notch: pinned, menu open, typing, badge up.
    pub engaged: bool,
    /// A notification is showing.
    pub toast: bool,
    /// The session is locked.
    pub locked: bool,
    pub expand: f32,
    /// `input.hover_in_fullscreen`: may hover reveal the notch over a
    /// full-screen app?
    pub allow_hover_fullscreen: bool,
}

/// What to do this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Decision {
    pub fold: Fold,
    /// A folded notch still opens when the cursor reaches the tab. False means
    /// only a click or the shortcut brings it back.
    pub hover_reveals: bool,
    /// Empty the surface entirely once folded (the old "hide in full-screen"
    /// behaviour, now animated and reachable by click).
    pub hidden: bool,
}

/// A fold never starts while the panel is still visibly open; the caller
/// closes it first, then folds. Below this the panel reads as shut.
const PANEL_OPEN_EPS: f32 = 0.08;

/// Decide whether to fold. The rules are ordered, and the first one that
/// matches wins: the user's own actions always beat the desktop's.
pub fn decide(cfg: &RetractConfig, s: Signals) -> Decision {
    // A locked session shows nothing to fold for, and the pollers are stopped
    // anyway.
    if s.locked {
        return Decision::default();
    }
    // Pinned panel, open menu, inline edit, or the click-through badge: the
    // user is reading or typing in the notch, so swallowing it would eat the
    // work. Folding resumes as soon as they are done.
    if s.engaged {
        return Decision::default();
    }
    // A toast is content. Let it be read, then fold again.
    if s.toast && cfg.peek_on_toast {
        return Decision::default();
    }
    // Folding an open panel would yank it out from under the cursor. The
    // caller closes it first (its own collapse delay); the next pass folds.
    if s.expand >= PANEL_OPEN_EPS {
        return Decision::default();
    }

    if s.fullscreen && cfg.in_fullscreen {
        // Hover only reveals when the user allows it over a full-screen app.
        // While the cursor is on the tab, the reveal is on regardless: that is
        // exactly the state that lets a folded handle be opened at all. Hover
        // never cancels the fold itself — dropping the fold there would make
        // the tab flicker in and out as the cursor crosses it.
        let hover_reveals = s.allow_hover_fullscreen || s.hovered;
        return Decision {
            fold: Fold::Fullscreen,
            hover_reveals,
            hidden: !hover_reveals,
        };
    }
    if s.covered && cfg.near_windows {
        return Decision {
            fold: Fold::Covered,
            // A window can slide off again at any moment, and a tab that needs
            // a click every time would be worse than the notch it replaced.
            hover_reveals: true,
            hidden: false,
        };
    }

    Decision::default()
}

// ---------------------------------------------------------------------------
// Window coverage hysteresis
// ---------------------------------------------------------------------------

/// Continuous seconds of overlap before the notch admits it is covered.
const COVER_SETTLE: Duration = Duration::from_millis(250);
/// Continuous seconds of clear space before it lets go again.
const COVER_RELEASE: Duration = Duration::from_millis(120);

/// Wall-clock hysteresis for window coverage.
///
/// Dragging a window across the notch fires hundreds of geometry changes a
/// second. Without two gates — one to admit, one to release, both a little
/// apart in space and time — the notch would flap. The bands are the caller's
/// job (see [`Coverage::sample`]): enter at `margin_px`, leave at twice that.
#[derive(Debug, Clone, Copy, Default)]
pub struct Coverage {
    covered: bool,
    /// When the pending flip was first seen.
    since: Option<Instant>,
    /// A flip is being timed right now.
    pending: bool,
}

impl Coverage {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Feed one frame's overlap bit and get the settled state back.
    ///
    /// `hit` should already fold both spatial bands into one answer: the enter
    /// test while unfolded, the wider hold test while folded.
    pub fn update(&mut self, now: Instant, hit: bool, cfg: &RetractConfig) -> bool {
        if !cfg.near_windows {
            // The watcher may still be running for the Settings readout, but
            // with the feature off there is nothing to wait for.
            self.reset();
            return false;
        }

        if hit == self.covered {
            self.since = None;
            self.pending = false;
            return self.covered;
        }

        let wait = if self.covered {
            COVER_RELEASE
        } else {
            COVER_SETTLE
        };
        match self.since {
            Some(since) if now.saturating_duration_since(since) >= wait => {
                self.covered = hit;
                self.since = None;
                self.pending = false;
            }
            Some(_) => self.pending = true,
            None => {
                self.since = Some(now);
                self.pending = true;
            }
        }
        self.covered
    }

    /// Feed the two spatial bands at once: enter at the configured margin,
    /// release at twice it. A window has to be clearly gone before the notch
    /// unfolds, and clearly present before it folds.
    pub fn sample(
        &mut self,
        now: Instant,
        notch: (f64, f64, f64, f64),
        windows: &[(f64, f64, f64, f64)],
        cfg: &RetractConfig,
    ) -> bool {
        let margin = cfg.margin_px_f32() as f64;
        let hit = if self.covered {
            intersects_any(notch, windows, margin * 2.0)
        } else {
            intersects_any(notch, windows, margin)
        };
        self.update(now, hit, cfg)
    }

    pub fn is_covered(&self) -> bool {
        self.covered
    }

    /// A flip is being waited out; the frame loop has to keep ticking until it
    /// lands, or the notch would fold only on the next mouse move.
    pub fn is_settling(&self) -> bool {
        self.pending
    }
}

/// True when any window rect (`x, y, w, h`, logical global px) overlaps the
/// notch rect grown by `margin` on every side.
pub fn intersects_any(
    notch: (f64, f64, f64, f64),
    windows: &[(f64, f64, f64, f64)],
    margin: f64,
) -> bool {
    let (x, y, w, h) = notch;
    let margin = margin.max(0.0);
    let (left, top) = (x - margin, y - margin);
    let (right, bottom) = (x + w + margin, y + h + margin);

    windows.iter().any(|&(wx, wy, ww, wh)| {
        ww > 0.0 && wh > 0.0 && wx < right && wx + ww > left && wy < bottom && wy + wh > top
    })
}

// ---------------------------------------------------------------------------
// What the painter and the input region see
// ---------------------------------------------------------------------------

/// Content fades out completely by here: by the time the silhouette is a line
/// there is not a single stretched glyph left (plan §4.3).
const FRAME_FADE: (f32, f32) = (0.10, 0.78);
/// The tab only appears once the silhouette is nearly there, so it reads as
/// "the notch became this", not as a second thing fading in over it.
const HANDLE_FADE: (f32, f32) = (0.55, 1.0);
/// Where the accent seam under the tab starts appearing.
const SEAM_EDGE: f32 = 0.30;
/// How strong the accent seam gets once the fold has landed. It is the only
/// thing marking the tab on a dark title bar, so it carries the tab: at the
/// old 0.45 the tab was invisible on the very windows that cause a fold.
const SEAM_ALPHA: f32 = 0.9;

/// How much wider and taller the tab gets while the cursor is on it.
const WAKE_WIDE: f32 = 28.0;
const WAKE_TALL: f32 = 4.0;
/// Floor and ceiling of the tab, in logical px. Below the floor it is not
/// hittable; above the ceiling it stops reading as a leftover of the notch.
const HANDLE_MIN_W: f32 = 64.0;
const HANDLE_MAX_W: f32 = 220.0;
const HANDLE_MIN_H: f32 = 4.0;
const HANDLE_MAX_H: f32 = 12.0;
/// Squash floors: even mid-flight, the silhouette stays wide and low enough to
/// be picked up by the eye (and by damage calculation).
const MIN_SCALE_X: f32 = 0.12;
const MIN_SCALE_Y: f32 = 0.02;

/// Anything under this is not moving enough to bother repainting for.
const MOTION_EPS: f32 = 0.001;
/// The tab is not there at all under this.
const HANDLE_EPS: f32 = 0.004;

/// Everything the painter, the input region and the damage rect need for the
/// fold, in one place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetractView {
    /// Spring value, 0 = untouched silhouette, 1 = folded into the tab.
    pub amount: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    /// The point the squash pulls towards: the notch's top centre.
    pub anchor: Point,
    pub frame_alpha: f32,
    pub handle_alpha: f32,
    /// Accent glint along the tab's bottom edge, 0..1.
    pub seam: f32,
    /// One-shot reveal ring, 0..1.
    pub bloom: f32,
    /// The visible tab, in logical px.
    pub handle: Rect,
    /// Silhouette to use for input regions, hit testing and damage.
    pub visual: NotchShape,
}

impl RetractView {
    /// The unfolded view: nothing to composite, no tab.
    pub fn off(shape: NotchShape) -> Self {
        let centre = (shape.left + shape.right) * 0.5;
        Self {
            amount: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            anchor: Point::new(centre, shape.top),
            frame_alpha: 1.0,
            handle_alpha: 0.0,
            seam: 0.0,
            bloom: 0.0,
            handle: Rect::new(centre, shape.top, centre, shape.top),
            visual: shape,
        }
    }

    /// Nothing to composite and no tab on screen.
    pub fn is_idle(&self) -> bool {
        !self.animating() && self.handle_alpha <= HANDLE_EPS
    }

    /// The fold or the bloom is still moving, so the frame loop must keep
    /// going. At rest — fully open or fully folded — this is false and the
    /// notch goes back to zero repaints a second.
    pub fn animating(&self) -> bool {
        (self.amount > MOTION_EPS && self.amount < 1.0 - MOTION_EPS) || self.bloom > MOTION_EPS
    }
}

/// Map the fold springs onto what the painter needs (plan §4.3).
pub fn view(cfg: &AppConfig, state: &NotchState, shape: &NotchShape) -> RetractView {
    let rc = &cfg.notch.retract;
    let amount = state.retract.value.clamp(0.0, 1.0);
    let wake = state.wake.value.clamp(0.0, 1.0);
    let width = shape.width();
    let height = shape.height();
    let centre = (shape.left + shape.right) * 0.5;

    let (handle_w, handle_h) = handle_size(rc, width, wake);
    let (sx_target, sy_target) = squash_targets(handle_w, handle_h, width, height);

    let gather = ease_in_out_cubic(amount);
    let sink = ease_out_cubic(amount);
    let scale_x = lerp(1.0, sx_target, gather);
    let scale_y = lerp(1.0, sy_target, sink);

    let frame_alpha = 1.0 - smoothstep(FRAME_FADE.0, FRAME_FADE.1, amount);
    let handle_alpha = smoothstep(HANDLE_FADE.0, HANDLE_FADE.1, amount);
    let seam = SEAM_ALPHA * smoothstep(SEAM_EDGE, 1.0, amount);

    let top = shape.top;
    let visual_height = (height * scale_y).max(1.0);
    let visual_width = width * scale_x;
    let visual = NotchShape {
        left: centre - visual_width * 0.5,
        right: centre + visual_width * 0.5,
        top,
        bottom: top + visual_height,
        // A tab tucked under the screen edge has no top corners; a detached
        // notch keeps its capsule top so it still looks like a floating pill.
        radius_top: if shape.radius_top > 0.0 {
            lerp(shape.radius_top, visual_height * 0.5, sink)
        } else {
            0.0
        },
        // Lerped rather than switched outright: at amount 0 this has to be
        // the live silhouette pixel for pixel (a fused, flared panel included),
        // and only then become the round tab. Swapping the radius at t=0 would
        // pop the panel's corners by tens of pixels on the first frame.
        radius_bottom: lerp(shape.radius_bottom, visual_height * 0.5, sink),
        flare: shape.flare * (1.0 - sink),
    };

    RetractView {
        amount,
        scale_x,
        scale_y,
        anchor: Point::new(centre, shape.top),
        frame_alpha,
        handle_alpha,
        seam,
        bloom: state.bloom.clamp(0.0, 1.0),
        handle: Rect::new(
            centre - handle_w * 0.5,
            top,
            centre + handle_w * 0.5,
            top + handle_h,
        ),
        visual,
    }
}

// ---------------------------------------------------------------------------
// Frame reach: what the damage rect has to cover
// ---------------------------------------------------------------------------

/// How far the reveal halo reaches past the tab (`handle.height()/2 + 8` in the
/// painter plus its soft edge).
pub const HALO_REACH: f32 = 18.0;

/// Everywhere the current frame can have painted, given the un-squashed frame.
///
/// The fold composites content *into* `base`, so the union of the two is a
/// superset of anything on screen — which is exactly what the damage rect needs.
/// Using the squashed silhouette alone was the ghost-pixel bug: pixels painted
/// before the fold (pods, a toast) were never overwritten.
pub fn frame_reach(base: Rect, view: &RetractView) -> Rect {
    // Unfolded, the frame is the base frame; widening here would hand the
    // compositor damage for area nothing ever draws in.
    if view.amount == 0.0 {
        return base;
    }
    let handle = inflate(view.handle, HALO_REACH);
    let visual = Rect::new(
        view.visual.left,
        view.visual.top,
        view.visual.right,
        view.visual.bottom,
    );
    union(union(base, handle), visual)
}

/// Grown by `by` on every side (the inverse of [`Rect::inset`]'s shrink).
fn inflate(rect: Rect, by: f32) -> Rect {
    rect.inset(-by, -by)
}

/// Smallest rect containing both. Kept local to this module: the damage union is
/// the only caller and `layout::Rect` has no opinion about empty rects.
fn union(a: Rect, b: Rect) -> Rect {
    Rect::new(
        a.left.min(b.left),
        a.top.min(b.top),
        a.right.max(b.right),
        a.bottom.max(b.bottom),
    )
}

/// The tab's size this frame. `wake` grows it a little while hovered, so the
/// tab answers the cursor without the fold itself moving.
fn handle_size(rc: &RetractConfig, notch_width: f32, wake: f32) -> (f32, f32) {
    // The tab can never be wider than the notch it came out of.
    let ceiling = notch_width.clamp(HANDLE_MIN_W, HANDLE_MAX_W);
    let width = (rc.handle_width as f32 + WAKE_WIDE * wake).clamp(HANDLE_MIN_W, ceiling);
    let height = (rc.handle_height as f32 + WAKE_TALL * wake).clamp(HANDLE_MIN_H, HANDLE_MAX_H);
    (width, height)
}

/// Squash factors that land the silhouette exactly on the tab.
fn squash_targets(handle_w: f32, handle_h: f32, notch_width: f32, notch_height: f32) -> (f32, f32) {
    // A degenerate shape (a monitor reported as zero wide) must not divide by
    // zero; the unfold default is the only safe answer there.
    let sx = if notch_width > 0.0 {
        (handle_w / notch_width).clamp(MIN_SCALE_X, 1.0)
    } else {
        1.0
    };
    let sy = if notch_height > 0.0 {
        (handle_h / notch_height).clamp(MIN_SCALE_Y, 1.0)
    } else {
        1.0
    };
    (sx, sy)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> AppConfig {
        AppConfig::default()
    }

    fn signals() -> Signals {
        Signals {
            expand: 0.0,
            ..Signals::default()
        }
    }

    fn shape(left: f32, right: f32) -> NotchShape {
        NotchShape {
            left,
            top: 0.0,
            right,
            bottom: 34.0,
            radius_top: 0.0,
            radius_bottom: 17.0,
            flare: 16.0,
        }
    }

    /// A detached pill: no flare, capsule corners.
    fn pill(left: f32, right: f32) -> NotchShape {
        NotchShape {
            left,
            top: 8.0,
            right,
            bottom: 42.0,
            radius_top: 17.0,
            radius_bottom: 17.0,
            flare: 0.0,
        }
    }

    fn folded_state(cfg: &AppConfig, amount: f32) -> NotchState {
        let mut state = NotchState::new(cfg);
        state.retract.set(amount);
        state
    }

    #[test]
    fn a_fullscreen_app_folds_only_when_the_setting_allows_it() {
        let mut rc = RetractConfig::default();
        let full = Signals {
            fullscreen: true,
            ..signals()
        };

        let decision = decide(&rc, full);
        assert_eq!(decision.fold, Fold::Fullscreen);
        assert!(decision.fold.is_folded());
        // Venu's own default keeps hover out of full-screen apps, so the tab
        // is folded but not revealed by hover; it stays clickable.
        assert!(!decision.hover_reveals);
        assert!(decision.hidden);

        rc.in_fullscreen = false;
        assert_eq!(decide(&rc, full).fold, Fold::None);

        // Full-screen off, covered on: the near-window rule still works.
        let covered = Signals {
            covered: true,
            ..signals()
        };
        assert_eq!(decide(&rc, covered).fold, Fold::Covered);
        rc.near_windows = false;
        assert_eq!(decide(&rc, covered).fold, Fold::None);
    }

    #[test]
    fn a_near_window_folds_and_hysteresis_prevents_flapping() {
        let rc = RetractConfig::default();
        let notch = (0.0, 0.0, 188.0, 34.0);
        let mut coverage = Coverage::default();
        let t0 = Instant::now();
        let ms = Duration::from_millis;

        // A window whose frame sits 6 px under the notch (margin 16).
        let near = [(40.0, 40.0, 200.0, 100.0)];
        assert!(!coverage.sample(t0, notch, &near, &rc), "not settled yet");
        assert!(coverage.is_settling());
        assert!(!coverage.sample(t0 + ms(200), notch, &near, &rc));
        assert!(
            coverage.sample(t0 + ms(260), notch, &near, &rc),
            "250 ms of overlap folds it"
        );
        assert!(coverage.is_covered());
        assert!(!coverage.is_settling());

        // It slides 24 px away: still inside the 32 px release band, so the
        // notch stays folded instead of unfolding and refolding.
        let sliding = [(40.0, 58.0, 200.0, 100.0)];
        for step in 0..10 {
            assert!(coverage.sample(t0 + ms(300 + step * 50), notch, &sliding, &rc));
        }

        // Gone for good: it stays folded through the 120 ms release delay.
        let gone = [(40.0, 120.0, 200.0, 100.0)];
        let left = t0 + ms(900);
        assert!(coverage.sample(left, notch, &gone, &rc));
        assert!(coverage.sample(left + ms(110), notch, &gone, &rc));
        assert!(
            !coverage.sample(left + ms(130), notch, &gone, &rc),
            "120 ms of clear space releases it"
        );
        assert!(!coverage.is_covered());

        // Flapping in and out every few frames never settles either way.
        let mut flapping = Coverage::default();
        for step in 0..40 {
            let hit = if step % 2 == 0 { &near } else { &gone };
            let now = t0 + ms(step * 60);
            assert!(!flapping.sample(now, notch, hit, &rc));
        }
        assert!(!flapping.is_covered());

        // The feature switched off drops the fold at once.
        let mut off = Coverage::default();
        assert!(!off.sample(t0, notch, &near, &rc));
        assert!(off.sample(t0 + ms(300), notch, &near, &rc));
        let mut no_watch = rc.clone();
        no_watch.near_windows = false;
        assert!(!off.sample(t0 + ms(320), notch, &near, &no_watch));
    }

    #[test]
    fn hover_pin_menu_edit_and_toast_all_veto_the_fold() {
        let rc = RetractConfig::default();
        let full = Signals {
            fullscreen: true,
            ..signals()
        };

        // The user's own work wins over the desktop's state: pinned, menu
        // open, inline edit and the click-through badge all arrive as
        // `engaged`.
        let engaged = Signals {
            engaged: true,
            ..full
        };
        assert_eq!(decide(&rc, engaged).fold, Fold::None);
        let with_toast = Signals {
            toast: true,
            ..full
        };
        assert_eq!(decide(&rc, with_toast).fold, Fold::None);

        // With peeking off, a toast does not hold the notch open.
        let mut quiet = rc.clone();
        quiet.peek_on_toast = false;
        assert_eq!(decide(&quiet, with_toast).fold, Fold::Fullscreen);

        // A folded tab still reports the fold while hovered: that is the state
        // that lets hover open it, and dropping the fold there would make the
        // tab flicker as the cursor crosses it.
        let hovered = Signals {
            hovered: true,
            ..full
        };
        let decision = decide(&rc, hovered);
        assert_eq!(decision.fold, Fold::Fullscreen);
        assert!(decision.hover_reveals);
        assert!(!decision.hidden);
    }

    #[test]
    fn a_locked_session_never_folds() {
        let rc = RetractConfig::default();
        let s = Signals {
            locked: true,
            fullscreen: true,
            covered: true,
            toast: true,
            ..signals()
        };
        let decision = decide(&rc, s);
        assert_eq!(decision.fold, Fold::None);
        assert!(!decision.hidden && !decision.hover_reveals);
    }

    #[test]
    fn the_fold_starts_only_once_the_panel_has_closed() {
        let rc = RetractConfig::default();
        let full = Signals {
            fullscreen: true,
            ..signals()
        };

        for expand in [0.08, 0.3, 1.0] {
            let s = Signals { expand, ..full };
            assert_eq!(decide(&rc, s).fold, Fold::None, "expand {expand}");
        }
        for expand in [0.0, 0.02, 0.079] {
            let s = Signals { expand, ..full };
            assert_eq!(
                decide(&rc, s).fold,
                Fold::Fullscreen,
                "expand {expand} is closed enough"
            );
        }
    }

    #[test]
    fn hidden_mode_needs_fullscreen_and_no_hover_reveal() {
        let rc = RetractConfig::default();
        let shielded = Signals {
            fullscreen: true,
            allow_hover_fullscreen: false,
            ..signals()
        };
        let decision = decide(&rc, shielded);
        assert_eq!(decision.fold, Fold::Fullscreen);
        assert!(!decision.hover_reveals);
        assert!(decision.hidden, "the old hide-in-fullscreen behaviour");

        // With hover allowed, the tab stays: the notch is reachable.
        let reachable = Signals {
            allow_hover_fullscreen: true,
            ..shielded
        };
        assert!(!decide(&rc, reachable).hidden);

        // A near window is never hidden, whatever the hover setting says.
        let covered = Signals {
            covered: true,
            fullscreen: false,
            expand: 0.0,
            ..shielded
        };
        let decision = decide(&rc, covered);
        assert_eq!(decision.fold, Fold::Covered);
        assert!(decision.hover_reveals);
        assert!(!decision.hidden);

        // Hover over the folded tab is a reveal, so the surface stays.
        let hovered = Signals {
            hovered: true,
            ..shielded
        };
        assert!(!decide(&rc, hovered).hidden);
    }

    #[test]
    fn the_handle_sits_on_the_notch_centre_for_every_alignment() {
        let cfg = cfg();
        let state = folded_state(&cfg, 1.0);
        let cases = [
            (0.0, 188.0),     // left-aligned on its output
            (606.0, 794.0),   // centred
            (1212.0, 1400.0), // right-aligned
        ];
        for (left, right) in cases {
            let s = shape(left, right);
            let view = view(&cfg, &state, &s);
            let centre = (left + right) * 0.5;
            assert!((view.anchor.x - centre).abs() < 1e-4);
            assert_eq!(view.anchor.y, s.top);
            assert!((view.handle.left + view.handle.right) * 0.5 == centre);
            assert_eq!(view.handle.top, s.top);
            assert!((view.visual.left + view.visual.right) * 0.5 == centre);
            assert_eq!(view.visual.top, s.top);
        }

        // A detached pill hangs from its own top edge, not the screen's.
        let detached = pill(300.0, 488.0);
        let view = view(&cfg, &state, &detached);
        assert_eq!(view.handle.top, detached.top);
        assert_eq!(view.anchor.y, detached.top);
        assert!(
            view.visual.radius_top > 0.0,
            "a floating pill keeps a round top"
        );
    }

    #[test]
    fn the_squash_scale_lands_exactly_on_the_handle_size() {
        let cfg = cfg();
        let s = shape(0.0, 188.0);
        let folded = view(&cfg, &folded_state(&cfg, 1.0), &s);

        let (want_w, want_h) = cfg.notch.retract.handle_size();
        assert!((folded.scale_x - want_w / s.width()).abs() < 1e-4);
        assert!((folded.scale_y - want_h / s.height()).abs() < 1e-4);
        // The silhouette and the tab agree, which is what lets the handle be
        // hit-tested with the same rect the painter fills.
        assert!((folded.visual.width() - folded.handle.width()).abs() < 1e-3);
        assert!((folded.visual.height() - folded.handle.height()).abs() < 1e-3);
        assert_eq!(
            folded.visual.flare, 0.0,
            "a squash drops the fused shoulders"
        );
        assert!((folded.visual.radius_bottom - folded.visual.height() * 0.5).abs() < 1e-4);

        // Waking the tab grows it, and the silhouette follows.
        let mut awake = folded_state(&cfg, 1.0);
        awake.wake.set(1.0);
        let grown = view(&cfg, &awake, &s);
        assert!(grown.handle.width() > folded.handle.width());
        assert!(grown.handle.width() <= HANDLE_MAX_W);
        assert!(grown.handle.height() > folded.handle.height());
        assert!(grown.handle.height() <= HANDLE_MAX_H);
        assert!((grown.visual.width() - grown.handle.width()).abs() < 1e-3);
    }

    #[test]
    fn the_content_is_invisible_before_the_silhouette_becomes_a_line() {
        let cfg = cfg();
        let s = shape(0.0, 188.0);

        // Table 4.3: alpha is exactly zero at the far edge of its fade.
        let gone = view(&cfg, &folded_state(&cfg, 0.78), &s);
        assert_eq!(gone.frame_alpha, 0.0, "no ghost text at 0.78");
        let tab_only = view(&cfg, &folded_state(&cfg, 0.55), &s);
        assert_eq!(tab_only.handle_alpha, 0.0, "the tab is not there yet");

        // Fully folded: content gone, tab solid, seam visible.
        let folded = view(&cfg, &folded_state(&cfg, 1.0), &s);
        assert_eq!(folded.frame_alpha, 0.0);
        assert_eq!(folded.handle_alpha, 1.0);
        assert!((folded.seam - SEAM_ALPHA).abs() < 1e-6);

        // Content never outlives the shape, and the tab never leads it.
        let mut previous_frame = f32::INFINITY;
        let mut previous_handle = -1.0;
        for step in 0..=100 {
            let v = view(&cfg, &folded_state(&cfg, step as f32 / 100.0), &s);
            assert!(v.frame_alpha <= previous_frame + 1e-6);
            assert!(v.handle_alpha >= previous_handle - 1e-6);
            previous_frame = v.frame_alpha;
            previous_handle = v.handle_alpha;
        }
    }

    #[test]
    fn a_zero_fold_view_is_pixel_identical_to_the_shape() {
        let cfg = cfg();
        let state = NotchState::new(&cfg);

        for s in [shape(606.0, 794.0), pill(300.0, 488.0)] {
            let view = view(&cfg, &state, &s);
            assert_eq!(view.amount, 0.0);
            assert_eq!(view.scale_x, 1.0);
            assert_eq!(view.scale_y, 1.0);
            assert_eq!(view.visual, s, "the silhouette is the notch itself");
            assert_eq!(view.frame_alpha, 1.0);
            assert!(view.is_idle());

            // The explicit "off" view agrees with the mapping.
            let off = RetractView::off(s);
            assert_eq!(off.visual, s);
            assert_eq!(off.anchor, view.anchor);
            assert_eq!(off.handle_alpha, 0.0);
            assert!(off.is_idle());
            assert!(!off.animating());
        }
    }

    #[test]
    fn reduce_motion_snaps_instead_of_squashing() {
        let s = shape(0.0, 188.0);

        // Animation switched off in Settings.
        let mut still = cfg();
        still.notch.retract.animate = false;
        let mut snapping = NotchState::new(&still);
        snapping.set_fold(Fold::Fullscreen);
        snapping.retract_tick(&still, false, 1.0 / 60.0);
        assert_eq!(snapping.retract.value, 1.0, "no in-between frames");
        assert_eq!(snapping.bloom, 0.0);
        assert_eq!(view(&still, &snapping, &s).amount, 1.0);

        // The desktop asks for reduced motion instead.
        let mut following = cfg();
        following.notch.retract.follow_system_motion = true;
        let mut reduced = NotchState::new(&following);
        reduced.motion_factor = 0.0;
        assert!(reduced.motion_reduced());
        reduced.set_fold(Fold::Fullscreen);
        reduced.retract_tick(&following, true, 1.0 / 60.0);
        assert_eq!(reduced.retract.value, 1.0);
        assert_eq!(reduced.wake.value, 0.0, "the tab does not grow either");

        // With motion allowed, the same tick barely moves it.
        let mut moving = NotchState::new(&following);
        moving.motion_factor = 1.0;
        assert!(!moving.motion_reduced());
        moving.set_fold(Fold::Fullscreen);
        moving.retract_tick(&following, false, 1.0 / 60.0);
        assert!(moving.retract.value > 0.0 && moving.retract.value < 0.5);

        // A config that no longer follows the system setting ignores it.
        let mut pinned = following.clone();
        pinned.notch.retract.follow_system_motion = false;
        let mut state = NotchState::new(&pinned);
        state.motion_factor = 0.0;
        state.set_fold(Fold::Fullscreen);
        state.retract_tick(&pinned, false, 1.0 / 60.0);
        assert!(state.retract.value < 1.0, "the animation still runs");
    }

    #[test]
    fn intersecting_windows_respect_the_margin() {
        let notch = (100.0, 0.0, 200.0, 34.0);

        // 6 px under the notch: inside an 8 px margin, outside a 4 px one.
        let below = [(150.0, 40.0, 120.0, 80.0)];
        assert!(!intersects_any(notch, &below, 0.0));
        assert!(!intersects_any(notch, &below, 4.0));
        assert!(intersects_any(notch, &below, 8.0));

        // Exactly on the grown edge does not count as overlapping.
        let touching = [(150.0, 42.0, 120.0, 80.0)];
        assert!(!intersects_any(notch, &touching, 8.0));
        assert!(intersects_any(notch, &touching, 8.5));

        // Overlapping the notch itself counts at any margin.
        let over = [(120.0, 10.0, 60.0, 20.0)];
        assert!(intersects_any(notch, &over, 0.0));

        // Off to the side, well clear.
        let beside = [(600.0, 0.0, 200.0, 34.0)];
        assert!(!intersects_any(notch, &beside, 96.0));

        // Zero-area windows are ignored: a dock collapsed to nothing is not a
        // reason to fold.
        let empty = [(150.0, 20.0, 0.0, 0.0)];
        assert!(!intersects_any(notch, &empty, 96.0));
        assert!(!intersects_any(notch, &[], 96.0));
    }

    /// Edge-inclusive containment, the same convention [`Rect::contains`] uses.
    fn encloses(outer: Rect, inner: Rect) -> bool {
        inner.left >= outer.left
            && inner.top >= outer.top
            && inner.right <= outer.right
            && inner.bottom <= outer.bottom
    }

    fn bounds(shape: &NotchShape) -> Rect {
        Rect::new(shape.left, shape.top, shape.right, shape.bottom)
    }

    #[test]
    fn the_frame_reach_covers_the_tab_and_the_unfolding_frame() {
        let cfg = cfg();
        let s = shape(0.0, 188.0);
        let base = bounds(&s);

        // Mid-fold the tab is growing and the silhouette is shrinking; the
        // damage rect has to hold both, whatever the spring happens to be.
        for amount in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let v = view(&cfg, &folded_state(&cfg, amount), &s);
            let reach = frame_reach(base, &v);
            assert!(encloses(reach, base), "base at {amount}");
            assert!(encloses(reach, v.handle), "tab at {amount}");
            assert!(encloses(reach, bounds(&v.visual)), "silhouette at {amount}");
        }
    }

    #[test]
    fn a_pod_outside_the_squashed_silhouette_is_still_reached() {
        let cfg = cfg();
        let s = shape(0.0, 188.0);
        // The real frame is wider than the slab: the media pod buds out of the
        // right shoulder, so the un-squashed frame owns that area too.
        let pod = Rect::new(196.0, 4.0, 300.0, 60.0);
        let base = Rect::new(s.left, s.top, pod.right, pod.bottom);

        let folded = view(&cfg, &folded_state(&cfg, 1.0), &s);
        assert!(
            !encloses(bounds(&folded.visual), pod),
            "the squashed silhouette alone is exactly the ghost-pixel bug"
        );
        let reach = frame_reach(base, &folded);
        assert!(encloses(reach, pod), "the pod must stay in the damage rect");
        assert!(encloses(reach, folded.handle));
    }

    #[test]
    fn an_unfolded_view_returns_the_base_rect_unchanged() {
        let cfg = cfg();
        let s = shape(0.0, 188.0);
        let base = Rect::new(s.left, s.top, 320.0, 72.0);

        let open = view(&cfg, &NotchState::new(&cfg), &s);
        assert_eq!(open.amount, 0.0);
        assert_eq!(frame_reach(base, &open), base);
        // The identity holds for the explicit off view as well.
        assert_eq!(frame_reach(base, &RetractView::off(s)), base);
    }
}
