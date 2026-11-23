//! Linux system audio volume and mute control via PipeWire (`wpctl`) with
//! PulseAudio (`pactl`) fallback.

use std::process::Command;

use venu_core::platform::AudioControl;

const DEFAULT_SINK: &str = "@DEFAULT_AUDIO_SINK@";
const DEFAULT_SOURCE: &str = "@DEFAULT_AUDIO_SOURCE@";
const PACTL_SINK: &str = "@DEFAULT_SINK@";
const PACTL_SOURCE: &str = "@DEFAULT_SOURCE@";

/// Controls default audio output volume/mute and microphone mute on Linux.
#[derive(Debug, Default)]
pub struct LinuxAudioControl;

impl LinuxAudioControl {
    pub fn new() -> Self {
        Self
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
}
