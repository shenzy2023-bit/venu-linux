//! Charging and low-battery alerts.
//!
//! The platform reports a [`Reading`] whenever it polls the battery; this
//! module turns the moments worth knowing about into a notch toast: the
//! charger going in or out, and the charge falling to the warning level and
//! to half of it. A machine without a battery never says anything.
//!
//! Ported from the Windows backend (`venu-src/src/notch/battery.rs`) with the
//! OS call lifted out, so the rules are testable without a battery.

use std::time::{Duration, Instant};

use crate::config::BatteryAlertConfig;
use crate::i18n::{Language, NotchStrings};
use crate::notch::notify::NotificationLevel;

/// One battery observation, as the platform sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
    pub on_ac: bool,
    pub pct: u8,
}

/// What to say about the change from `before` to `now`, if anything.
///
/// Pure: `warned_at` carries the lowest level already announced on this
/// discharge, so every level is said once.
pub fn alert(
    cfg: &BatteryAlertConfig,
    lang: Language,
    before: Option<Reading>,
    now: Reading,
    warned_at: &mut Option<u8>,
) -> Option<(String, String, NotificationLevel)> {
    let strings = NotchStrings::for_lang(lang);
    if now.on_ac {
        *warned_at = None;
    }
    if let Some(before) = before {
        if before.on_ac != now.on_ac {
            let (title, body) = if now.on_ac {
                strings.battery_charging(now.pct)
            } else {
                strings.battery_unplugged(now.pct)
            };
            return Some((
                title,
                body,
                if now.on_ac {
                    NotificationLevel::Success
                } else {
                    NotificationLevel::Info
                },
            ));
        }
    }
    if now.on_ac || cfg.low_pct == 0 {
        return None;
    }
    let levels = [cfg.low_pct, (cfg.low_pct / 2).max(1)];
    let level = levels.into_iter().filter(|l| now.pct <= *l).min()?;
    if warned_at.is_some_and(|w| w <= level) {
        return None;
    }
    *warned_at = Some(level);
    let (title, body) = strings.battery_low(now.pct);
    Some((title, body, NotificationLevel::Warning))
}

/// Rate-limited battery watcher owned by the window loop.
#[derive(Debug, Default)]
pub struct BatteryWatch {
    last_poll: Option<Instant>,
    last: Option<Reading>,
    warned_at: Option<u8>,
}

impl BatteryWatch {
    /// How often the platform is asked for a fresh reading. The syscall is
    /// cheap, but toasts do not need sub-second precision.
    pub const POLL: Duration = Duration::from_secs(4);

    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one reading. Returns the toast to raise, if any.
    pub fn observe(
        &mut self,
        cfg: &BatteryAlertConfig,
        lang: Language,
        now: Reading,
        at: Instant,
    ) -> Option<(String, String, NotificationLevel)> {
        if !cfg.enabled {
            return None;
        }
        if self
            .last_poll
            .is_some_and(|last| at.saturating_duration_since(last) < Self::POLL)
        {
            return None;
        }
        self.last_poll = Some(at);
        let before = self.last.replace(now);
        let mut warned = self.warned_at;
        let said = alert(cfg, lang, before, now, &mut warned);
        self.warned_at = warned;
        said
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::BatteryAlertConfig;

    fn r(on_ac: bool, pct: u8) -> Reading {
        Reading { on_ac, pct }
    }

    #[test]
    fn plugging_in_and_out_is_announced() {
        let cfg = BatteryAlertConfig::default();
        let mut warned = None;
        assert!(alert(
            &cfg,
            Language::En,
            Some(r(false, 50)),
            r(true, 50),
            &mut warned
        )
        .is_some());
        assert!(alert(
            &cfg,
            Language::En,
            Some(r(true, 50)),
            r(false, 50),
            &mut warned
        )
        .is_some());
        assert!(alert(
            &cfg,
            Language::En,
            Some(r(false, 50)),
            r(false, 49),
            &mut warned
        )
        .is_none());
    }

    #[test]
    fn low_battery_warns_once_per_level() {
        let cfg = BatteryAlertConfig::default();
        let mut warned = None;
        assert!(alert(
            &cfg,
            Language::En,
            Some(r(false, 21)),
            r(false, 20),
            &mut warned
        )
        .is_some());
        assert!(alert(
            &cfg,
            Language::En,
            Some(r(false, 20)),
            r(false, 19),
            &mut warned
        )
        .is_none());
        assert!(alert(
            &cfg,
            Language::En,
            Some(r(false, 11)),
            r(false, 10),
            &mut warned
        )
        .is_some());
        assert!(alert(
            &cfg,
            Language::En,
            Some(r(false, 10)),
            r(false, 9),
            &mut warned
        )
        .is_none());
    }

    #[test]
    fn plugging_in_resets_the_warning_ladder() {
        let cfg = BatteryAlertConfig::default();
        let mut warned = None;
        assert!(alert(
            &cfg,
            Language::En,
            Some(r(false, 21)),
            r(false, 20),
            &mut warned
        )
        .is_some());
        // Charge back up, then fall to the same level again: say it again.
        assert!(alert(
            &cfg,
            Language::En,
            Some(r(false, 20)),
            r(true, 20),
            &mut warned
        )
        .is_some());
        assert!(warned.is_none());
        assert!(alert(
            &cfg,
            Language::En,
            Some(r(false, 30)),
            r(false, 20),
            &mut warned
        )
        .is_some());
    }

    #[test]
    fn turkish_text_is_localised() {
        let cfg = BatteryAlertConfig::default();
        let mut warned = None;
        let (title, body, _) = alert(
            &cfg,
            Language::Tr,
            Some(r(false, 40)),
            r(true, 40),
            &mut warned,
        )
        .unwrap();
        assert!(!title.is_empty());
        assert!(body.contains("40"));
        let (title, _, _) = alert(
            &cfg,
            Language::Tr,
            Some(r(false, 30)),
            r(false, 20),
            &mut warned,
        )
        .unwrap();
        assert_ne!(title, "Battery low");
    }

    #[test]
    fn a_disabled_alert_says_nothing_and_rate_limits() {
        let mut cfg = BatteryAlertConfig {
            enabled: false,
            ..BatteryAlertConfig::default()
        };
        let mut watch = BatteryWatch::new();
        let t0 = Instant::now();
        let first = watch.observe(&cfg, Language::En, r(false, 50), t0);
        assert!(first.is_none());

        cfg.enabled = true;
        assert!(watch
            .observe(&cfg, Language::En, r(false, 50), t0)
            .is_none());
        // First observation has no previous reading, so only low levels speak.
        assert!(watch
            .observe(&cfg, Language::En, r(false, 20), t0 + BatteryWatch::POLL)
            .is_some());
        // Immediately after, the rate limit swallows the next one.
        assert!(watch
            .observe(&cfg, Language::En, r(false, 10), t0 + BatteryWatch::POLL)
            .is_none());
    }
}
