//! Bilingual localization (`en` / `tr`) for Venu core notch, menus, tray, and settings chrome.

use serde::{Deserialize, Serialize};

use crate::notch::timer::Phase;

/// Supported interface languages.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    En,
    Tr,
}

impl Language {
    /// All supported languages in display order.
    pub const ALL: [Language; 2] = [Language::En, Language::Tr];

    /// Short ISO code used in serialization.
    pub const fn code(self) -> &'static str {
        match self {
            Language::En => "en",
            Language::Tr => "tr",
        }
    }

    /// Native display name shown in selectors.
    pub const fn label(self) -> &'static str {
        match self {
            Language::En => "English",
            Language::Tr => "T\u{00fc}rk\u{00e7}e",
        }
    }

    /// Selects between an English and Turkish literal for the active language.
    #[inline]
    pub const fn pick<'a>(self, en: &'a str, tr: &'a str) -> &'a str {
        match self {
            Language::En => en,
            Language::Tr => tr,
        }
    }
}

/// Toggle names decoupled from `notch::paint` to avoid module cycles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToggleKind {
    Mic,
    Sound,
    DarkMode,
    KeepAwake,
}

/// Strings painted inside the notch pill, pods, badges, and expanded slides.
#[derive(Debug, Clone, Copy)]
pub struct NotchStrings {
    pub weekdays: [&'static str; 7],
    pub weekdays_short: [&'static str; 7],
    pub months: [&'static str; 12],
    pub today_word: &'static str,
    pub tomorrow_word: &'static str,
    pub am: &'static str,
    pub pm: &'static str,
    pub badge_click_through_on: &'static str,
    pub badge_click_through_off: &'static str,
    pub badge_hover_paused: &'static str,
    pub badge_hover_resumed: &'static str,
    pub badge_copied: &'static str,
    pub badge_added_to_shelf: &'static str,
    pub empty_focus: &'static str,
    pub status_today: &'static str,
    pub status_hint_editing: &'static str,
    pub status_hint_click: &'static str,
    pub status_on_deck: &'static str,
    pub status_add_to_list: &'static str,
    pub timer_focus: &'static str,
    pub timer_short_break: &'static str,
    pub timer_long_break: &'static str,
    pub timer_paused_pill: &'static str,
    pub timer_break_pill: &'static str,
    pub cal_heading: &'static str,
    pub cal_all_clear: &'static str,
    pub cal_unset_body: &'static str,
    pub cal_loading_body: &'static str,
    pub cal_failed_body: &'static str,
    pub cal_ready_empty: &'static str,
    pub cal_all_day_upper: &'static str,
    pub cal_all_day_lower: &'static str,
    pub cal_today_pill: &'static str,
    pub cal_now: &'static str,
    pub cal_cal_short: &'static str,
    pub cal_no_events: &'static str,
    pub wallpaper_pill_fallback: &'static str,
    pub wallpaper_empty_title: &'static str,
    pub wallpaper_empty_hint: &'static str,
    pub media_pill_empty: &'static str,
    pub media_empty_title: &'static str,
    pub media_empty_hint: &'static str,
    pub media_unknown_title: &'static str,
    pub notif_pill_empty: &'static str,
    pub notif_back: &'static str,
    pub notif_dismiss: &'static str,
    pub notif_heading: &'static str,
    pub notif_clear: &'static str,
    pub notif_empty_title: &'static str,
    pub notif_empty_hint: &'static str,
    pub marquee_heading: &'static str,
    pub toggles_heading: &'static str,
    pub toggle_mic: &'static str,
    pub toggle_sound: &'static str,
    pub toggle_dark: &'static str,
    pub toggle_awake: &'static str,
    pub toggle_unavailable: &'static str,
    pub toggle_muted: &'static str,
    pub toggle_on: &'static str,
    pub toggle_off: &'static str,
    pub stats_heading: &'static str,
    pub stats_subtitle: &'static str,
    pub stats_live: &'static str,
    pub stats_cpu_desc: &'static str,
    pub stats_ram_desc: &'static str,
    pub stats_gpu_desc: &'static str,
    pub shelf_pill_empty: &'static str,
    pub shelf_pinned_one: &'static str,
    pub shelf_empty_title: &'static str,
    pub shelf_empty_hint: &'static str,
    pub shelf_pinned_heading: &'static str,
    pub clip_pill_off: &'static str,
    pub clip_pill_empty: &'static str,
    pub clip_off_title: &'static str,
    pub clip_off_hint: &'static str,
    pub clip_heading_prefix: &'static str,
    pub clip_empty_hint: &'static str,
    pub clip_clear: &'static str,
    pub usage_title: &'static str,
    pub usage_pill_fallback: &'static str,
    pub usage_stale: &'static str,
    pub usage_no_data_title: &'static str,
    pub usage_no_data_hint: &'static str,
    pub usage_resets_prefix: &'static str,
    pub usage_context_short: &'static str,
    pub usage_now: &'static str,
    pub usage_day_suffix: &'static str,
    pub usage_hour_suffix: &'static str,
    pub usage_min_suffix: &'static str,
    /// Plugin slide chrome: the failure chip, its two recovery buttons, and
    /// the placeholder shown before a plugin has answered once.
    pub plugin_error_badge: &'static str,
    pub plugin_retry: &'static str,
    pub plugin_disable: &'static str,
    pub plugin_loading: &'static str,
    lang: Language,
}

impl NotchStrings {
    /// Returns the static notch translation table for `lang`.
    pub const fn for_lang(lang: Language) -> &'static Self {
        match lang {
            Language::En => &NOTCH_EN,
            Language::Tr => &NOTCH_TR,
        }
    }

    /// Formats the focus round header.
    pub fn timer_round(&self, round: u32, rounds: u32) -> String {
        match self.lang {
            Language::En => format!("FOCUS  \u{00B7}  ROUND {round} OF {rounds}"),
            Language::Tr => format!("ODAK  \u{00B7}  TUR {round} / {rounds}"),
        }
    }

    /// Formats the timer phase label.
    pub const fn phase_label(&self, phase: Phase) -> &'static str {
        match phase {
            Phase::Focus => self.timer_focus,
            Phase::ShortBreak => self.timer_short_break,
            Phase::LongBreak => self.timer_long_break,
        }
    }

    /// Title and body for the "charger plugged in" alert.
    pub fn battery_charging(&self, pct: u8) -> (String, String) {
        match self.lang {
            Language::En => ("Charging".to_owned(), format!("Plugged in at {pct}%.")),
            Language::Tr => (
                "\u{015E}arj oluyor".to_owned(),
                format!("Prize tak\u{0131}ld\u{0131}: %{pct}."),
            ),
        }
    }

    /// Title and body for the "charger unplugged" alert.
    pub fn battery_unplugged(&self, pct: u8) -> (String, String) {
        match self.lang {
            Language::En => ("On battery".to_owned(), format!("Unplugged at {pct}%.")),
            Language::Tr => (
                "Pilde".to_owned(),
                format!("Prize \u{00E7}\u{0131}kar\u{0131}ld\u{0131}: %{pct}."),
            ),
        }
    }

    /// Title and body for the low-battery warning.
    pub fn battery_low(&self, pct: u8) -> (String, String) {
        match self.lang {
            Language::En => (
                "Battery low".to_owned(),
                format!("{pct}% left. Time to plug in."),
            ),
            Language::Tr => (
                "Pil azald\u{0131}".to_owned(),
                format!("%{pct} kald\u{0131}. Prize tak."),
            ),
        }
    }

    /// Formats "TODAY / Tmrw / Weekday" for calendar rows.
    pub const fn day_word(&self, day_delta: i64, weekday: usize) -> &'static str {
        match day_delta {
            0 => self.today_word,
            1 => self.tomorrow_word,
            _ => {
                let idx = if weekday < 7 { weekday } else { 0 };
                self.weekdays_short[idx]
            }
        }
    }

    /// Formats a day-progress percentage line for the Clock slide.
    pub fn day_gone(&self, pct: i32) -> String {
        match self.lang {
            Language::En => format!("{pct}% OF TODAY GONE"),
            Language::Tr => format!("G\u{00DC}N %{pct} TAMAMLANDI"),
        }
    }

    /// Formats AM/PM suffix.
    pub const fn meridiem(&self, is_am: bool) -> &'static str {
        if is_am {
            self.am
        } else {
            self.pm
        }
    }

    /// Formats a duration in minutes (`"45 min"`, `"1 h 20 min"`, `"3 d"` / `"45 dk"`, `"1 sa 20 dk"`, `"3 g"`).
    pub fn span_text(&self, mins: i64) -> String {
        let m = mins.max(0);
        match self.lang {
            Language::En => {
                if m < 60 {
                    format!("{} min", m.max(1))
                } else if m < 1440 {
                    let (h, r) = (m / 60, m % 60);
                    if r == 0 {
                        format!("{h} h")
                    } else {
                        format!("{h} h {r} min")
                    }
                } else {
                    format!("{} d", m / 1440)
                }
            }
            Language::Tr => {
                if m < 60 {
                    format!("{} dk", m.max(1))
                } else if m < 1440 {
                    let (h, r) = (m / 60, m % 60);
                    if r == 0 {
                        format!("{h} sa")
                    } else {
                        format!("{h} sa {r} dk")
                    }
                } else {
                    format!("{} g", m / 1440)
                }
            }
        }
    }

    /// Formats the compact pill/pod span (`"45m"`, `"1h20"`, `"3d"` / `"45dk"`, `"1s20"`, `"3g"`).
    pub fn span_short(&self, mins: i64) -> String {
        let m = mins.max(0);
        match self.lang {
            Language::En => {
                if m < 60 {
                    format!("{}m", m.max(1))
                } else if m < 1440 {
                    let (h, r) = (m / 60, m % 60);
                    if r == 0 {
                        format!("{h}h")
                    } else {
                        format!("{h}h{r:02}")
                    }
                } else {
                    format!("{}d", m / 1440)
                }
            }
            Language::Tr => {
                if m < 60 {
                    format!("{}dk", m.max(1))
                } else if m < 1440 {
                    let (h, r) = (m / 60, m % 60);
                    if r == 0 {
                        format!("{h}s")
                    } else {
                        format!("{h}s{r:02}")
                    }
                } else {
                    format!("{}g", m / 1440)
                }
            }
        }
    }

    /// Formats ongoing calendar header.
    pub fn cal_now_left(&self, mins_left: i64) -> String {
        let span = self.span_text(mins_left).to_uppercase();
        match self.lang {
            Language::En => format!("NOW  \u{00B7}  {span} LEFT"),
            Language::Tr => format!("\u{015E}\u{0130}MD\u{0130}  \u{00B7}  {span} KALDI"),
        }
    }

    /// Formats the Notifications heading with unread count.
    pub fn notif_heading_unread(&self, unread: usize) -> String {
        match self.lang {
            Language::En => format!("NOTIFICATIONS  \u{00B7}  {unread} NEW"),
            Language::Tr => {
                format!("B\u{0130}LD\u{0130}R\u{0130}MLER  \u{00B7}  {unread} YEN\u{0130}")
            }
        }
    }

    /// Formats upcoming calendar header.
    pub fn cal_in(&self, mins_until: i64) -> String {
        let span = self.span_text(mins_until).to_uppercase();
        match self.lang {
            Language::En => format!("IN {span}"),
            Language::Tr => format!("{span} SONRA"),
        }
    }

    /// Returns the display label of a quick toggle.
    pub const fn toggle_label(&self, toggle: ToggleKind) -> &'static str {
        match toggle {
            ToggleKind::Mic => self.toggle_mic,
            ToggleKind::Sound => self.toggle_sound,
            ToggleKind::DarkMode => self.toggle_dark,
            ToggleKind::KeepAwake => self.toggle_awake,
        }
    }

    /// Formats "+N MORE" in status list overflow.
    pub fn plus_more(&self, count: usize) -> String {
        match self.lang {
            Language::En => format!("+{count} MORE"),
            Language::Tr => format!("+{count} DAHA"),
        }
    }

    /// Formats pinned item count on the Shelf pill.
    pub fn shelf_pinned(&self, count: usize) -> String {
        match (self.lang, count) {
            (_, 0) => self.shelf_pill_empty.to_owned(),
            (_, 1) => self.shelf_pinned_one.to_owned(),
            (Language::En, n) => format!("{n} pinned"),
            (Language::Tr, n) => format!("{n} sabit"),
        }
    }

    /// Formats recent shelf folder heading.
    pub fn shelf_newest_in(&self, folder_upper: &str) -> String {
        match self.lang {
            Language::En => format!("NEWEST IN {folder_upper}"),
            Language::Tr => format!("{folder_upper} SON EKLENENLER"),
        }
    }
}

const NOTCH_EN: NotchStrings = NotchStrings {
    weekdays: [
        "SUNDAY",
        "MONDAY",
        "TUESDAY",
        "WEDNESDAY",
        "THURSDAY",
        "FRIDAY",
        "SATURDAY",
    ],
    weekdays_short: ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"],
    months: [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ],
    today_word: "Today",
    tomorrow_word: "Tmrw",
    am: "AM",
    pm: "PM",
    badge_click_through_on: "CLICKS PASS THROUGH",
    badge_click_through_off: "CLICKS LAND HERE",
    badge_hover_paused: "HOVER PAUSED",
    badge_hover_resumed: "HOVER IS BACK ON",
    badge_copied: "COPIED",
    badge_added_to_shelf: "ADDED TO SHELF",
    empty_focus: "What are you working on?",
    status_today: "TODAY",
    status_hint_editing: "ENTER TO SAVE   ESC TO CANCEL",
    status_hint_click: "CLICK TO EDIT",
    status_on_deck: "ON DECK",
    status_add_to_list: "Add to the list",
    timer_focus: "FOCUS",
    timer_short_break: "SHORT BREAK",
    timer_long_break: "LONG BREAK",
    timer_paused_pill: "PAUSED",
    timer_break_pill: "BREAK",
    cal_heading: "CALENDAR",
    cal_all_clear: "ALL CLEAR",
    cal_unset_body:
        "Add your calendar\u{2019}s iCal link in Settings \u{2192} Slides \u{2192} Calendar.",
    cal_loading_body: "Loading your calendar\u{2026}",
    cal_failed_body: "Couldn\u{2019}t reach your calendar. Trying again soon.",
    cal_ready_empty: "Nothing on your calendar this week.",
    cal_all_day_upper: "ALL DAY",
    cal_all_day_lower: "all day",
    cal_today_pill: "TODAY",
    cal_now: "NOW",
    cal_cal_short: "CAL",
    cal_no_events: "No events",
    wallpaper_pill_fallback: "Wallpaper",
    wallpaper_empty_title: "NO IMAGE SET",
    wallpaper_empty_hint: "Choose one under Settings \u{203A} Notch",
    media_pill_empty: "Nothing playing",
    media_empty_title: "NOTHING PLAYING",
    media_empty_hint: "Play something in any app and it shows up here.",
    media_unknown_title: "Unknown title",
    notif_pill_empty: "No notifications",
    notif_back: "\u{2190} Back",
    notif_dismiss: "Dismiss",
    notif_heading: "NOTIFICATIONS",
    notif_clear: "Clear all",
    notif_empty_title: "All caught up",
    notif_empty_hint:
        "Notifications from Antigravity, Codex, Claude & allowed apps will appear here",
    marquee_heading: "MOVING TEXT",
    toggles_heading: "QUICK TOGGLES",
    toggle_mic: "Microphone",
    toggle_sound: "Sound",
    toggle_dark: "Dark mode",
    toggle_awake: "Keep awake",
    toggle_unavailable: "Unavailable",
    toggle_muted: "Muted",
    toggle_on: "On",
    toggle_off: "Off",
    stats_heading: "YOUR PC",
    stats_subtitle: "Whole-system overview",
    stats_live: "LIVE \u{00B7} 1 SEC",
    stats_cpu_desc: "All processors",
    stats_ram_desc: "Physical memory",
    stats_gpu_desc: "Busiest physical engine",
    shelf_pill_empty: "Shelf",
    shelf_pinned_one: "1 pinned",
    shelf_empty_title: "Drop files, folders or apps here",
    shelf_empty_hint:
        "Or add them in Settings \u{203A} Slides \u{203A} Shelf. Venu keeps the path, never a copy.",
    shelf_pinned_heading: "PINNED",
    clip_pill_off: "Clipboard off",
    clip_pill_empty: "Nothing copied yet",
    clip_off_title: "Clipboard history is off",
    clip_off_hint:
        "Turn it on in Settings \u{203A} Slides \u{203A} Clipboard. Kept in memory only.",
    clip_heading_prefix: "CLIPBOARD",
    clip_empty_hint: "Copy some text and it shows up here. Click a row to copy it again.",
    clip_clear: "CLEAR",
    usage_title: "AI USAGE",
    usage_pill_fallback: "AI Usage",
    usage_stale: "STALE",
    usage_no_data_title: "NO AI USAGE DATA",
    usage_no_data_hint:
        "Install CodexBar or configure hooks in Settings \u{2192} Slides \u{2192} AI Usage.",
    usage_resets_prefix: "Resets in",
    usage_context_short: "Context",
    usage_now: "now",
    usage_day_suffix: "d",
    usage_hour_suffix: "h",
    usage_min_suffix: "m",
    plugin_error_badge: "Error",
    plugin_retry: "Retry",
    plugin_disable: "Disable",
    plugin_loading: "Waiting for the plugin\u{2026}",
    lang: Language::En,
};

const NOTCH_TR: NotchStrings = NotchStrings {
    weekdays: [
        "PAZAR",
        "PAZARTES\u{0130}",
        "SALI",
        "\u{00C7}AR\u{015E}AMBA",
        "PER\u{015E}EMBE",
        "CUMA",
        "CUMARTES\u{0130}",
    ],
    weekdays_short: ["Paz", "Pzt", "Sal", "\u{00C7}ar", "Per", "Cum", "Cmt"],
    months: [
        "Ocak",
        "\u{015E}ubat",
        "Mart",
        "Nisan",
        "May\u{0131}s",
        "Haziran",
        "Temmuz",
        "A\u{011F}ustos",
        "Eyl\u{00FC}l",
        "Ekim",
        "Kas\u{0131}m",
        "Aral\u{0131}k",
    ],
    today_word: "Bug\u{00FC}n",
    tomorrow_word: "Yar\u{0131}n",
    am: "\u{00D6}\u{00D6}",
    pm: "\u{00D6}S",
    badge_click_through_on: "TIKLAMALAR GE\u{00C7}ER",
    badge_click_through_off: "TIKLAMALAR BURADA",
    badge_hover_paused: "\u{00DC}ZER\u{0130}NE GELME DURAKLATILDI",
    badge_hover_resumed: "\u{00DC}ZER\u{0130}NE GELME A\u{00C7}IK",
    badge_copied: "KOPYALANDI",
    badge_added_to_shelf: "RAFA EKLEND\u{0130}",
    empty_focus: "\u{015E}u an ne \u{00FC}zerinde \u{00E7}al\u{0131}\u{015F}\u{0131}yorsun?",
    status_today: "BUG\u{00DC}N",
    status_hint_editing: "KAYDET: ENTER   \u{0130}PTAL: ESC",
    status_hint_click: "D\u{00DC}ZENLEMEK \u{0130}\u{00C7}\u{0130}N TIKLA",
    status_on_deck: "SIRADA",
    status_add_to_list: "Listeye ekle",
    timer_focus: "ODAK",
    timer_short_break: "KISA MOLA",
    timer_long_break: "UZUN MOLA",
    timer_paused_pill: "DURAKLATILDI",
    timer_break_pill: "MOLA",
    cal_heading: "TAKV\u{0130}M",
    cal_all_clear: "TAKV\u{0130}M BO\u{015E}",
    cal_unset_body: "Ayarlar \u{2192} Slaytlar \u{2192} Takvim alt\u{0131}ndan iCal ba\u{011F}lant\u{0131}n\u{0131} ekle.",
    cal_loading_body: "Takvimin y\u{00FC}kleniyor\u{2026}",
    cal_failed_body: "Takvime ula\u{015F}\u{0131}lamad\u{0131}. Birazdan yeniden denenecek.",
    cal_ready_empty: "Bu hafta takviminde etkinlik yok.",
    cal_all_day_upper: "T\u{00DC}M G\u{00DC}N",
    cal_all_day_lower: "t\u{00FC}m g\u{00FC}n",
    cal_today_pill: "BUG\u{00DC}N",
    cal_now: "\u{015E}\u{0130}MD\u{0130}",
    cal_cal_short: "TAK",
    cal_no_events: "Etkinlik yok",
    wallpaper_pill_fallback: "Duvar Ka\u{011F}\u{0131}d\u{0131}",
    wallpaper_empty_title: "G\u{00D6}RSEL SE\u{00C7}\u{0130}LMED\u{0130}",
    wallpaper_empty_hint: "Ayarlar \u{203A} \u{00C7}entik alt\u{0131}ndan se\u{00E7}",
    media_pill_empty: "\u{00C7}alan yok",
    media_empty_title: "\u{015E}U AN \u{00C7}ALAN YOK",
    media_empty_hint: "Herhangi bir uygulamada medya oynatt\u{0131}\u{011F}\u{0131}nda burada g\u{00F6}r\u{00FC}n\u{00FC}r.",
    media_unknown_title: "Bilinmeyen par\u{00E7}a",
    notif_pill_empty: "Bildirim yok",
    notif_back: "\u{2190} Geri",
    notif_dismiss: "Kapat",
    notif_heading: "B\u{0130}LD\u{0130}R\u{0130}MLER",
    notif_clear: "T\u{00FC}m\u{00FC}n\u{00FC} temizle",
    notif_empty_title: "Hepsi okundu",
    notif_empty_hint:
        "Antigravity, Codex, Claude ve izinli uygulamalardan gelen bildirimler burada g\u{00F6}r\u{00FC}n\u{00FC}r",
    marquee_heading: "KAYAN YAZI",
    toggles_heading: "HIZLI ANAHTARLAR",
    toggle_mic: "Mikrofon",
    toggle_sound: "Ses",
    toggle_dark: "Karanl\u{0131}k mod",
    toggle_awake: "Uyan\u{0131}k tut",
    toggle_unavailable: "Kullan\u{0131}lam\u{0131}yor",
    toggle_muted: "Sessiz",
    toggle_on: "A\u{00E7}\u{0131}k",
    toggle_off: "Kapal\u{0131}",
    stats_heading: "S\u{0130}STEM\u{0130}N\u{0130}Z",
    stats_subtitle: "Sistem genel bak\u{0131}\u{015F}",
    stats_live: "CANLI \u{00B7} 1 SN",
    stats_cpu_desc: "T\u{00FC}m i\u{015F}lemciler",
    stats_ram_desc: "Fiziksel bellek",
    stats_gpu_desc: "En yo\u{011F}un GPU birimi",
    shelf_pill_empty: "Raf",
    shelf_pinned_one: "1 sabit",
    shelf_empty_title: "Dosya, klas\u{00F6}r veya uygulama b\u{0131}rak",
    shelf_empty_hint: "Veya Ayarlar \u{203A} Slaytlar \u{203A} Raf\u{2019}tan ekle. Venu kopyalamaz, yolu tutar.",
    shelf_pinned_heading: "SAB\u{0130}TLENENLER",
    clip_pill_off: "Pano kapal\u{0131}",
    clip_pill_empty: "Hen\u{00FC}z kopya yok",
    clip_off_title: "Pano ge\u{00E7}mi\u{015F}i kapal\u{0131}",
    clip_off_hint: "Ayarlar \u{203A} Slaytlar \u{203A} Pano alt\u{0131}ndan a\u{00E7}. Yaln\u{0131}zca bellekte tutulur.",
    clip_heading_prefix: "PANO",
    clip_empty_hint: "Metin kopyalad\u{0131}\u{011F}\u{0131}nda burada g\u{00F6}r\u{00FC}n\u{00FC}r. Tekrar kopyalamak i\u{00E7}in sat\u{0131}ra t\u{0131}kla.",
    clip_clear: "TEM\u{0130}ZLE",
    usage_title: "AI KULLANIMI",
    usage_pill_fallback: "AI Kullan\u{0131}m\u{0131}",
    usage_stale: "ESK\u{0130} VER\u{0130}",
    usage_no_data_title: "AI KULLANIM VER\u{0130}S\u{0130} YOK",
    usage_no_data_hint: "CodexBar kur veya Ayarlar \u{2192} Slaytlar \u{2192} AI Kullan\u{0131}m\u{0131} alt\u{0131}ndan yap\u{0131}land\u{0131}r.",
    usage_resets_prefix: "S\u{0131}f\u{0131}rlanma",
    usage_context_short: "Ba\u{011F}lam",
    usage_now: "\u{015F}imdi",
    usage_day_suffix: "g",
    usage_hour_suffix: "s",
    usage_min_suffix: "dk",
    plugin_error_badge: "Hata",
    plugin_retry: "Yeniden dene",
    plugin_disable: "Devre d\u{0131}\u{015F}\u{0131}",
    plugin_loading: "Eklenti bekleniyor\u{2026}",
    lang: Language::Tr,
};

/// Strings rendered in the notch right-click context menu.
#[derive(Debug, Clone, Copy)]
pub struct MenuStrings {
    pub open_settings: &'static str,
    pub unpin: &'static str,
    pub pin_open: &'static str,
    pub resume_hover: &'static str,
    pub pause_hover: &'static str,
    pub click_through: &'static str,
    pub prev: &'static str,
    pub next: &'static str,
    pub close_notch: &'static str,
    pub quit_venu: &'static str,
    /// Shelf tile actions.
    pub shelf_open: &'static str,
    pub shelf_copy: &'static str,
    pub shelf_reveal: &'static str,
    pub shelf_pin: &'static str,
    pub shelf_unpin: &'static str,
    /// The Clipboard slide's own "clear history" action.
    pub clear_clipboard: &'static str,
}

impl MenuStrings {
    /// Returns the static context-menu translation table for `lang`.
    pub const fn for_lang(lang: Language) -> &'static Self {
        match lang {
            Language::En => &MENU_EN,
            Language::Tr => &MENU_TR,
        }
    }
}

const MENU_EN: MenuStrings = MenuStrings {
    open_settings: "Open Settings",
    unpin: "Unpin",
    pin_open: "Pin open",
    resume_hover: "Resume hover",
    pause_hover: "Pause hover",
    click_through: "Click-through",
    prev: "Prev",
    next: "Next",
    close_notch: "Close notch",
    quit_venu: "Quit Venu",
    shelf_open: "Open with default app",
    shelf_copy: "Copy",
    shelf_reveal: "Show in folder",
    shelf_pin: "Pin",
    shelf_unpin: "Unpin",
    clear_clipboard: "Clear clipboard history",
};

const MENU_TR: MenuStrings = MenuStrings {
    open_settings: "Ayarlar\u{0131} A\u{00E7}",
    unpin: "Sabitlemeyi Kald\u{0131}r",
    pin_open: "A\u{00E7}\u{0131}k Tut",
    resume_hover: "\u{00DC}zerine Gelmeyi S\u{00FC}rd\u{00FC}r",
    pause_hover: "\u{00DC}zerine Gelmeyi Duraklat",
    click_through: "T\u{0131}klamalar Ge\u{00E7}sin",
    prev: "\u{00D6}nceki",
    next: "Sonraki",
    close_notch: "\u{00C7}enti\u{011F}i Kapat",
    quit_venu: "Venu\u{2019}dan \u{00C7}\u{0131}k",
    shelf_open: "Varsay\u{0131}lan uygulamayla a\u{00E7}",
    shelf_copy: "Kopyala",
    shelf_reveal: "Klas\u{00F6}rde g\u{00F6}ster",
    shelf_pin: "Sabitle",
    shelf_unpin: "Kald\u{0131}r",
    clear_clipboard: "Pano ge\u{00E7}mi\u{015F}ini temizle",
};

/// Strings used by the Linux system tray menu and tooltip.
#[derive(Debug, Clone, Copy)]
pub struct TrayStrings {
    pub open_toggle_notch: &'static str,
    pub open_settings: &'static str,
    pub pin_open: &'static str,
    pub click_through: &'static str,
    pub reset_controls: &'static str,
    pub quit: &'static str,
    pub tooltip: &'static str,
}

impl TrayStrings {
    /// Returns the static system-tray translation table for `lang`.
    pub const fn for_lang(lang: Language) -> &'static Self {
        match lang {
            Language::En => &TRAY_EN,
            Language::Tr => &TRAY_TR,
        }
    }
}

const TRAY_EN: TrayStrings = TrayStrings {
    open_toggle_notch: "Open / Toggle Notch",
    open_settings: "Open Settings",
    pin_open: "Pin Open",
    click_through: "Clicks pass through the notch",
    reset_controls: "Reset notch controls",
    quit: "Quit",
    tooltip: "Venu \u{2014} Dynamic Notch",
};

const TRAY_TR: TrayStrings = TrayStrings {
    open_toggle_notch: "\u{00C7}enti\u{011F}i A\u{00E7} / Kapat",
    open_settings: "Ayarlar\u{0131} A\u{00E7}",
    pin_open: "A\u{00E7}\u{0131}k Tut",
    click_through: "T\u{0131}klamalar \u{00E7}entikten ge\u{00E7}sin",
    reset_controls: "\u{00C7}entik kontrollerini s\u{0131}f\u{0131}rla",
    quit: "\u{00C7}\u{0131}k\u{0131}\u{015F}",
    tooltip: "Venu \u{2014} Dinamik \u{00C7}entik",
};

/// Strings used in the Settings window chrome and shared widgets.
#[derive(Debug, Clone, Copy)]
pub struct SettingsChromeStrings {
    pub settings_subtitle: &'static str,
    pub search_placeholder: &'static str,
    pub no_results: &'static str,
    pub no_results_hint: &'static str,
    pub group_notch: &'static str,
    pub group_screen: &'static str,
    pub group_app: &'static str,
    pub hide_to_tray: &'static str,
    /// Tooltip of the title bar's close button. Unlike [`Self::hide_to_tray`],
    /// this closes the Settings window (and only Settings) for good.
    pub close_settings: &'static str,
    pub minimise: &'static str,
    pub pinned_on_top: &'static str,
    pub pin_on_top: &'static str,
    pub reset_controls: &'static str,
    pub reset_controls_hint: &'static str,
    pub clicks_pass_through: &'static str,
    pub clicks_pass_through_hint: &'static str,
    pub preview: &'static str,
    pub width: &'static str,
    pub height: &'static str,
    pub match_notch: &'static str,
    pub auto_value: &'static str,
}

impl SettingsChromeStrings {
    /// Returns the static Settings window chrome strings for `lang`.
    pub const fn for_lang(lang: Language) -> &'static Self {
        match lang {
            Language::En => &CHROME_EN,
            Language::Tr => &CHROME_TR,
        }
    }
}

const CHROME_EN: SettingsChromeStrings = SettingsChromeStrings {
    settings_subtitle: "Settings",
    search_placeholder: "Search settings",
    no_results: "NO RESULTS",
    no_results_hint: "Try a setting's name, like \"blur\", \"timer\", or a key word.",
    group_notch: "NOTCH",
    group_screen: "ON SCREEN",
    group_app: "APP",
    hide_to_tray: "Hide to tray",
    close_settings: "Close settings",
    minimise: "Minimise",
    pinned_on_top: "Pinned on top",
    pin_on_top: "Pin on top",
    reset_controls: "Reset controls",
    reset_controls_hint: "Turns off click-through and pause on hover, so the notch responds again",
    clicks_pass_through: "Clicks pass through \u{00B7} Turn off",
    clicks_pass_through_hint: "Clicks are passing through the notch. Click to catch them again.",
    preview: "PREVIEW",
    width: "Width",
    height: "Height",
    match_notch: "Match notch",
    auto_value: "auto",
};

const CHROME_TR: SettingsChromeStrings = SettingsChromeStrings {
    settings_subtitle: "Ayarlar",
    search_placeholder: "Ayarlarda ara",
    no_results: "SONU\u{00C7} YOK",
    no_results_hint: "\"bulan\u{0131}kl\u{0131}k\", \"zamanlay\u{0131}c\u{0131}\" veya \"kullan\u{0131}m\" gibi bir kelime dene.",
    group_notch: "\u{00C7}ENT\u{0130}K",
    group_screen: "EKRANDA",
    group_app: "UYGULAMA",
    hide_to_tray: "Tepsiye gizle",
    close_settings: "Ayarlar\u{0131} kapat",
    minimise: "K\u{00FC}\u{00E7}\u{00FC}lt",
    pinned_on_top: "\u{00DC}stte sabit",
    pin_on_top: "\u{00DC}stte sabitle",
    reset_controls: "Kontrolleri s\u{0131}f\u{0131}rla",
    reset_controls_hint: "\u{00C7}entik tekrar t\u{0131}klama ve \u{00FC}zerine gelmeye tepki versin",
    clicks_pass_through: "T\u{0131}klamalar ge\u{00E7}iyor \u{00B7} Kapat",
    clicks_pass_through_hint: "T\u{0131}klamalar \u{00E7}entikten ge\u{00E7}iyor. Tekrar yakalamak i\u{00E7}in t\u{0131}kla.",
    preview: "\u{00D6}N\u{0130}ZLEME",
    width: "Geni\u{015F}lik",
    height: "Y\u{00FC}kseklik",
    match_notch: "\u{00C7}enti\u{011F}e uydur",
    auto_value: "otomatik",
};

/// Strings for the Settings window's Plugins page.
///
/// One table rather than scattered `lang.pick` calls, so the page's wording can
/// be read side by side in both languages and a field that was never translated
/// shows up as an identical pair instead of hiding among a hundred literals.
#[derive(Debug, Clone, Copy)]
pub struct PluginSettingsStrings {
    /// Sidebar entry, page heading and the page's only tab.
    pub page_title: &'static str,
    /// One line under the heading, before any control.
    pub blurb: &'static str,
    /// The master switch: off, nothing is discovered or run.
    pub enable_host: &'static str,
    pub enable_host_hint: &'static str,
    /// Shown while the master switch is off, above the plugin list.
    pub host_off_hint: &'static str,
    /// Label of the row that carries the folder path and its two buttons.
    pub folder_heading: &'static str,
    pub reload_all: &'static str,
    pub open_folder: &'static str,
    /// Result notes for the two buttons above.
    pub reloaded: &'static str,
    pub overlay_off: &'static str,
    pub open_failed: &'static str,
    pub installed_heading: &'static str,
    /// The two states a row in the plugin list can be in.
    pub running: &'static str,
    pub disabled: &'static str,
    /// Drops a plugin's saved answers, back to its manifest defaults.
    pub reset_defaults: &'static str,
    /// Empty list: what to do instead.
    pub empty: &'static str,
    pub empty_hint: &'static str,
    /// The one command that scaffolds a plugin. A command, not prose, so it is
    /// deliberately the same string in both languages.
    pub cli_hint: &'static str,
    /// The selected plugin's own settings card.
    pub settings_heading: &'static str,
    pub no_settings: &'static str,
}

impl PluginSettingsStrings {
    /// Returns the static Plugins page strings for `lang`.
    pub const fn for_lang(lang: Language) -> &'static Self {
        match lang {
            Language::En => &PLUGIN_SETTINGS_EN,
            Language::Tr => &PLUGIN_SETTINGS_TR,
        }
    }
}

const PLUGIN_SETTINGS_EN: PluginSettingsStrings = PluginSettingsStrings {
    page_title: "Plugins",
    blurb: "Small programs that put their own faces, pods and alerts in the notch. Venu runs \
            only what you install here.",
    enable_host: "Enable Plugin Host",
    enable_host_hint: "Off, no plugin is discovered or run. The plugins you installed and their \
                       settings are kept.",
    host_off_hint: "The plugin host is off, so nothing below is running.",
    folder_heading: "Plugin folder",
    reload_all: "Reload All",
    open_folder: "Open Folder",
    reloaded: "Plugins reloaded.",
    overlay_off: "List refreshed here. Venu isn't running, so the notch was not updated.",
    open_failed: "Could not open the plugin folder.",
    installed_heading: "Installed Plugins",
    running: "Active",
    disabled: "Disabled",
    reset_defaults: "Reset Defaults",
    empty: "No plugins installed",
    empty_hint: "Drop a plugin folder here, or start one from the command line:",
    cli_hint: "CLI: venu --plugins new <id>",
    settings_heading: "Settings",
    no_settings: "No configurable settings",
};

const PLUGIN_SETTINGS_TR: PluginSettingsStrings = PluginSettingsStrings {
    page_title: "Eklentiler",
    blurb: "\u{00C7}enti\u{011F}e kendi y\u{00FC}zlerini, podlar\u{0131}n\u{0131} ve \
            uyar\u{0131}lar\u{0131}n\u{0131} ekleyen k\u{00FC}\u{00E7}\u{00FC}k programlar. \
            Venu yaln\u{0131}zca burada kurduklar\u{0131}n\u{0131} \u{00E7}al\u{0131}\u{015F}t\u{0131}r\u{0131}r.",
    enable_host: "Eklenti Motorunu Etkinle\u{015F}tir",
    enable_host_hint: "Kapal\u{0131}yken hi\u{00E7}bir eklenti bulunmaz veya \
                       \u{00E7}al\u{0131}\u{015F}t\u{0131}r\u{0131}lmaz. Kurdu\u{011F}unuz \
                       eklentiler ve ayarlar\u{0131} korunur.",
    host_off_hint: "Eklenti motoru kapal\u{0131}, a\u{015F}a\u{011F}\u{0131}dakilerin \
                    hi\u{00E7}biri \u{00E7}al\u{0131}\u{015F}m\u{0131}yor.",
    folder_heading: "Eklenti klas\u{00F6}r\u{00FC}",
    reload_all: "T\u{00FC}m\u{00FC}n\u{00FC} Yenile",
    open_folder: "Klas\u{00F6}r\u{00FC} A\u{00E7}",
    reloaded: "Eklentiler yenilendi.",
    overlay_off: "Liste burada yenilendi. Venu \u{00E7}al\u{0131}\u{015F}mad\u{0131}\u{011F}\u{0131} \
                  i\u{00E7}in \u{00E7}entik g\u{00FC}ncellenmedi.",
    open_failed: "Eklenti klas\u{00F6}r\u{00FC} a\u{00E7}\u{0131}lamad\u{0131}.",
    installed_heading: "Y\u{00FC}kl\u{00FC} Eklentiler",
    running: "Etkin",
    disabled: "Devre D\u{0131}\u{015F}\u{0131}",
    reset_defaults: "Varsay\u{0131}lanlara S\u{0131}f\u{0131}rla",
    empty: "Y\u{00FC}kl\u{00FC} eklenti yok",
    empty_hint: "Buraya bir eklenti klas\u{00F6}r\u{00FC} b\u{0131}rak\u{0131}n veya komut \
                 sat\u{0131}r\u{0131}ndan olu\u{015F}turun:",
    cli_hint: "CLI: venu --plugins new <id>",
    settings_heading: "Ayarlar",
    no_settings: "Yap\u{0131}land\u{0131}r\u{0131}labilir ayar yok",
};

#[cfg(test)]
mod tests {
    use super::*;

    /// Pulls every quoted literal out of a value's `Debug` output.
    ///
    /// The translation tables are structs of `&'static str` (plus fixed-size
    /// string arrays); `Language` and the numbers never print in quotes. So a
    /// derived `Debug` dump is a complete, field-ordered listing of the strings
    /// without hand-copying ~90 field names, which would silently go stale the
    /// moment a field is added. Escapes are kept verbatim — only emptiness and
    /// equality matter here.
    fn literals_in_debug(debug: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut current = String::new();
        let mut inside = false;
        let mut escaped = false;
        for ch in debug.chars() {
            if !inside {
                if ch == '"' {
                    inside = true;
                    current.clear();
                }
                continue;
            }
            if escaped {
                current.push(ch);
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                out.push(std::mem::take(&mut current));
                inside = false;
            } else {
                current.push(ch);
            }
        }
        out
    }

    /// Every string a table holds, in declaration order.
    fn strings_of<T: std::fmt::Debug>(table: &T) -> Vec<String> {
        literals_in_debug(&format!("{table:?}"))
    }

    /// The four tables with their minimum expected string count. The floor is
    /// what a full table holds today; it exists so the walk cannot pass
    /// vacuously if `Debug` ever stops listing the fields.
    fn tables_for(lang: Language) -> Vec<(&'static str, Vec<String>, usize)> {
        vec![
            ("NotchStrings", strings_of(NotchStrings::for_lang(lang)), 90),
            ("MenuStrings", strings_of(MenuStrings::for_lang(lang)), 16),
            ("TrayStrings", strings_of(TrayStrings::for_lang(lang)), 7),
            (
                "SettingsChromeStrings",
                strings_of(SettingsChromeStrings::for_lang(lang)),
                21,
            ),
            (
                "PluginSettingsStrings",
                strings_of(PluginSettingsStrings::for_lang(lang)),
                20,
            ),
        ]
    }

    #[test]
    fn every_translated_field_is_populated_in_every_language() {
        for lang in Language::ALL {
            for (name, strings, floor) in tables_for(lang) {
                assert!(
                    strings.len() >= floor,
                    "{name} exposed only {} strings for {} (expected at least {floor})",
                    strings.len(),
                    lang.code()
                );
                for (index, value) in strings.iter().enumerate() {
                    assert!(
                        !value.is_empty(),
                        "{name}[{index}] is empty for {}",
                        lang.code()
                    );
                    assert!(
                        !value.trim().is_empty(),
                        "{name}[{index}] is whitespace-only for {}",
                        lang.code()
                    );
                }
            }
        }
    }

    #[test]
    fn each_table_is_bound_to_the_language_it_was_asked_for() {
        for lang in Language::ALL {
            assert_eq!(NotchStrings::for_lang(lang).lang, lang);
        }
    }

    #[test]
    fn turkish_translation_is_not_a_copy_of_english() {
        let en = NotchStrings::for_lang(Language::En);
        let tr = NotchStrings::for_lang(Language::Tr);

        // The vast majority of the notch table must actually be translated:
        // a half-copied table (the failure mode of "add field, forget TR")
        // fails here even when every field is non-empty.
        let en_strings = strings_of(en);
        let tr_strings = strings_of(tr);
        assert_eq!(
            en_strings.len(),
            tr_strings.len(),
            "EN and TR tables must expose the same fields"
        );
        let identical = en_strings
            .iter()
            .zip(tr_strings.iter())
            .filter(|(a, b)| a == b)
            .count();
        assert!(
            identical * 3 < en_strings.len(),
            "{identical} of {} notch strings are identical in EN and TR",
            en_strings.len()
        );

        // Representative user-facing fields, by name.
        assert_ne!(en.empty_focus, tr.empty_focus);
        assert_ne!(en.media_empty_title, tr.media_empty_title);
        assert_ne!(en.notif_heading, tr.notif_heading);
        assert_ne!(en.toggles_heading, tr.toggles_heading);
        assert_ne!(en.usage_title, tr.usage_title);
        assert_ne!(en.shelf_empty_title, tr.shelf_empty_title);
        assert_ne!(en.clip_off_title, tr.clip_off_title);
        assert_ne!(en.weekdays, tr.weekdays);
        assert_ne!(en.weekdays_short, tr.weekdays_short);
        assert_ne!(en.months, tr.months);

        let en_menu = MenuStrings::for_lang(Language::En);
        let tr_menu = MenuStrings::for_lang(Language::Tr);
        assert_ne!(en_menu.open_settings, tr_menu.open_settings);
        assert_ne!(en_menu.quit_venu, tr_menu.quit_venu);
        assert_ne!(en_menu.clear_clipboard, tr_menu.clear_clipboard);

        let en_tray = TrayStrings::for_lang(Language::En);
        let tr_tray = TrayStrings::for_lang(Language::Tr);
        assert_ne!(en_tray.open_toggle_notch, tr_tray.open_toggle_notch);
        assert_ne!(en_tray.tooltip, tr_tray.tooltip);

        let en_chrome = SettingsChromeStrings::for_lang(Language::En);
        let tr_chrome = SettingsChromeStrings::for_lang(Language::Tr);
        assert_ne!(en_chrome.search_placeholder, tr_chrome.search_placeholder);
        assert_ne!(en_chrome.no_results, tr_chrome.no_results);
        assert_ne!(en_chrome.settings_subtitle, tr_chrome.settings_subtitle);
    }

    #[test]
    fn plugin_settings_page_is_translated_into_turkish() {
        let en = PluginSettingsStrings::for_lang(Language::En);
        let tr = PluginSettingsStrings::for_lang(Language::Tr);

        // The English wording the Stitch screen specifies, field by field.
        assert_eq!(en.page_title, "Plugins");
        assert_eq!(en.enable_host, "Enable Plugin Host");
        assert_eq!(en.reload_all, "Reload All");
        assert_eq!(en.open_folder, "Open Folder");
        assert_eq!(en.installed_heading, "Installed Plugins");
        assert_eq!(en.running, "Active");
        assert_eq!(en.disabled, "Disabled");
        assert_eq!(en.reset_defaults, "Reset Defaults");
        assert_eq!(en.empty, "No plugins installed");
        assert_eq!(en.settings_heading, "Settings");
        assert_eq!(en.no_settings, "No configurable settings");
        assert_eq!(en.cli_hint, "CLI: venu --plugins new <id>");

        assert_eq!(tr.page_title, "Eklentiler");
        assert_eq!(tr.installed_heading, "Y\u{00FC}kl\u{00FC} Eklentiler");
        assert_eq!(tr.running, "Etkin");
        assert_eq!(tr.disabled, "Devre D\u{0131}\u{015F}\u{0131}");
        assert_eq!(tr.settings_heading, "Ayarlar");

        // Every field must be translated. The CLI hint is a command, not
        // prose, so it is the one string allowed to be identical — anything
        // else identical is a forgotten translation.
        let en_strings = strings_of(en);
        let tr_strings = strings_of(tr);
        assert_eq!(en_strings.len(), tr_strings.len());
        for (a, b) in en_strings.iter().zip(tr_strings.iter()) {
            if a == b {
                assert!(
                    a.contains("venu --plugins"),
                    "untranslated Plugins string: {a:?}"
                );
            }
        }
    }

    #[test]
    fn language_codes_and_serde_round_trip() {
        assert_eq!(Language::default(), Language::En);
        for lang in Language::ALL {
            assert!(!lang.code().is_empty());
            assert!(!lang.label().is_empty());
            let json = serde_json::to_string(&lang).unwrap();
            let back: Language = serde_json::from_str(&json).unwrap();
            assert_eq!(back, lang);
        }
        assert_eq!(
            serde_json::from_str::<Language>("\"tr\"").unwrap(),
            Language::Tr
        );
    }

    #[test]
    fn translation_tables_have_non_empty_entries() {
        for lang in Language::ALL {
            let n = NotchStrings::for_lang(lang);
            assert!(n.weekdays.iter().all(|w| !w.is_empty()));
            assert!(n.weekdays_short.iter().all(|w| !w.is_empty()));
            assert!(n.months.iter().all(|m| !m.is_empty()));
            assert!(!n.usage_title.is_empty());
            assert!(!n.usage_stale.is_empty());
            assert!(!n.empty_focus.is_empty());
            assert!(!n.cal_unset_body.is_empty());

            let m = MenuStrings::for_lang(lang);
            assert!(!m.open_settings.is_empty());
            assert!(!m.quit_venu.is_empty());

            let t = TrayStrings::for_lang(lang);
            assert!(!t.open_toggle_notch.is_empty());
            assert!(!t.tooltip.is_empty());

            let c = SettingsChromeStrings::for_lang(lang);
            assert!(!c.search_placeholder.is_empty());
            assert!(!c.no_results.is_empty());
        }
    }

    #[test]
    fn english_baseline_strings_match_legacy_wording() {
        let en = NotchStrings::for_lang(Language::En);
        assert_eq!(en.empty_focus, "What are you working on?");
        assert_eq!(en.media_empty_title, "NOTHING PLAYING");
        assert_eq!(en.notif_heading, "NOTIFICATIONS");
        assert_eq!(en.toggles_heading, "QUICK TOGGLES");
        assert_eq!(en.timer_round(2, 4), "FOCUS  \u{00B7}  ROUND 2 OF 4");

        let tr = NotchStrings::for_lang(Language::Tr);
        assert_eq!(tr.timer_round(2, 4), "ODAK  \u{00B7}  TUR 2 / 4");
        assert_eq!(tr.usage_title, "AI KULLANIMI");
    }
}
