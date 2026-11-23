//! Motion primitives for the notch.
//!
//! Everything visible moves through a spring rather than a fixed-duration
//! tween: springs stay continuous when the target flips mid-flight, which is
//! exactly what happens when the cursor darts in and out of the notch.

/// A critically-ish damped spring integrated semi-implicitly.
#[derive(Debug, Clone, Copy)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
    stiffness: f32,
    damping: f32,
}

impl Spring {
    pub fn new(value: f32, stiffness: f32, damping: f32) -> Self {
        Self {
            value,
            velocity: 0.0,
            stiffness,
            damping,
        }
    }

    /// Advance towards `target`. `dt` is clamped and sub-stepped so a stalled
    /// frame (debugger, heavy app launch) can never explode the integrator.
    pub fn step(&mut self, target: f32, dt: f32) -> f32 {
        let dt = dt.clamp(0.0, 0.1);
        let steps = ((dt / 0.008).ceil() as u32).clamp(1, 16);
        let h = dt / steps as f32;

        for _ in 0..steps {
            let accel = self.stiffness * (target - self.value) - self.damping * self.velocity;
            self.velocity += accel * h;
            self.value += self.velocity * h;
        }

        // Snap once the motion is imperceptible, so we stop repainting.
        if (target - self.value).abs() < 0.0005 && self.velocity.abs() < 0.005 {
            self.value = target;
            self.velocity = 0.0;
        }

        self.value
    }

    pub fn set(&mut self, value: f32) {
        self.value = value;
        self.velocity = 0.0;
    }

    /// Change the spring's constants without touching where it is or how fast
    /// it is going.
    ///
    /// Folding and unfolding want different feels — a fold that settles dead
    /// still, a reveal with a little life in it — and the target can flip
    /// mid-flight. Retuning keeps the motion continuous across that flip, where
    /// swapping the whole spring would teleport it.
    pub fn retune(&mut self, stiffness: f32, damping: f32) {
        self.stiffness = stiffness;
        self.damping = damping;
    }
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Hermite smoothstep, used to re-time one spring's output for a second
/// property so content never arrives before the shape has room for it.
pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() < f32::EPSILON {
        return if x < edge0 { 0.0 } else { 1.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Symmetric ease for the horizontal squash: slow at both ends, so the notch
/// gathers itself before it narrows and does not arrive with a jolt.
pub fn ease_in_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        let u = -2.0 * t + 2.0;
        1.0 - u * u * u / 2.0
    }
}

/// Ease that leaves at full speed and only brakes at the end: the vertical
/// squash is also what swallows the content, so it has to commit early.
pub fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retuning_a_spring_keeps_its_value_and_velocity() {
        let mut spring = Spring::new(0.0, 170.0, 27.0);
        for _ in 0..6 {
            spring.step(1.0, 1.0 / 60.0);
        }
        let (value, velocity) = (spring.value, spring.velocity);
        assert!(value > 0.0 && velocity > 0.0, "it is mid-flight");

        spring.retune(240.0, 22.0);
        assert_eq!(spring.value, value);
        assert_eq!(spring.velocity, velocity);

        // The new constants bite on the next step, and the motion carries on
        // from where it was rather than restarting.
        spring.step(0.0, 1.0 / 60.0);
        assert!(
            spring.value > value,
            "still travelling the old way for a moment"
        );
        assert!(spring.velocity < velocity, "the reversed target brakes it");
    }

    #[test]
    fn the_fold_does_not_overshoot_and_the_reveal_does_by_under_six_percent() {
        // Fold: 0 -> 1, k 170 c 27 (zeta 1.03). A fold that bounces reads as a
        // glitch, so this one must not pass its target at all.
        let mut fold = Spring::new(0.0, 170.0, 27.0);
        let mut peak: f32 = 0.0;
        for _ in 0..60 {
            fold.step(1.0, 1.0 / 60.0);
            peak = peak.max(fold.value);
        }
        assert!(peak <= 1.0 + 1e-4, "the fold overshot to {peak}");
        assert_eq!(fold.value, 1.0, "and it settled within a second");

        // Reveal: 1 -> 0, k 240 c 22 (zeta 0.71). A few percent of overshoot is
        // what makes the opening feel alive.
        let mut reveal = Spring::new(1.0, 240.0, 22.0);
        let mut trough: f32 = 1.0;
        for _ in 0..60 {
            reveal.step(0.0, 1.0 / 60.0);
            trough = trough.min(reveal.value);
        }
        assert!(trough < -0.005, "the reveal should overshoot, got {trough}");
        assert!(trough > -0.06, "but by under six percent, got {trough}");
        assert_eq!(reveal.value, 0.0);
    }

    #[test]
    fn the_easing_helpers_are_clamped_and_monotonic() {
        for ease in [ease_in_out_cubic, ease_out_cubic] {
            assert_eq!(ease(-2.0), 0.0);
            assert_eq!(ease(0.0), 0.0);
            assert_eq!(ease(1.0), 1.0);
            assert_eq!(ease(4.0), 1.0);
            let mut previous = 0.0;
            for step in 0..=100 {
                let value = ease(step as f32 / 100.0);
                assert!(value >= previous, "not monotonic at {step}");
                assert!((0.0..=1.0).contains(&value));
                previous = value;
            }
        }
        // The two curves differ where it matters: the out-ease commits early.
        assert!(ease_out_cubic(0.25) > ease_in_out_cubic(0.25));
    }
}
