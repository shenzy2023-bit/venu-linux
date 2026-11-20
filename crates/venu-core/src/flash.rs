//! Platform-independent FlashScreen timing, rotation, and animation math.
//!
//! Ported from `venu-src/src/flash/mod.rs` and `venu-src/src/flash/renderer.rs`.
//! Between flashes, [`FlashClock`] simply counts down; once a flash begins,
//! it steps through *entry animation → hold → exit animation* and then hides
//! again.

use crate::config::{FlashAnim, FlashConfig};

/// Which leg of the flash a frame belongs to, and how far into it (`0.0..=1.0`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FlashPhase {
    In(f32),
    Hold,
    Out(f32),
}

/// Snapshot of an active flash for a single frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlashFrameState {
    /// Seconds elapsed since this flash began.
    pub elapsed: f32,
    /// Rotation index for texts, images, and colours.
    pub turn: u32,
    /// Current animation phase (`In`, `Hold`, or `Out`).
    pub phase: FlashPhase,
    /// Normalized progress within the current phase (`0.0..=1.0`; `1.0` during `Hold`).
    pub anim_progress: f32,
}

/// Where a frame's content block sits: opacity, horizontal offset from centre,
/// and uniform scale around the block centre.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawParams {
    pub alpha: f32,
    pub offset_x: f32,
    pub scale: f32,
}

/// One flash currently in flight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlashState {
    pub elapsed: f32,
    pub turn: u32,
}

/// Pure-Rust timing and rotation state machine for FlashScreen.
#[derive(Debug, Clone, Default)]
pub struct FlashClock {
    showing: Option<FlashState>,
    /// Seconds until the next flash. `None` while disabled or mid-flash.
    countdown: Option<f32>,
    /// Flash counter incremented by 1 per flash; indexes texts, images, and colours.
    turn: u32,
}

impl FlashClock {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether a flash is currently visible on screen.
    pub fn is_active(&self) -> bool {
        self.showing.is_some()
    }

    /// Remaining seconds until the next scheduled flash, if any.
    pub fn countdown(&self) -> Option<f32> {
        self.countdown
    }

    /// Current rotation counter (the turn that will be used for the next flash).
    pub fn turn(&self) -> u32 {
        self.turn
    }

    /// Advance the clock by `dt` seconds.
    ///
    /// Returns `Some(FlashFrameState)` while a flash is active, or `None` when
    /// the overlay should remain hidden/unmapped.
    pub fn tick(
        &mut self,
        cfg: &FlashConfig,
        preview_requested: bool,
        dt: f32,
    ) -> Option<FlashFrameState> {
        let dt = dt.max(0.0);

        // With the master switch off, nothing is scheduled — except an active
        // flash (e.g. preview) finishes its full duration + exit animation,
        // and a new preview request can still start immediately.
        if !cfg.enabled && self.showing.is_none() {
            self.countdown = None;
            if !preview_requested {
                return None;
            }
        }

        let mut just_started = false;

        if preview_requested && self.showing.is_none() {
            self.begin();
            just_started = true;
        }

        if cfg.enabled && self.showing.is_none() {
            match self.countdown {
                None => self.countdown = Some(cfg.safe_interval()),
                Some(ref mut c) => {
                    // Shortening the interval should take effect within the
                    // new interval, not the old one.
                    if *c > cfg.safe_interval() {
                        *c = cfg.safe_interval();
                    }
                    *c -= dt;
                    if *c <= 0.0 {
                        self.begin();
                        just_started = true;
                    }
                }
            }
        }

        let show = self.showing.as_mut()?;

        if !just_started {
            show.elapsed += dt;
        }

        if show.elapsed >= cfg.safe_duration() + cfg.safe_anim_secs() {
            self.showing = None;
            self.countdown = if cfg.enabled {
                Some(cfg.safe_interval())
            } else {
                None
            };
            return None;
        }

        let phase = phase_of(show.elapsed, cfg);
        let anim_progress = match phase {
            FlashPhase::In(p) | FlashPhase::Out(p) => p,
            FlashPhase::Hold => 1.0,
        };

        Some(FlashFrameState {
            elapsed: show.elapsed,
            turn: show.turn,
            phase,
            anim_progress,
        })
    }

    fn begin(&mut self) {
        self.countdown = None;
        let turn = self.turn;
        self.turn = self.turn.wrapping_add(1);
        self.showing = Some(FlashState { elapsed: 0.0, turn });
    }
}

/// Determine which leg (`In`, `Hold`, or `Out`) `elapsed` falls into.
pub fn phase_of(elapsed: f32, cfg: &FlashConfig) -> FlashPhase {
    let hold = cfg.safe_duration();
    let anim = cfg.safe_anim_secs();
    if elapsed >= hold {
        FlashPhase::Out(((elapsed - hold) / anim).clamp(0.0, 1.0))
    } else if elapsed < anim {
        FlashPhase::In((elapsed / anim).clamp(0.0, 1.0))
    } else {
        FlashPhase::Hold
    }
}

/// Cubic ease-out: fast start, smooth deceleration into place.
pub fn ease_out(p: f32) -> f32 {
    1.0 - (1.0 - p).powi(3)
}

/// Cubic ease-in: slow start, smooth acceleration away.
pub fn ease_in(p: f32) -> f32 {
    p.powi(3)
}

/// Compute opacity, horizontal offset, and scale for a given animation style and phase.
pub fn draw_params(anim: FlashAnim, phase: FlashPhase, screen_w: f32, block_w: f32) -> DrawParams {
    let full = DrawParams {
        alpha: 1.0,
        offset_x: 0.0,
        scale: 1.0,
    };

    match anim {
        FlashAnim::SlideLeftToRight => {
            let travel = screen_w * 0.5 + block_w * 0.5;
            match phase {
                FlashPhase::In(p) => DrawParams {
                    offset_x: -(1.0 - ease_out(p)) * travel,
                    ..full
                },
                FlashPhase::Hold => full,
                FlashPhase::Out(p) => DrawParams {
                    offset_x: ease_in(p) * travel,
                    ..full
                },
            }
        }
        FlashAnim::SlideRightToLeft => {
            let travel = screen_w * 0.5 + block_w * 0.5;
            match phase {
                FlashPhase::In(p) => DrawParams {
                    offset_x: (1.0 - ease_out(p)) * travel,
                    ..full
                },
                FlashPhase::Hold => full,
                FlashPhase::Out(p) => DrawParams {
                    offset_x: -ease_in(p) * travel,
                    ..full
                },
            }
        }
        FlashAnim::ZoomCenter => match phase {
            FlashPhase::In(p) => {
                let e = ease_out(p);
                DrawParams {
                    alpha: e,
                    scale: 0.55 + 0.45 * e,
                    ..full
                }
            }
            FlashPhase::Hold => full,
            FlashPhase::Out(p) => DrawParams {
                alpha: 1.0 - p,
                scale: 1.0 - 0.3 * ease_in(p),
                ..full
            },
        },
        FlashAnim::Fade => match phase {
            FlashPhase::In(p) => DrawParams {
                alpha: ease_out(p),
                ..full
            },
            FlashPhase::Hold => full,
            FlashPhase::Out(p) => DrawParams {
                alpha: 1.0 - p,
                ..full
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_cfg() -> FlashConfig {
        FlashConfig {
            enabled: false,
            interval_secs: 30.0,
            duration_secs: 4.0,
            anim_speed_secs: 0.5,
            texts: vec!["One".into(), "Two".into(), "Three".into()],
            images: vec!["a.png".into(), "b.png".into()],
            text_colors: vec![
                [1.0, 0.0, 0.0, 1.0],
                [0.0, 1.0, 0.0, 1.0],
                [0.0, 0.0, 1.0, 1.0],
            ],
            ..FlashConfig::default()
        }
    }

    #[test]
    fn disabled_does_not_schedule_without_preview() {
        let cfg = test_cfg();
        let mut clock = FlashClock::new();
        assert!(clock.tick(&cfg, false, 100.0).is_none());
        assert!(!clock.is_active());
        assert_eq!(clock.countdown(), None);
        assert_eq!(clock.turn(), 0);
    }

    #[test]
    fn preview_runs_full_duration_even_when_disabled() {
        let cfg = test_cfg();
        let mut clock = FlashClock::new();

        // Start preview while disabled
        let f0 = clock.tick(&cfg, true, 0.016).expect("preview starts");
        assert_eq!(f0.turn, 0);
        assert_eq!(f0.elapsed, 0.0);
        assert_eq!(f0.phase, FlashPhase::In(0.0));
        assert!(clock.is_active());

        // Mid-entry
        let f1 = clock.tick(&cfg, false, 0.25).expect("entry active");
        assert_eq!(f1.phase, FlashPhase::In(0.5));

        // Hold
        let f2 = clock.tick(&cfg, false, 0.5).expect("hold active");
        assert_eq!(f2.phase, FlashPhase::Hold);

        // Exit (elapsed = 4.25 >= 4.0 hold, < 4.5 total)
        let f3 = clock.tick(&cfg, false, 3.5).expect("exit active");
        assert_eq!(f3.phase, FlashPhase::Out(0.5));

        // Finish (elapsed = 4.5 >= 4.0 + 0.5)
        assert!(clock.tick(&cfg, false, 0.25).is_none());
        assert!(!clock.is_active());
        assert_eq!(clock.countdown(), None);
        assert_eq!(clock.turn(), 1);
    }

    #[test]
    fn enabled_countdown_triggers_and_resets_and_clamps_shortened_interval() {
        let mut cfg = test_cfg();
        cfg.enabled = true;
        cfg.interval_secs = 60.0;
        let mut clock = FlashClock::new();

        // First tick initializes countdown to 60s
        assert!(clock.tick(&cfg, false, 0.1).is_none());
        assert_eq!(clock.countdown(), Some(60.0));

        // Shortening interval to 10s clamps countdown before subtracting dt
        cfg.interval_secs = 10.0;
        assert!(clock.tick(&cfg, false, 2.0).is_none());
        assert_eq!(clock.countdown(), Some(8.0));

        // Remaining 8s expires and starts turn 0
        let f = clock.tick(&cfg, false, 8.0).expect("countdown expired");
        assert_eq!(f.turn, 0);

        // Finish flash (4.0 + 0.5)
        assert!(clock.tick(&cfg, false, 4.5).is_none());
        assert_eq!(clock.countdown(), Some(10.0));

        // Next flash uses turn 1
        let f2 = clock.tick(&cfg, false, 10.0).expect("second flash");
        assert_eq!(f2.turn, 1);
        assert_eq!(cfg.text_for_turn(f2.turn), "Two");
        assert_eq!(cfg.image_for_turn(f2.turn), "b.png");
        assert_eq!(cfg.color_for_turn(f2.turn), [0.0, 1.0, 0.0, 1.0]);
    }

    #[test]
    fn easing_and_draw_params_cover_all_anim_variants() {
        assert!((ease_out(0.0) - 0.0).abs() < 1e-6);
        assert!((ease_out(1.0) - 1.0).abs() < 1e-6);
        assert!((ease_in(0.0) - 0.0).abs() < 1e-6);
        assert!((ease_in(1.0) - 1.0).abs() < 1e-6);

        // ZoomCenter
        let z_in = draw_params(FlashAnim::ZoomCenter, FlashPhase::In(0.0), 1920.0, 400.0);
        assert!((z_in.alpha - 0.0).abs() < 1e-6);
        assert!((z_in.scale - 0.55).abs() < 1e-6);
        let z_hold = draw_params(FlashAnim::ZoomCenter, FlashPhase::Hold, 1920.0, 400.0);
        assert_eq!(
            z_hold,
            DrawParams {
                alpha: 1.0,
                offset_x: 0.0,
                scale: 1.0
            }
        );
        let z_out = draw_params(FlashAnim::ZoomCenter, FlashPhase::Out(1.0), 1920.0, 400.0);
        assert!((z_out.alpha - 0.0).abs() < 1e-6);
        assert!((z_out.scale - 0.7).abs() < 1e-6);

        // SlideLeftToRight & SlideRightToLeft
        let travel = 1920.0 * 0.5 + 400.0 * 0.5;
        let sl_in = draw_params(
            FlashAnim::SlideLeftToRight,
            FlashPhase::In(0.0),
            1920.0,
            400.0,
        );
        assert!((sl_in.offset_x + travel).abs() < 1e-3);
        let sl_out = draw_params(
            FlashAnim::SlideLeftToRight,
            FlashPhase::Out(1.0),
            1920.0,
            400.0,
        );
        assert!((sl_out.offset_x - travel).abs() < 1e-3);

        let sr_in = draw_params(
            FlashAnim::SlideRightToLeft,
            FlashPhase::In(0.0),
            1920.0,
            400.0,
        );
        assert!((sr_in.offset_x - travel).abs() < 1e-3);
        let sr_out = draw_params(
            FlashAnim::SlideRightToLeft,
            FlashPhase::Out(1.0),
            1920.0,
            400.0,
        );
        assert!((sr_out.offset_x + travel).abs() < 1e-3);

        // Fade
        let f_in = draw_params(FlashAnim::Fade, FlashPhase::In(0.0), 1920.0, 400.0);
        assert!((f_in.alpha - 0.0).abs() < 1e-6);
        assert_eq!(f_in.scale, 1.0);
        assert_eq!(f_in.offset_x, 0.0);
        let f_out = draw_params(FlashAnim::Fade, FlashPhase::Out(1.0), 1920.0, 400.0);
        assert!((f_out.alpha - 0.0).abs() < 1e-6);
    }
}
