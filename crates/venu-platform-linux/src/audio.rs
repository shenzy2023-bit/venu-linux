//! Linux system audio volume and mute control via PipeWire (`wpctl`) with
//! PulseAudio (`pactl`) fallback, plus the live output loudness meter that
//! drives the notch's equaliser.

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;

use venu_core::platform::AudioControl;

const DEFAULT_SINK: &str = "@DEFAULT_AUDIO_SINK@";
const DEFAULT_SOURCE: &str = "@DEFAULT_AUDIO_SOURCE@";
const PACTL_SINK: &str = "@DEFAULT_SINK@";
const PACTL_SOURCE: &str = "@DEFAULT_SOURCE@";

/// Sample rate of the meter capture. Speech-band mono is plenty: the bars
/// follow loudness, not timbre, and 8 kHz keeps the per-block maths trivial.
const METER_RATE_HZ: u32 = 8_000;
/// One block is 40 ms, the cadence the Windows build samples its meter at:
/// fast enough for a beat, slow enough that the sampler thread sleeps.
const METER_BLOCK_MS: u32 = 40;
const METER_SAMPLES: usize = (METER_RATE_HZ as usize * METER_BLOCK_MS as usize) / 1_000;
/// RMS -> bar level. Music sits around 0.05..0.25 RMS, and the square root
/// spreads that over most of the bar without amplifying silence.
const METER_GAIN: f32 = 4.0;

/// Controls default audio output volume/mute and microphone mute on Linux.
#[derive(Debug, Default)]
pub struct LinuxAudioControl {
    /// Started on first use, not on construction: Settings and one-shot CLI
    /// runs make this type without ever drawing a wave, and a capture process
    /// per invocation would be waste. `None` means the meter could not start.
    meter: OnceLock<Option<Meter>>,
}

impl LinuxAudioControl {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns whether the default microphone (`@DEFAULT_AUDIO_SOURCE@`) is muted.
    pub fn mic_muted(&self) -> Option<bool> {
        if let Some((_, muted)) = wpctl_get_volume(DEFAULT_SOURCE) {
            return Some(muted);
        }
        pactl_get_mute("get-source-mute", PACTL_SOURCE)
    }

    /// Mutes or unmutes the default microphone (`@DEFAULT_AUDIO_SOURCE@`).
    pub fn set_mic_muted(&mut self, muted: bool) {
        let flag = if muted { "1" } else { "0" };
        if run_ok("wpctl", &["set-mute", DEFAULT_SOURCE, flag]) {
            return;
        }
        let _ = run_ok("pactl", &["set-source-mute", PACTL_SOURCE, flag]);
    }

    /// The running meter, starting it the first time a wave asks for a level.
    fn meter(&self) -> Option<&Meter> {
        self.meter.get_or_init(Meter::start).as_ref()
    }
}

impl AudioControl for LinuxAudioControl {
    fn volume_percent(&self) -> Option<u8> {
        if let Some((vol, _)) = wpctl_get_volume(DEFAULT_SINK) {
            return Some(vol);
        }
        pactl_get_sink_volume()
    }

    fn set_volume_percent(&mut self, percent: u8) {
        let clamped = percent.min(100);
        let arg = format!("{clamped}%");
        if run_ok("wpctl", &["set-volume", DEFAULT_SINK, &arg]) {
            return;
        }
        let _ = run_ok("pactl", &["set-sink-volume", PACTL_SINK, &arg]);
    }

    fn is_muted(&self) -> Option<bool> {
        if let Some((_, muted)) = wpctl_get_volume(DEFAULT_SINK) {
            return Some(muted);
        }
        pactl_get_mute("get-sink-mute", PACTL_SINK)
    }

    fn set_muted(&mut self, muted: bool) {
        let flag = if muted { "1" } else { "0" };
        if run_ok("wpctl", &["set-mute", DEFAULT_SINK, flag]) {
            return;
        }
        let _ = run_ok("pactl", &["set-sink-mute", PACTL_SINK, flag]);
    }

    fn peak_level(&self) -> Option<f32> {
        let meter = self.meter()?;
        // Relaxed: the writer and the reader have no ordering to agree on
        // beyond "this is the latest level", and a stale sample is harmless.
        Some(f32::from_bits(meter.level.load(Ordering::Relaxed)))
    }
}

/// One long-lived `parec` capture and the shared level it publishes.
#[derive(Debug)]
struct Meter {
    /// Latest block loudness, 0..1, as raw `f32` bits.
    level: Arc<AtomicU32>,
    child: Child,
}

impl Meter {
    /// Start the capture. Missing `parec`, an unsupported device name or a
    /// refused thread all end as `None` — the wave then stays at rest instead
    /// of animating from nothing.
    fn start() -> Option<Self> {
        // `parec` defaults to the default *source*, which is the microphone.
        // The monitor of the default sink is what is actually playing.
        let mut child = match Command::new("parec")
            .args([
                "--raw",
                "--format=float32le",
                "--rate=8000",
                "--channels=1",
                "--latency-msec=40",
                "--device=@DEFAULT_MONITOR@",
            ])
            .env("LC_ALL", "C")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => child,
            Err(err) => {
                eprintln!(
                    "venu: audio meter unavailable ({err}); the music wave will stay at rest"
                );
                return None;
            }
        };

        let Some(mut stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        };
        let level = Arc::new(AtomicU32::new(0));
        let shared = Arc::clone(&level);
        let spawned = thread::Builder::new()
            .name("venu-audio-meter".to_string())
            .spawn(move || sample_blocks(&mut stdout, &shared));
        if spawned.is_err() {
            // Nothing reads the pipe any more, so the capture has to go; a
            // forgotten `parec` would keep recording until logout.
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        Some(Self { level, child })
    }
}

impl Drop for Meter {
    fn drop(&mut self) {
        // Killing the child closes the read end; the sampler thread's
        // `read_exact` returns EOF and it falls out of its loop on its own.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Read the capture in fixed blocks, publishing one RMS level per block.
///
/// The block itself is the smoothing: an RMS over 40 ms is a loudness
/// estimate, while the bar ballistics (`venu_core::notch::audio::follow`)
/// are the envelope. Blocking reads mean the thread sleeps in the kernel
/// whenever the pipe is empty, so this costs nothing while nothing plays.
fn sample_blocks(reader: &mut impl Read, level: &AtomicU32) {
    let mut block = [0u8; METER_SAMPLES * 4];
    loop {
        if reader.read_exact(&mut block).is_err() {
            break;
        }
        let published = level_from_rms(rms_of_block(&block));
        level.store(published.to_bits(), Ordering::Relaxed);
    }
}

/// RMS of a little-endian `f32` block. Non-finite samples are dropped so a
/// glitching stream cannot poison the level with a NaN.
fn rms_of_block(block: &[u8]) -> f32 {
    let mut sum = 0.0f64;
    let mut count = 0usize;
    for bytes in block.as_chunks::<4>().0 {
        let sample = f32::from_le_bytes(*bytes);
        if sample.is_finite() {
            sum += f64::from(sample) * f64::from(sample);
            count += 1;
        }
    }
    if count == 0 {
        return 0.0;
    }
    (sum / count as f64).sqrt() as f32
}

/// Map block RMS onto the 0..1 level the bars are shaped from.
fn level_from_rms(rms: f32) -> f32 {
    (rms * METER_GAIN).sqrt().clamp(0.0, 1.0)
}

fn run_stdout(program: &str, args: &[&str]) -> Option<String> {
    // `pactl` is localised (`Mute: hayır` in Turkish), so pin the child's
    // locale instead of teaching every parser every translation.
    let output = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

fn run_ok(program: &str, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn wpctl_get_volume(target: &str) -> Option<(u8, bool)> {
    let stdout = run_stdout("wpctl", &["get-volume", target])?;
    parse_wpctl_volume(&stdout)
}

fn pactl_get_sink_volume() -> Option<u8> {
    let stdout = run_stdout("pactl", &["get-sink-volume", PACTL_SINK])?;
    parse_pactl_volume(&stdout)
}

fn pactl_get_mute(subcommand: &str, target: &str) -> Option<bool> {
    let stdout = run_stdout("pactl", &[subcommand, target])?;
    parse_pactl_mute(&stdout)
}

/// Parses `wpctl get-volume` output such as `Volume: 0.45` or `Volume: 0.45 [MUTED]`.
pub fn parse_wpctl_volume(output: &str) -> Option<(u8, bool)> {
    let after_prefix = output.trim().strip_prefix("Volume:")?.trim();
    let num_token = after_prefix.split_whitespace().next()?;
    let level: f32 = num_token.parse().ok()?;
    let percent = (level * 100.0).round().clamp(0.0, 100.0) as u8;
    let muted = after_prefix.contains("[MUTED]");
    Some((percent, muted))
}

/// Parses `pactl get-sink-volume` output by extracting the first `<N>%` token.
pub fn parse_pactl_volume(output: &str) -> Option<u8> {
    for token in output.split_whitespace() {
        if let Some(num) = token.strip_suffix('%') {
            if let Ok(val) = num.parse::<u16>() {
                return Some(val.min(100) as u8);
            }
        }
    }
    None
}

/// Parses `pactl get-sink-mute` / `get-source-mute` output (`Mute: yes` / `Mute: no`).
pub fn parse_pactl_mute(output: &str) -> Option<bool> {
    let trimmed = output.trim();
    let val = trimmed.strip_prefix("Mute:")?.trim();
    match val {
        "yes" => Some(true),
        "no" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wpctl_volume_and_mute() {
        assert_eq!(parse_wpctl_volume("Volume: 0.50\n"), Some((50, false)));
        assert_eq!(
            parse_wpctl_volume("Volume: 0.72 [MUTED]\n"),
            Some((72, true))
        );
        assert_eq!(parse_wpctl_volume("Volume: 1.25"), Some((100, false)));
        assert_eq!(parse_wpctl_volume("invalid"), None);
    }

    #[test]
    fn parses_pactl_volume_and_mute() {
        let sample =
            "Volume: front-left: 42598 /  65% / -11.23 dB,   front-right: 42598 /  65% / -11.23 dB";
        assert_eq!(parse_pactl_volume(sample), Some(65));
        assert_eq!(parse_pactl_mute("Mute: yes\n"), Some(true));
        assert_eq!(parse_pactl_mute("Mute: no\n"), Some(false));
        assert_eq!(parse_pactl_mute("Mute: maybe"), None);
    }

    #[test]
    fn a_silent_block_reads_as_silence() {
        assert_eq!(rms_of_block(&[0u8; 40]), 0.0);
        assert_eq!(level_from_rms(0.0), 0.0);
    }

    #[test]
    fn the_meter_turns_rms_into_a_visible_level() {
        let half = 0.5f32.to_le_bytes();
        let block: Vec<u8> = half.iter().copied().cycle().take(32).collect();
        let rms = rms_of_block(&block);
        assert!((rms - 0.5).abs() < 0.001, "rms {rms}");

        let quiet = level_from_rms(0.01);
        let loud = level_from_rms(0.09);
        assert!(quiet > 0.15 && quiet < 0.35, "quiet {quiet}");
        assert!(loud > quiet && loud <= 1.0, "loud {loud}");
        assert_eq!(level_from_rms(0.5), 1.0);
    }

    #[test]
    fn a_block_of_nonsense_is_dropped_instead_of_poisoning_the_level() {
        let nan = f32::NAN.to_le_bytes();
        let mut block: Vec<u8> = nan.iter().copied().cycle().take(16).collect();
        assert_eq!(rms_of_block(&block), 0.0);
        // One real sample among the NaNs still counts.
        block.extend_from_slice(&0.25f32.to_le_bytes());
        assert!(rms_of_block(&block) > 0.0);
    }
}
