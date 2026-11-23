//! Loudness ballistics for the live music wave.
//!
//! Ported from the Windows build's `notch/audio.rs`, where each bar is fed by
//! the default output's peak meter. The meter itself is platform work
//! ([`crate::platform::AudioControl::peak_level`]); this module only owns the
//! shaping: how fast a bar rises, how slowly it falls, and how bars that share
//! one level still move a little differently so they never move in lockstep.
//!
//! Real per-band levels would need the stream itself — a loopback capture and
//! an FFT on every frame. One live loudness level shaped into a few bars is
//! what Windows has always drawn, and it is what the eye reads as "the music
//! is playing".

use crate::notch::layout::WAVE_BARS;

/// Bar rest height when silent, as a fraction of full.
pub const REST: f32 = 0.22;

/// How often the bars want to move: 25 samples a second reads as fluid for a
/// meter and keeps the repaint rate well under the display's.
pub const WAVE_FRAME: f32 = 0.04;

/// A meter's ballistics: rise almost at once, fall back over a few hundred
/// milliseconds. The square root makes quiet music visible without loud music
/// pinning the bars.
pub fn follow(envelope: f32, peak: f32, dt: f32) -> f32 {
    let target = peak.clamp(0.0, 1.0).sqrt();
    if target > envelope {
        envelope + (target - envelope) * (dt * 30.0).min(1.0)
    } else {
        envelope + (target - envelope) * (dt * 5.0).min(1.0)
    }
}

/// Bar heights for a level: each bar sways at its own rate within the level,
/// so they never move in lockstep, and all of them lie at rest in silence.
pub fn shape(level: f32, clock: f32) -> [f32; WAVE_BARS] {
    const RATES: [f32; WAVE_BARS] = [7.3, 9.7, 6.1];
    const PHASES: [f32; WAVE_BARS] = [0.0, 2.1, 4.2];
    let level = level.clamp(0.0, 1.0);
    let mut bars = [REST; WAVE_BARS];
    for (i, bar) in bars.iter_mut().enumerate() {
        let sway = 0.5 + 0.5 * (clock * RATES[i] + PHASES[i]).sin();
        *bar = (REST + level * (0.45 + 0.55 * sway) * (1.0 - REST)).clamp(REST, 1.0);
    }
    bars
}

/// The envelope follower and its own clock, ticked once per frame with the
/// level the platform meter reported.
///
/// `None` means there is no meter or nothing is playing: it pulls the bars
/// down to rest rather than leaving them wherever they stopped, which is what
/// a paused player should look like.
#[derive(Debug, Default, Clone, Copy)]
pub struct WaveMeter {
    envelope: f32,
    clock: f32,
}

impl WaveMeter {
    /// Advance by `dt` seconds at `peak` (0..1) and return the bar heights.
    pub fn tick(&mut self, peak: Option<f32>, dt: f32) -> [f32; WAVE_BARS] {
        self.envelope = follow(self.envelope, peak.unwrap_or(0.0), dt);
        // The sway is a function of elapsed time, not of the level: bars keep
        // their own phase whatever the frame rate, and a track resumed after a
        // pause simply carries on from the clock it left.
        self.clock += dt;
        shape(self.envelope, self.clock)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_rests_and_sound_lifts_every_bar() {
        assert_eq!(shape(0.0, 1.0), [REST; WAVE_BARS]);
        let loud = shape(1.0, 1.0);
        assert!(loud.iter().all(|&bar| bar > REST + 0.2 && bar <= 1.0));
    }

    #[test]
    fn the_envelope_rises_fast_and_falls_over_a_few_hundred_ms() {
        let up = follow(0.0, 1.0, WAVE_FRAME);
        assert!(up > 0.9, "one loud frame should already show: {up}");

        let mut envelope = 1.0;
        for _ in 0..8 {
            envelope = follow(envelope, 0.0, WAVE_FRAME);
        }
        assert!(
            envelope > 0.0 && envelope < 0.25,
            "320 ms of silence should be nearly down: {envelope}"
        );
    }

    #[test]
    fn the_envelope_stays_inside_the_unit_range() {
        assert_eq!(follow(0.0, -2.0, WAVE_FRAME), 0.0);
        assert!(follow(1.0, 7.0, 0.2) <= 1.0);

        let mut meter = WaveMeter::default();
        for _ in 0..12 {
            let bars = meter.tick(Some(3.0), WAVE_FRAME);
            assert!(bars.iter().all(|bar| (REST..=1.0).contains(bar)));
        }
        assert!(meter.tick(Some(3.0), WAVE_FRAME).iter().any(|&b| b > REST));
    }

    #[test]
    fn a_meter_without_a_reading_settles_back_to_rest() {
        let mut meter = WaveMeter::default();
        for _ in 0..12 {
            meter.tick(Some(1.0), WAVE_FRAME);
        }
        let mut bars = [REST; WAVE_BARS];
        for _ in 0..40 {
            bars = meter.tick(None, WAVE_FRAME);
        }
        assert!(bars.iter().all(|&bar| bar <= REST + 0.01), "{bars:?}");
    }
}
