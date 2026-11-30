use eframe::egui::{
    self, Align, Align2, Color32, Frame, Layout, Margin, Rect, RichText, Rounding, Sense, Stroke,
    Vec2,
};
use parking_lot::RwLock;
use std::sync::Arc;

use std::sync::atomic::{AtomicBool, Ordering};

use venu_core::config::AppConfig;
use venu_core::i18n::{Language, PluginSettingsStrings, SettingsChromeStrings};

pub mod color_picker;
pub mod control_pages;
pub mod effect_preview;
pub mod filedlg;
pub mod font_setup;
pub mod glass;
pub mod notch_preview;
mod page_appearance;
mod page_edge;
mod page_flash;
mod page_general;
mod page_notifications;
mod page_plugins;
mod page_prefs;
mod page_slides;
mod page_usage;
pub mod theme;
pub mod wallpaper;
pub static SHOW_REQUESTED: AtomicBool = AtomicBool::new(false);
pub use crate::flash::FLASH_PREVIEW_REQUESTED;
static EGUI_CTX: parking_lot::RwLock<Option<egui::Context>> = parking_lot::RwLock::new(None);

pub fn get_egui_context() -> Option<egui::Context> {
    EGUI_CTX.read().clone()
}

/// Wake an existing Settings viewport after it has been hidden.
pub fn wake_settings_window() -> bool {
    SHOW_REQUESTED.store(true, Ordering::SeqCst);
    if let Some(ctx) = get_egui_context() {
        ctx.request_repaint();
        true
    } else {
        false
    }
}

/// Open the Venu Settings window on Linux (`eframe`), saving changes to disk
/// and setting `dirty` whenever the configuration is modified.
pub fn open_settings_window(config: Arc<RwLock<AppConfig>>, dirty: Arc<AtomicBool>) {
    open_settings_window_with_callback(config, dirty, None);
}

/// Convenience wrapper for launching Settings from a standalone `--settings` process.
pub fn open_settings_standalone(config: AppConfig) {
    crate::calendar_bridge::init();
    let shared_cfg = Arc::new(RwLock::new(config));
    let dirty = Arc::new(AtomicBool::new(false));
    open_settings_window(shared_cfg, dirty);
}

/// Open the Venu Settings window with an optional `on_config_changed` callback.
pub fn open_settings_window_with_callback(
    config: Arc<RwLock<AppConfig>>,
    dirty: Arc<AtomicBool>,
    on_config_changed: Option<Arc<dyn Fn() + Send + Sync>>,
) {
    let viewport = glass::configure_viewport(
        egui::ViewportBuilder::default()
            .with_inner_size(WINDOW_SIZE)
            .with_min_inner_size([680.0, 480.0])
            .with_decorations(false)
            .with_resizable(true)
            .with_title("Venu - Settings"),
    );
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let _ = eframe::run_native(
        "Venu - Settings",
        options,
        Box::new(move |cc| {
            let mut app = SettingsApp::new(cc, Arc::clone(&config), Arc::clone(&dirty), true);
            app.on_config_changed = on_config_changed.clone();
            Ok(Box::new(app))
        }),
    );
}

pub(super) mod linux_stats {
    use crate::power::LinuxPowerProvider;
    use crate::stats::LinuxSystemStats;
    use std::cell::RefCell;
    use venu_core::platform::{PowerProvider, StatsSnapshot, SystemStats};

    thread_local! {
        static STATS: RefCell<LinuxSystemStats> = RefCell::new(LinuxSystemStats::new());
        static POWER: RefCell<LinuxPowerProvider> = RefCell::new(LinuxPowerProvider::new());
    }

    pub fn snapshot() -> StatsSnapshot {
        STATS.with(|s| s.borrow_mut().sample())
    }

    pub fn power_summary(lang: venu_core::i18n::Language) -> (String, &'static str) {
        let p = POWER.with(|p| p.borrow().power_state());
        match (p.battery_percent, p.on_ac, p.charging) {
            (Some(pct), _, true) => (
                format!("{pct}%"),
                lang.pick("Charging", "\u{015e}arj oluyor"),
            ),
            (Some(pct), true, false) => (
                format!("{pct}%"),
                lang.pick("Plugged in", "Fi\u{015f}e tak\u{0131}l\u{0131}"),
            ),
            (Some(pct), false, false) => (format!("{pct}%"), lang.pick("On battery", "Pilde")),
            (None, true, _) => (
                "AC".to_owned(),
                lang.pick("Wall power", "\u{015e}ebeke g\u{00fc}c\u{00fc}"),
            ),
            (None, false, _) => ("\u{2014}".to_owned(), lang.pick("Unknown", "Bilinmiyor")),
        }
    }
}

pub fn setup_custom_fonts(ctx: &egui::Context) {
    font_setup::setup_custom_fonts(ctx);
}

/// The settings window's fixed size, in points. Big enough that the longest
/// tab needs only a short scroll, small enough to float beside the notch
/// without covering what is being tuned.
pub const WINDOW_SIZE: [f32; 2] = [940.0, 640.0];

/// The smallest the window can be dragged to.
pub const MIN_WINDOW_SIZE: [f32; 2] = [720.0, 480.0];

/// How close to an edge the pointer has to be to resize the window. The
/// window has no system frame, so it draws its own grips.
const RESIZE_GRIP: f32 = 6.0;

/// Narrowest a page lays out at; a narrower window scrolls it sideways.
const PAGE_MIN_WIDTH: f32 = 470.0;

const SIDEBAR_WIDTH: f32 = 224.0;

/// The label column of a [`SettingsApp::slider_line`]. Fixed, so every slider
/// on a page starts at the same x whatever its label says.
pub(super) const SLIDER_LABEL_WIDTH: f32 = 72.0;

/// Room left beside a slider for its value readout.
const SLIDER_VALUE_WIDTH: f32 = 84.0;

/// Width of a slider's value box. Fixed, so a page's sliders end on the same
/// edge as its dropdowns and colour buttons.
const SLIDER_VALUE_BOX: f32 = 76.0;

/// Accents offered as one-click swatches. Anything else is one click further,
/// in the full picker beside them.
pub(super) const ACCENT_PRESETS: [[f32; 4]; 8] = [
    [0.463, 0.580, 0.980, 1.0], // periwinkle, the default
    [0.220, 0.741, 0.973, 1.0], // cyan, the logo's
    [0.204, 0.827, 0.600, 1.0], // mint
    [0.639, 0.902, 0.208, 1.0], // lime
    [0.984, 0.749, 0.141, 1.0], // amber
    [0.976, 0.451, 0.086, 1.0], // orange
    [0.957, 0.247, 0.369, 1.0], // rose
    [0.659, 0.333, 0.969, 1.0], // violet
];

/// On/off switches in place of egui's checkboxes: a pill track that fills
/// with the accent, and a round knob that slides across. Named so a call site
/// reads like the checkbox it replaced.
trait ToggleExt {
    fn toggle(&mut self, on: &mut bool, label: impl Into<egui::WidgetText>) -> egui::Response;
}

impl ToggleExt for egui::Ui {
    fn toggle(&mut self, on: &mut bool, label: impl Into<egui::WidgetText>) -> egui::Response {
        let label: egui::WidgetText = label.into();
        let track = Vec2::new(32.0, 18.0);
        let galley = (!label.is_empty()).then(|| {
            label.into_galley(
                self,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                egui::TextStyle::Body,
            )
        });
        let text_width = galley.as_ref().map_or(0.0, |g| g.size().x + 10.0);
        let size = Vec2::new(track.x + text_width, track.y.max(20.0));
        let (rect, mut response) = self.allocate_exact_size(size, Sense::click());
        if response.clicked() {
            *on = !*on;
            response.mark_changed();
        }
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::Checkbox, self.is_enabled(), *on, "")
        });

        let t = self.ctx().animate_bool_with_time(response.id, *on, 0.16);
        let hover = response.hovered() && self.is_enabled();
        let fade = if self.is_enabled() { 1.0 } else { 0.4 };
        let track_rect = Rect::from_min_size(
            egui::pos2(rect.left(), rect.center().y - track.y * 0.5),
            track,
        );
        let off = if hover {
            Color32::from_white_alpha(46)
        } else {
            Color32::from_white_alpha(32)
        };
        self.painter().rect_filled(
            track_rect,
            Rounding::same(track.y * 0.5),
            lerp_color(off, theme::accent(), t).gamma_multiply(fade),
        );
        let radius = track.y * 0.5 - 2.5;
        let x = egui::lerp(
            (track_rect.left() + radius + 2.5)..=(track_rect.right() - radius - 2.5),
            t,
        );
        self.painter().circle_filled(
            egui::pos2(x, track_rect.center().y),
            radius,
            Color32::WHITE.gamma_multiply(fade),
        );

        if let Some(galley) = galley {
            let pos = egui::pos2(
                track_rect.right() + 10.0,
                rect.center().y - galley.size().y * 0.5,
            );
            self.painter()
                .galley(pos, galley, theme::text_primary().gamma_multiply(fade));
        }
        response
    }
}

/// Rounding of the window's own corners, which Windows 11 applies; the hairline
/// frame is drawn to match.
const WINDOW_ROUNDING: f32 = 8.0;

/// The parts of the app, from the user's point of view. Every page belongs to
/// one, and the rail shows them as labelled groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Group {
    Notch,
    Screen,
    App,
}

impl Group {
    fn label_for(self, lang: Language) -> &'static str {
        let c = SettingsChromeStrings::for_lang(lang);
        match self {
            Group::Notch => c.group_notch,
            Group::Screen => c.group_screen,
            Group::App => c.group_app,
        }
    }
}

/// The glyph drawn beside a page in the rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Icon {
    Notch,
    Palette,
    Layers,
    Bell,
    Monitor,
    Bolt,
    Plug,
    Gear,
}

/// One tab of a page: a short set of controls with a single purpose.
struct Tab {
    title: &'static str,
    title_tr: &'static str,
    /// What someone might type to find this tab, beyond its title: the names
    /// of the controls on it, and what people tend to call them.
    keywords: &'static str,
    keywords_tr: &'static str,
    draw: fn(&mut egui::Ui, &mut PageCtx<'_>),
}

impl Tab {
    const fn label(&self, lang: Language) -> &'static str {
        lang.pick(self.title, self.title_tr)
    }
}

/// One entry in the rail.
///
/// This is the scalability story: a new feature is one entry in [`PAGES`], or
/// one more tab on a page, and one function. Nothing else — not the rail, the
/// tab bar, search or the transitions — has to learn about it.
struct Page {
    group: Group,
    title: &'static str,
    title_tr: &'static str,
    /// One line under the heading saying what this page is for. Worth writing
    /// properly: it is the only chance to explain a page before the user has
    /// to guess from its name.
    blurb: &'static str,
    blurb_tr: &'static str,
    icon: Icon,
    tabs: &'static [Tab],
}

impl Page {
    const fn label(&self, lang: Language) -> &'static str {
        lang.pick(self.title, self.title_tr)
    }

    const fn description(&self, lang: Language) -> &'static str {
        lang.pick(self.blurb, self.blurb_tr)
    }
}

/// Everything a page is allowed to touch. Passed as one struct so adding a
/// shared resource later does not mean editing every page signature.
pub(super) struct PageCtx<'a> {
    pub(super) cfg: &'a mut AppConfig,
    /// Set by any page that edited the config, so the shell knows to save.
    pub(super) changed: &'a mut bool,
    pub(super) temp_text: &'a mut String,
    pub(super) preview: &'a mut wallpaper::PreviewCache,
    /// Which shortcut is listening for keys, by its index.
    pub(super) recording_hotkey: &'a mut Option<usize>,
    /// The plugins found on disk, kept between frames by the Plugins page.
    ///
    /// Restricted to the settings window's own modules: `PluginCache` is a
    /// page detail, not part of the crate's surface.
    pub(in crate::gui) plugins: &'a mut page_plugins::PluginCache,
}

/// The rail, top to bottom. Order here is order on screen.
const PAGES: &[Page] = &[
    Page {
        group: Group::Notch,
        title: "General",
        title_tr: "Genel",
        blurb: "A pill fused to the top of your screen. Click or rest the cursor on it to open \
                it, scroll to move between slides, right-click for its menu.",
        blurb_tr: "Ekran\u{0131}n \u{00fc}st\u{00fc}ne yerle\u{015f}en kaps\u{00fc}l. A\u{00e7}mak i\u{00e7}in t\u{0131}kla veya imleci beklet, slaytlar aras\u{0131} kayd\u{0131}r, men\u{00fc} i\u{00e7}in sa\u{011f} t\u{0131}kla.",
        icon: Icon::Notch,
        tabs: &[
            Tab {
                title: "Behaviour",
                title_tr: "Davran\u{0131}\u{015f}",
                keywords: "show notch enable on off keep above always on top click through \
                           pass scroll wheel switch slides default collapsed face rest",
                keywords_tr: "\u{00e7}enti\u{011f}i g\u{00f6}ster etkinle\u{015f}tir her zaman \u{00fc}stte t\u{0131}klama ge\u{00e7}i\u{015f}i varsay\u{0131}lan kapal\u{0131} y\u{00fc}z",
                draw: SettingsApp::tab_notch_behaviour,
            },
            Tab {
                title: "Controls",
                title_tr: "Kontroller",
                keywords: "open close click hover delay accidental fullscreen full screen game \
                           esc escape outside leave automatic click through pass through reset \
                           scroll wheel pages mouse middle click back forward side button ctrl \
                           alt shift trigger keyboard shortcut hotkey global toggle pause right \
                           click context menu",
                keywords_tr: "a\u{00e7} kapat t\u{0131}klama \u{00fc}zerine gelme gecikme tam ekran esc d\u{0131}\u{015f}ar\u{0131} fare tekerlek k\u{0131}sayol tu\u{015f} ba\u{011f}lam men\u{00fc}s\u{00fc}",
                draw: SettingsApp::tab_notch_controls,
            },
            Tab {
                title: "Features",
                title_tr: "\u{00d6}zellikler",
                keywords: "features slides order reorder drag arrange show hide on off add \
                           remove deck carousel faces media clock usage stats timer calendar \
                           shelf clipboard quick toggles",
                keywords_tr: "\u{00f6}zellikler slaytlar s\u{0131}ra s\u{00fc}r\u{00fc}kle g\u{00f6}ster gizle medya saat kullan\u{0131}m istatistik zamanlay\u{0131}c\u{0131} takvim raf pano h\u{0131}zl\u{0131} anahtarlar",
                draw: SettingsApp::tab_notch_features,
            },
            Tab {
                title: "Size",
                title_tr: "Boyut",
                keywords: "width height collapsed expanded pill panel dimensions",
                keywords_tr: "geni\u{015f}lik y\u{00fc}kseklik daralt\u{0131}lm\u{0131}\u{015f} geni\u{015f}letilmi\u{015f} kaps\u{00fc}l panel boyutlar",
                draw: SettingsApp::tab_notch_size,
            },
            Tab {
                title: "Position",
                title_tr: "Konum",
                keywords: "monitor display screen align left centre center right offset \
                           placement",
                keywords_tr: "monit\u{00f6}r ekran hizalama sol orta sa\u{011f} kayd\u{0131}rma yerle\u{015f}im",
                draw: SettingsApp::tab_notch_position,
            },
            Tab {
                title: "Layout",
                title_tr: "D\u{00fc}zen",
                keywords: "split pill segments multiple items several faces left right side \
                           satellite pods live activities agent claude codex timer calendar \
                           media now playing beside notch",
                keywords_tr: "b\u{00f6}l\u{00fc}nm\u{00fc}\u{015f} kaps\u{00fc}l segmentler uydu kaps\u{00fc}ller canl\u{0131} etkinlik ajan zamanlay\u{0131}c\u{0131} takvim medya",
                draw: SettingsApp::tab_notch_layout,
            },
        ],
    },
    Page {
        group: Group::Notch,
        title: "Appearance",
        title_tr: "G\u{00f6}r\u{00fc}n\u{00fc}m",
        blurb: "How the notch looks: its finish, colours and type, and the border effects it \
                plays on its own.",
        blurb_tr: "\u{00c7}enti\u{011f}in g\u{00f6}r\u{00fc}n\u{00fc}m\u{00fc}: y\u{00fc}zeyi, renkleri, yaz\u{0131} tipi ve kenar efektleri.",
        icon: Icon::Palette,
        tabs: &[
            Tab {
                title: "Style",
                title_tr: "Stil",
                keywords: "theme surface dark light frosted transparent blurred acrylic glass \
                           accent panel colour color font typeface 24-hour clock collapse delay",
                keywords_tr: "tema y\u{00fc}zey koyu a\u{00e7}\u{0131}k buzlu \u{015f}effaf bulan\u{0131}k cam vurgu rengi yaz\u{0131} tipi font 24 saat",
                draw: SettingsApp::tab_notch_style,
            },
            Tab {
                title: "Shape",
                title_tr: "\u{015e}ekil",
                keywords: "shape roundness rounded corners radius shoulders curve fused bezel \
                           outline border hairline sheen highlight shadow depth pill soft sharp \
                           classic preset look",
                keywords_tr: "\u{015f}ekil yuvarlak k\u{00f6}\u{015f}e yar\u{0131}\u{00e7}ap omuz \u{00e7}er\u{00e7}eve parlakl\u{0131}k g\u{00f6}lge derinlik kaps\u{00fc}l",
                draw: SettingsApp::tab_notch_shape,
            },
            Tab {
                title: "Border effects",
                title_tr: "Kenar efektleri",
                keywords: "rainbow rgb glass reflection shine sweep breathe glow animation \
                           interval continuous loop duration preview aurora comet neon \
                           heartbeat fire pill only open panel",
                keywords_tr: "g\u{00f6}kku\u{015f}a\u{011f}\u{0131} rgb yans\u{0131}ma par\u{0131}lt\u{0131} s\u{00fc}p\u{00fc}rme nefes animasyon s\u{00fc}re \u{00f6}nizleme",
                draw: SettingsApp::tab_notch_effects,
            },
        ],
    },
    Page {
        group: Group::Notch,
        title: "Slides",
        title_tr: "Slaytlar",
        blurb: "The faces the notch carries, the order the scroll wheel walks through them, \
                and what each one shows.",
        blurb_tr: "\u{00c7}enti\u{011f}in ta\u{015f}\u{0131}d\u{0131}\u{011f}\u{0131} y\u{00fc}zler, tekerlek ge\u{00e7}i\u{015f} s\u{0131}ras\u{0131} ve her birinin g\u{00f6}sterdikleri.",
        icon: Icon::Layers,
        tabs: &[
            Tab {
                title: "Status",
                title_tr: "Durum",
                keywords: "focus heading one line task list on deck todo checklist",
                keywords_tr: "odak ba\u{015f}l\u{0131}k g\u{00f6}rev listesi s\u{0131}rada yap\u{0131}lacaklar",
                draw: SettingsApp::tab_slides_status,
            },
            Tab {
                title: "Now Playing",
                title_tr: "\u{015e}imdi \u{00c7}al\u{0131}yor",
                keywords: "media music player song video youtube spotify wave equaliser \
                           equalizer bars album cover thumbnail timeline size",
                keywords_tr: "medya m\u{00fc}zik oynat\u{0131}c\u{0131} \u{015f}ark\u{0131} video dalga ekolayzer alb\u{00fc}m kapa\u{011f}\u{0131}",
                draw: SettingsApp::tab_slides_media,
            },
            Tab {
                title: "Shelf",
                title_tr: "Raf",
                keywords: "shelf pin files folders apps shortcuts scripts bat screenshots \
                           downloads recent launcher drop copy",
                keywords_tr: "raf sabitle dosya klas\u{00f6}r uygulama k\u{0131}sayol betik ekran g\u{00f6}r\u{00fc}nt\u{00fc}s\u{00fc}",
                draw: SettingsApp::tab_slides_shelf,
            },
            Tab {
                title: "Clipboard",
                title_tr: "Pano",
                keywords: "clipboard history copy paste text snippets private",
                keywords_tr: "pano ge\u{00e7}mi\u{015f} kopyala yap\u{0131}\u{015f}t\u{0131}r metin gizli",
                draw: SettingsApp::tab_slides_clipboard,
            },
            Tab {
                title: "Wallpaper",
                title_tr: "Duvar Ka\u{011f}\u{0131}d\u{0131}",
                keywords: "image picture photo caption crop",
                keywords_tr: "g\u{00f6}rsel resim foto\u{011f}raf a\u{00e7}\u{0131}klama k\u{0131}rpma",
                draw: SettingsApp::tab_slides_wallpaper,
            },
            Tab {
                title: "Moving text",
                title_tr: "Kayan Yaz\u{0131}",
                keywords: "marquee scrolling text size override",
                keywords_tr: "kayan yaz\u{0131} metin boyut ge\u{00e7}ersiz k\u{0131}lma",
                draw: SettingsApp::tab_slides_marquee,
            },
            Tab {
                title: "Stats",
                title_tr: "\u{0130}statistikler",
                keywords: "cpu ram memory gpu power battery system usage monitor",
                keywords_tr: "i\u{015f}lemci bellek ram ekran kart\u{0131} g\u{00fc}\u{00e7} pil sistem",
                draw: SettingsApp::page_app_stats,
            },
            Tab {
                title: "Timer",
                title_tr: "Zamanlay\u{0131}c\u{0131}",
                keywords: "pomodoro focus timer break rounds countdown",
                keywords_tr: "pomodoro odak zamanlay\u{0131}c\u{0131} mola tur geri say\u{0131}m",
                draw: SettingsApp::tab_slides_timer,
            },
            Tab {
                title: "Calendar",
                title_tr: "Takvim",
                keywords: "calendar events meetings ical ics google outlook agenda",
                keywords_tr: "takvim etkinlik toplant\u{0131} ajanda",
                draw: SettingsApp::tab_slides_calendar,
            },
            Tab {
                title: "AI Usage",
                title_tr: "AI Kullan\u{0131}m\u{0131}",
                keywords: "ai usage codexbar claude codex antigravity rate limit quota polling",
                keywords_tr: "ai kullan\u{0131}m codexbar claude codex antigravity kota limit sorgulama aral\u{0131}k",
                draw: SettingsApp::tab_slides_usage,
            },
        ],
    },
    Page {
        group: Group::Notch,
        title: "Notifications",
        title_tr: "Bildirimler",
        blurb: "Alerts from the apps you allow open the notch into a short-lived toast.",
        blurb_tr: "\u{0130}zin verdi\u{011f}in uygulamalardan gelen uyar\u{0131}lar \u{00e7}enti\u{011f}i k\u{0131}sa bir bildirim olarak a\u{00e7}ar.",
        icon: Icon::Bell,
        tabs: &[
            Tab {
                title: "General",
                title_tr: "Genel",
                keywords: "enable dynamic notifications alerts toast",
                keywords_tr: "bildirimler uyar\u{0131}lar bildirim baloncu\u{011f}u",
                draw: SettingsApp::tab_notif_general,
            },
            Tab {
                title: "Apps",
                title_tr: "Uygulamalar",
                keywords: "allowed apps whitelist antigravity codex claude cursor terminal \
                           vs code slack discord program colours colors badge",
                keywords_tr: "izinli uygulamalar beyaz liste renkler rozet",
                draw: SettingsApp::tab_notif_apps,
            },
            Tab {
                title: "Alerts",
                title_tr: "Uyar\u{0131}lar",
                keywords: "toast duration alert border animation glow drain battery charging \
                           low battery charger",
                keywords_tr: "s\u{00fc}re uyar\u{0131} kenar animasyonu parlama pil \u{015f}arj d\u{00fc}\u{015f}\u{00fc}k pil",
                draw: SettingsApp::tab_notif_alerts,
            },
            Tab {
                title: "Integration",
                title_tr: "Entegrasyon",
                keywords: "webhook server port http post test alert clear",
                keywords_tr: "webhook sunucu port test uyar\u{0131} temizle",
                draw: SettingsApp::tab_notif_integration,
            },
        ],
    },
    Page {
        group: Group::Screen,
        title: "Edge Marquee",
        title_tr: "Ekran Kenar \u{015e}eridi",
        blurb: "Strips of scrolling text pinned to the edges of the screen. Separate from the \
                notch, and switched on and off separately.",
        blurb_tr: "Ekran kenarlar\u{0131}na sabitlenen kayan yaz\u{0131} \u{015f}eritleri. \u{00c7}entikten ba\u{011f}\u{0131}ms\u{0131}z a\u{00e7}\u{0131}l\u{0131}p kapat\u{0131}l\u{0131}r.",
        icon: Icon::Monitor,
        tabs: &[
            Tab {
                title: "General",
                title_tr: "Genel",
                keywords: "show edge marquee enable edges top right bottom left strip \
                           thickness clearance margins padding",
                keywords_tr: "kenar \u{015f}eridi \u{00fc}st sa\u{011f} alt sol kal\u{0131}nl\u{0131}k bo\u{015f}luk kenarl\u{0131}k",
                draw: SettingsApp::tab_edge_general,
            },
            Tab {
                title: "Message",
                title_tr: "Mesaj",
                keywords: "text message presets spacing repeat gap",
                keywords_tr: "metin mesaj haz\u{0131}r ayarlar bo\u{015f}luk tekrar",
                draw: SettingsApp::tab_edge_message,
            },
            Tab {
                title: "Style",
                title_tr: "Stil",
                keywords: "font family size bold italic text colour color background",
                keywords_tr: "yaz\u{0131} tipi boyut kal\u{0131}n italik metin rengi arka plan",
                draw: SettingsApp::tab_edge_style,
            },
            Tab {
                title: "Motion",
                title_tr: "Hareket",
                keywords: "scroll speed reverse direction always on top click through",
                keywords_tr: "kayd\u{0131}rma h\u{0131}z\u{0131} ters y\u{00f6}n her zaman \u{00fc}stte t\u{0131}klama ge\u{00e7}i\u{015f}i",
                draw: SettingsApp::tab_edge_motion,
            },
        ],
    },
    Page {
        group: Group::Screen,
        title: "Flash Screen",
        title_tr: "H\u{0131}zl\u{0131} Hat\u{0131}rlat\u{0131}c\u{0131}",
        blurb: "Every so often, a line of text or an image appears in the middle of the \
                screen for a few seconds, then leaves on its own.",
        blurb_tr: "Belirli aral\u{0131}klarla ekran\u{0131}n ortas\u{0131}nda birka\u{00e7} saniye boyunca metin veya g\u{00f6}rsel g\u{00f6}sterir.",
        icon: Icon::Bolt,
        tabs: &[
            Tab {
                title: "General",
                title_tr: "Genel",
                keywords: "enable flashscreen reminders schedule interval every duration \
                           monitor always on top click through",
                keywords_tr: "hat\u{0131}rlat\u{0131}c\u{0131} zamanlama aral\u{0131}k s\u{00fc}re monit\u{00f6}r her zaman \u{00fc}stte",
                draw: SettingsApp::tab_flash_general,
            },
            Tab {
                title: "Content",
                title_tr: "\u{0130}\u{00e7}erik",
                keywords: "text image quote what appears message",
                keywords_tr: "metin g\u{00f6}rsel al\u{0131}nt\u{0131} mesaj",
                draw: SettingsApp::tab_flash_content,
            },
            Tab {
                title: "Style",
                title_tr: "Stil",
                keywords: "font type size bold italic colour color shine sweep background \
                           backdrop dim",
                keywords_tr: "yaz\u{0131} tipi boyut kal\u{0131}n italik renk parlama arka plan karartma",
                draw: SettingsApp::tab_flash_style,
            },
            Tab {
                title: "Animation",
                title_tr: "Animasyon",
                keywords: "animation enter exit fade zoom slide speed",
                keywords_tr: "animasyon giri\u{015f} \u{00e7}\u{0131}k\u{0131}\u{015f} solma yak\u{0131}nla\u{015f}t\u{0131}rma kayma h\u{0131}z",
                draw: SettingsApp::tab_flash_animation,
            },
        ],
    },
    Page {
        group: Group::App,
        // The page's own strings live in `PluginSettingsStrings`, so the rail
        // and the body cannot disagree about what the page is called.
        title: PluginSettingsStrings::for_lang(Language::En).page_title,
        title_tr: PluginSettingsStrings::for_lang(Language::Tr).page_title,
        blurb: PluginSettingsStrings::for_lang(Language::En).blurb,
        blurb_tr: PluginSettingsStrings::for_lang(Language::Tr).blurb,
        icon: Icon::Plug,
        tabs: &[Tab {
            title: PluginSettingsStrings::for_lang(Language::En).page_title,
            title_tr: PluginSettingsStrings::for_lang(Language::Tr).page_title,
            keywords: "plugins plugin extensions add-ons plugin host enable disable installed \
                       folder directory open reload rescan script poll push daemon interval \
                       settings reset defaults",
            keywords_tr: "eklenti eklentiler eklenti motoru etkinle\u{015f}tir devre d\u{0131}\u{015f}\u{0131} \
                          y\u{00fc}kl\u{00fc} klas\u{00f6}r yenile tara betik ayar s\u{0131}f\u{0131}rla",
            draw: SettingsApp::page_plugins,
        }],
    },
    Page {
        group: Group::App,
        title: "Preferences",
        title_tr: "Tercihler",
        blurb: "The settings window itself, starting with your desktop session, language, where \
                your settings are kept, and how to back them up or start over.",
        blurb_tr: "Ayarlar penceresi, dil se\u{00e7}imi, oturum ba\u{015f}lang\u{0131}c\u{0131}, yap\u{0131}land\u{0131}rma dosyas\u{0131} ve ayarlar\u{0131} yedekleme ya da s\u{0131}f\u{0131}rlama.",
        icon: Icon::Gear,
        tabs: &[
            Tab {
                title: "Window",
                title_tr: "Pencere",
                keywords: "language english turkish dil t\u{00fc}rk\u{00e7}e ingilizce glass blur \
                           transparency strength frosted opacity pin always on top floating",
                keywords_tr: "dil t\u{00fc}rk\u{00e7}e ingilizce cam bulan\u{0131}kl\u{0131}k saydaml\u{0131}k \u{00fc}stte sabitle pencere",
                draw: SettingsApp::tab_prefs_window,
            },
            Tab {
                title: "Startup",
                title_tr: "Ba\u{015f}lang\u{0131}\u{00e7}",
                keywords: "launch on startup sign in autostart boot",
                keywords_tr: "oturum a\u{00e7}\u{0131}l\u{0131}\u{015f}ta ba\u{015f}lat otomatik ba\u{015f}latma",
                draw: SettingsApp::tab_prefs_startup,
            },
            Tab {
                title: "Storage",
                title_tr: "Depolama",
                keywords: "settings file path config json copy backup export import restore \
                           reset defaults",
                keywords_tr: "ayar dosyas\u{0131} yol yap\u{0131}land\u{0131}rma json kopyala yedek \
                              d\u{0131}\u{015f}a aktar i\u{00e7}e aktar geri y\u{00fc}kle s\u{0131}f\u{0131}rla \
                              varsay\u{0131}lan",
                draw: SettingsApp::tab_prefs_storage,
            },
        ],
    },
];

/// Every tab whose title, page or keywords contain all the words of `query`,
/// as `(page, tab)` indices, in rail order.
fn search(query: &str) -> Vec<(usize, usize)> {
    let terms: Vec<String> = query.split_whitespace().map(|t| t.to_lowercase()).collect();
    if terms.is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for (p, page) in PAGES.iter().enumerate() {
        for (t, tab) in page.tabs.iter().enumerate() {
            let hay = format!(
                "{} {} {} {} {} {}",
                page.title, page.title_tr, tab.title, tab.title_tr, tab.keywords, tab.keywords_tr
            )
            .to_lowercase();
            if terms.iter().all(|term| hay.contains(term.as_str())) {
                hits.push((p, t));
            }
        }
    }
    hits
}

pub struct SettingsApp {
    config: Arc<RwLock<AppConfig>>,
    dirty: Arc<AtomicBool>,
    on_config_changed: Option<Arc<dyn Fn() + Send + Sync>>,
    temp_text: String,
    /// Index into [`PAGES`].
    active: usize,
    /// The open tab of every page, so coming back to a page lands on the tab
    /// it was left on.
    tabs: Vec<usize>,
    /// Runs 0 to 1 while content slides in. Held at 1 the rest of the time,
    /// so a settled window does no animation work at all.
    slide: f32,
    /// Where incoming content travels from, as a unit direction. A new tab
    /// comes in sideways, from the side it sits on in the tab bar; a new page
    /// rises from below. Direction is what makes the movement a small map
    /// rather than decoration.
    slide_from: Vec2,
    /// The palette in force last frame. The style is only rebuilt when this
    /// changes, which is while the glass slider moves and never otherwise.
    palette: Option<theme::Palette>,
    /// Decoded wallpaper, kept between frames so the preview does not re-read
    /// the file sixty times a second.
    preview: wallpaper::PreviewCache,
    /// The plugins found on disk. Only the Plugins page reads it, but it lives
    /// here so the list survives switching tabs and pages.
    plugin_cache: page_plugins::PluginCache,
    /// Whether the window is on screen. Venu is a tray app: most of the time
    /// this is false, and a hidden window has nothing worth redrawing.
    on_screen: bool,
    /// The search box. Non-empty, the rail lists matching tabs instead.
    query: String,
    /// `None` until the window exists and the blur has been asked for; then
    /// whether Windows agreed to it.
    blurred: Option<bool>,
    logo: Option<egui::TextureHandle>,
    /// The shortcut being recorded, if any.
    recording_hotkey: Option<usize>,
}

/// A strong ease-out — the same shape as `cubic-bezier(0.23, 1, 0.32, 1)`.
///
/// Almost all of the distance is covered in the first third of the duration,
/// so the movement reads as a response to the click rather than as a wait.
fn ease_out(t: f32) -> f32 {
    if t >= 1.0 {
        1.0
    } else {
        1.0 - 2f32.powf(-10.0 * t)
    }
}

/// The logo for the rail, decoded once at a size that stays crisp at 200%.
fn load_logo(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let image = image::load_from_memory(include_bytes!("../../assets/icon.png")).ok()?;
    let image = image
        .resize_exact(64, 64, image::imageops::FilterType::Lanczos3)
        .to_rgba8();
    let pixels = egui::ColorImage::from_rgba_unmultiplied([64, 64], image.as_raw());
    Some(ctx.load_texture("venu_logo", pixels, egui::TextureOptions::LINEAR))
}

impl SettingsApp {
    /// `on_screen` is false when Venu was started into the tray, which is what
    /// the sign-in entry does.
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        config: Arc<RwLock<AppConfig>>,
        dirty: Arc<AtomicBool>,
        on_screen: bool,
    ) -> Self {
        venu_core::startup_log::record_event("settings_gui_created");
        *EGUI_CTX.write() = Some(cc.egui_ctx.clone());
        setup_custom_fonts(&cc.egui_ctx);

        let mut style = (*cc.egui_ctx.style()).clone();
        style.spacing.item_spacing = Vec2::new(8.0, 8.0);
        style.spacing.button_padding = Vec2::new(12.0, 6.0);
        style.spacing.slider_width = 240.0;
        style.spacing.combo_width = 180.0;
        // Numbers read in Geist Mono, so a column of values lines up digit for
        // digit and a value that changes does not jitter its neighbours.
        style.drag_value_text_style = egui::TextStyle::Monospace;
        // Nothing here is text to copy, and selectable labels would swallow
        // the drags that move the window by its title bar.
        style.interaction.selectable_labels = false;
        cc.egui_ctx.set_style(style);

        let current_text = config.read().text.clone();
        Self {
            config,
            dirty,
            on_config_changed: None,
            temp_text: current_text,
            active: 0,
            tabs: vec![0; PAGES.len()],
            slide: 1.0,
            slide_from: Vec2::ZERO,
            palette: None,
            preview: wallpaper::PreviewCache::new(),
            plugin_cache: page_plugins::PluginCache::new(),
            on_screen,
            query: String::new(),
            blurred: None,
            logo: load_logo(&cc.egui_ctx),
            recording_hotkey: None,
        }
    }

    /// Write the configuration back to disk when anything in it changed, so
    /// closing the window never drops an edit. Safe to call more than once:
    /// `save` is a plain rewrite of the same file.
    fn save_if_dirty(&self) {
        if self.dirty.load(Ordering::Acquire) {
            self.config.read().save();
        }
    }

    /// Resize from any edge or corner: the window has no system frame, so
    /// it shows the resize cursor near an edge and hands a press there to
    /// Windows as a resize.
    fn resize_grips(ctx: &egui::Context) {
        use egui::viewport::ResizeDirection as Dir;
        let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
            return;
        };
        let screen = ctx.screen_rect();
        let near_left = pos.x - screen.left() <= RESIZE_GRIP;
        let near_right = screen.right() - pos.x <= RESIZE_GRIP;
        let near_top = pos.y - screen.top() <= RESIZE_GRIP;
        let near_bottom = screen.bottom() - pos.y <= RESIZE_GRIP;
        let dir = match (near_left, near_right, near_top, near_bottom) {
            (true, _, true, _) => Dir::NorthWest,
            (_, true, true, _) => Dir::NorthEast,
            (true, _, _, true) => Dir::SouthWest,
            (_, true, _, true) => Dir::SouthEast,
            (true, _, _, _) => Dir::West,
            (_, true, _, _) => Dir::East,
            (_, _, true, _) => Dir::North,
            (_, _, _, true) => Dir::South,
            _ => return,
        };
        ctx.set_cursor_icon(match dir {
            Dir::North | Dir::South => egui::CursorIcon::ResizeVertical,
            Dir::East | Dir::West => egui::CursorIcon::ResizeHorizontal,
            Dir::NorthWest | Dir::SouthEast => egui::CursorIcon::ResizeNwSe,
            Dir::NorthEast | Dir::SouthWest => egui::CursorIcon::ResizeNeSw,
        });
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
        }
    }

    pub(super) fn section_title(ui: &mut egui::Ui, title: &str) {
        ui.label(
            RichText::new(title)
                .font(egui::FontId::monospace(10.5))
                .color(theme::text_tertiary())
                .strong(),
        );
        ui.add_space(10.0);
    }

    pub(super) fn divider(ui: &mut egui::Ui) {
        ui.add_space(6.0);
        let width = ui.available_width();
        let (line, _) = ui.allocate_exact_size(Vec2::new(width, 1.0), Sense::hover());
        ui.painter().hline(
            line.x_range(),
            line.center().y,
            Stroke::new(1.0_f32, theme::divider()),
        );
        ui.add_space(16.0);
    }

    pub(super) fn row_stacked(
        ui: &mut egui::Ui,
        label: &str,
        help: Option<&str>,
        add_contents: impl FnOnce(&mut egui::Ui),
    ) {
        ui.label(RichText::new(label).size(13.0).color(theme::text_primary()));
        if let Some(h) = help {
            ui.add_space(2.0);
            ui.label(RichText::new(h).size(11.0).color(theme::text_secondary()));
        }
        ui.add_space(8.0);
        ui.scope(|ui| {
            // A slider under a heading runs the full width of the column, so
            // the sliders on a page share both their edges.
            ui.spacing_mut().interact_size.x = SLIDER_VALUE_BOX;
            ui.spacing_mut().slider_width = (ui.available_width() - SLIDER_VALUE_WIDTH).max(160.0);
            add_contents(ui);
        });
        ui.add_space(18.0);
    }

    /// A round swatch for the accent chooser, ringed when it is the one in use.
    pub(super) fn accent_dot(ui: &mut egui::Ui, rgba: [f32; 4], picked: bool) -> egui::Response {
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
        let color = Color32::from_rgb(
            (rgba[0] * 255.0).round() as u8,
            (rgba[1] * 255.0).round() as u8,
            (rgba[2] * 255.0).round() as u8,
        );
        let ring = ui
            .ctx()
            .animate_bool_with_time(response.id.with("ring"), picked, 0.16);
        let hover =
            ui.ctx()
                .animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.1);
        let center = rect.center();
        // The swatch shrinks inside its ring when picked, so the ring reads as
        // a setting rather than an outline.
        ui.painter()
            .circle_filled(center, 10.0 - 2.5 * ring + hover * 1.0, color);
        if ring > 0.01 {
            ui.painter().circle_stroke(
                center,
                12.0,
                Stroke::new(1.6_f32, Color32::WHITE.gamma_multiply(ring)),
            );
        }
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    }

    /// One labelled slider on its own line: a short label in a fixed column,
    /// then the slider filling the rest. Returns whether the value changed.
    pub(super) fn slider_line(ui: &mut egui::Ui, label: &str, slider: egui::Slider<'_>) -> bool {
        ui.horizontal(|ui| {
            let (rect, _) =
                ui.allocate_exact_size(Vec2::new(SLIDER_LABEL_WIDTH, 20.0), Sense::hover());
            ui.painter().text(
                rect.left_center(),
                Align2::LEFT_CENTER,
                label,
                egui::FontId::proportional(12.0),
                theme::text_secondary(),
            );
            ui.spacing_mut().interact_size.x = SLIDER_VALUE_BOX;
            ui.spacing_mut().slider_width = (ui.available_width() - SLIDER_VALUE_WIDTH).max(120.0);
            ui.add(slider).changed()
        })
        .inner
    }

    pub(super) fn row_inline(
        ui: &mut egui::Ui,
        label: &str,
        add_contents: impl FnOnce(&mut egui::Ui),
    ) {
        ui.horizontal(|ui| {
            ui.label(RichText::new(label).size(13.0).color(theme::text_primary()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                add_contents(ui);
            });
        });
        ui.add_space(12.0);
    }

    // -- chrome ----------------------------------------------------------

    /// Logo and name at the top of the rail. Also a handle: the window has no
    /// system title bar, so this and the page header are what move it.
    fn draw_brand(ui: &mut egui::Ui, logo: Option<&egui::TextureHandle>, lang: Language) {
        let (rect, response) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), 36.0),
            Sense::click_and_drag(),
        );
        if response.drag_started() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }

        let mark = Rect::from_min_size(
            rect.left_center() - Vec2::new(-4.0, 13.0),
            Vec2::splat(26.0),
        );
        if let Some(logo) = logo {
            ui.painter().image(
                logo.id(),
                mark,
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        let text_x = mark.right() + 10.0;
        ui.painter().text(
            egui::pos2(text_x, rect.center().y - 7.0),
            Align2::LEFT_CENTER,
            "Venu",
            egui::FontId::proportional(14.5),
            theme::text_primary(),
        );
        ui.painter().text(
            egui::pos2(text_x, rect.center().y + 9.0),
            Align2::LEFT_CENTER,
            SettingsChromeStrings::for_lang(lang).settings_subtitle,
            egui::FontId::proportional(11.0),
            theme::text_tertiary(),
        );
    }

    /// The search box. Typing filters the rail down to the tabs that match.
    fn draw_search(ui: &mut egui::Ui, query: &mut String, id: egui::Id, lang: Language) {
        let height = 32.0;
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
        let focused = ui.memory(|m| m.has_focus(id));
        let ring = ui
            .ctx()
            .animate_bool_with_time(id.with("ring"), focused, 0.14);

        ui.painter().rect(
            rect,
            Rounding::same(8.0),
            Color32::from_black_alpha(45),
            Stroke::new(
                1.0_f32,
                lerp_color(
                    Color32::from_white_alpha(12),
                    theme::accent().gamma_multiply(0.8),
                    ring,
                ),
            ),
        );
        paint_glyph(
            ui.painter(),
            Glyph::Search,
            rect.left_center() + Vec2::new(14.0, 0.0),
            theme::text_tertiary(),
        );

        let field = Rect::from_min_max(
            rect.left_top() + Vec2::new(28.0, 0.0),
            rect.right_bottom() - Vec2::new(if query.is_empty() { 8.0 } else { 28.0 }, 0.0),
        );
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(field)
                .layout(Layout::left_to_right(Align::Center)),
        );
        child.add(
            egui::TextEdit::singleline(query)
                .id(id)
                .hint_text(
                    RichText::new(SettingsChromeStrings::for_lang(lang).search_placeholder)
                        .color(theme::text_tertiary()),
                )
                .frame(false)
                .desired_width(field.width())
                .font(egui::FontId::proportional(12.5))
                .margin(Margin::symmetric(2.0, 0.0)),
        );

        if !query.is_empty() {
            let clear = Rect::from_center_size(
                rect.right_center() - Vec2::new(15.0, 0.0),
                Vec2::splat(20.0),
            );
            let response = ui.interact(clear, id.with("clear"), Sense::click());
            let tone = if response.hovered() {
                theme::text_primary()
            } else {
                theme::text_tertiary()
            };
            paint_glyph(ui.painter(), Glyph::Close, clear.center(), tone);
            if response.clicked() {
                query.clear();
            }
        }
    }

    /// One row of the rail: icon, label, hover wash and press feedback.
    /// Returns the row's rect and whether it was clicked. The selection pill
    /// is not drawn here; it glides between rows and is painted by the caller.
    fn rail_row(
        ui: &mut egui::Ui,
        icon: Option<Icon>,
        label: &str,
        detail: Option<&str>,
        selected: bool,
    ) -> (Rect, bool) {
        let width = ui.available_width();
        let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 32.0), Sense::click());

        if !selected {
            // A wash that fades rather than snaps. Nobody will notice it;
            // they would notice its absence as the rail feeling brittle.
            let hover = ui.ctx().animate_bool_with_time(
                response.id.with("hover"),
                response.hovered(),
                0.11,
            );
            if hover > 0.001 {
                ui.painter().rect_filled(
                    rect,
                    Rounding::same(8.0),
                    theme::surface().gamma_multiply(hover),
                );
            }
        }

        // Press feedback. A row that does not move under the finger feels
        // like it did not hear the click.
        let sink = if response.is_pointer_button_down_on() {
            1.0
        } else {
            0.0
        };
        let tone = if selected {
            theme::text_primary()
        } else {
            theme::text_secondary()
        };

        let mut x = rect.left() + 12.0 + sink;
        if let Some(icon) = icon {
            let glyph_tone = if selected { theme::accent() } else { tone };
            paint_icon(
                ui.painter(),
                icon,
                egui::pos2(x + 2.0, rect.center().y),
                glyph_tone,
            );
            x += 20.0;
        }
        let galley =
            ui.painter()
                .layout_no_wrap(label.to_owned(), egui::FontId::proportional(13.0), tone);
        let label_width = galley.size().x;
        ui.painter().galley(
            egui::pos2(x, rect.center().y - galley.size().y * 0.5),
            galley,
            tone,
        );
        if let Some(detail) = detail {
            ui.painter().text(
                egui::pos2(x + label_width + 8.0, rect.center().y),
                Align2::LEFT_CENTER,
                detail,
                egui::FontId::proportional(11.0),
                theme::text_tertiary(),
            );
        }

        ui.add_space(1.0);
        (rect, response.clicked())
    }

    /// Paint the rail's selection pill at `target`, gliding from wherever it
    /// was. Only the vertical position moves: rows are all one size.
    fn paint_rail_pill(ui: &egui::Ui, pill: egui::layers::ShapeIdx, target: Rect, key: &str) {
        let y = ui
            .ctx()
            .animate_value_with_time(egui::Id::new(key), target.top(), 0.2);
        let moved = Rect::from_min_size(egui::pos2(target.left(), y), target.size());
        ui.painter().set(
            pill,
            egui::Shape::Vec(vec![
                egui::Shape::rect_filled(moved, Rounding::same(8.0), theme::accent_wash()),
                egui::Shape::rect_filled(
                    Rect::from_min_size(
                        moved.left_top() + Vec2::new(0.0, 8.0),
                        Vec2::new(2.5, moved.height() - 16.0),
                    ),
                    Rounding::same(2.0),
                    theme::accent(),
                ),
            ]),
        );
    }

    /// The navigation rail: pages under their group headings.
    fn draw_nav(ui: &mut egui::Ui, active: usize, lang: Language) -> Option<usize> {
        let pill = ui.painter().add(egui::Shape::Noop);
        let mut target = None;
        let mut picked = None;

        let mut group: Option<Group> = None;
        for (index, page) in PAGES.iter().enumerate() {
            if group != Some(page.group) {
                ui.add_space(if group.is_some() { 14.0 } else { 0.0 });
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    ui.label(
                        RichText::new(page.group.label_for(lang))
                            .font(egui::FontId::monospace(9.5))
                            .color(theme::text_tertiary())
                            .strong(),
                    );
                });
                ui.add_space(4.0);
                group = Some(page.group);
            }

            let selected = active == index;
            let (rect, clicked) =
                Self::rail_row(ui, Some(page.icon), page.label(lang), None, selected);
            if selected {
                target = Some(rect);
            }
            if clicked {
                picked = Some(index);
            }
        }

        if let Some(target) = target {
            Self::paint_rail_pill(ui, pill, target, "nav_pill");
        }
        picked
    }

    /// The rail while searching: one row per matching tab.
    fn draw_results(ui: &mut egui::Ui, query: &str, lang: Language) -> Option<(usize, usize)> {
        let c = SettingsChromeStrings::for_lang(lang);
        let hits = search(query);
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.label(
                RichText::new(match (lang, hits.len()) {
                    (_, 0) => c.no_results.to_owned(),
                    (Language::En, 1) => "1 RESULT".to_owned(),
                    (Language::Tr, 1) => "1 SONU\u{00c7}".to_owned(),
                    (Language::En, n) => format!("{n} RESULTS"),
                    (Language::Tr, n) => format!("{n} SONU\u{00c7}"),
                })
                .size(9.5)
                .color(theme::text_tertiary())
                .strong(),
            );
        });
        ui.add_space(4.0);

        if hits.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.add_space(12.0);
                ui.label(
                    RichText::new(c.no_results_hint)
                        .size(11.0)
                        .color(theme::text_secondary()),
                );
            });
            return None;
        }

        let mut picked = None;
        for (p, t) in hits {
            let page = &PAGES[p];
            let (_, clicked) = Self::rail_row(
                ui,
                Some(page.icon),
                page.tabs[t].label(lang),
                Some(page.label(lang)),
                false,
            );
            if clicked {
                picked = Some((p, t));
            }
        }
        picked
    }

    /// The tab bar: a segmented control whose highlight glides to the picked
    /// tab, changing width on the way. Returns the tab clicked, if any.
    fn draw_tabs(
        ui: &mut egui::Ui,
        page: usize,
        tabs: &[Tab],
        active: usize,
        lang: Language,
    ) -> Option<usize> {
        let mut picked = None;
        Frame::none()
            .fill(Color32::from_black_alpha(45))
            .stroke(Stroke::new(1.0_f32, Color32::from_white_alpha(10)))
            .rounding(Rounding::same(10.0))
            .inner_margin(Margin::same(3.0))
            .show(ui, |ui| {
                let pill = ui.painter().add(egui::Shape::Noop);
                let mut target = None;
                // Wrapped, so a page with many tabs runs onto a second line
                // instead of pushing tabs out of reach.
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(2.0, 2.0);
                    for (index, tab) in tabs.iter().enumerate() {
                        let selected = index == active;
                        let galley = ui.painter().layout_no_wrap(
                            tab.label(lang).to_owned(),
                            egui::FontId::proportional(12.5),
                            theme::text_primary(),
                        );
                        let size = Vec2::new(galley.size().x + 28.0, 28.0);
                        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                        if selected {
                            target = Some(rect);
                        } else {
                            let hover = ui.ctx().animate_bool_with_time(
                                response.id.with("hover"),
                                response.hovered(),
                                0.11,
                            );
                            if hover > 0.001 {
                                ui.painter().rect_filled(
                                    rect,
                                    Rounding::same(7.0),
                                    theme::surface().gamma_multiply(hover),
                                );
                            }
                        }
                        let tone = ui.ctx().animate_bool_with_time(
                            response.id.with("lit"),
                            selected,
                            0.16,
                        );
                        let color = lerp_color(theme::text_secondary(), theme::on_accent(), tone);
                        ui.painter().text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            tab.label(lang),
                            egui::FontId::proportional(12.5),
                            color,
                        );
                        if response.clicked() && !selected {
                            picked = Some(index);
                        }
                    }
                });

                if let Some(target) = target {
                    // Position and width both travel, so the pill stretches
                    // from one label to the next rather than jumping. Keyed
                    // by page, so arriving on a page does not slide in from
                    // where another page's pill was.
                    let id = egui::Id::new(("tab_pill", page));
                    let x = ui
                        .ctx()
                        .animate_value_with_time(id.with("x"), target.left(), 0.22);
                    let w = ui
                        .ctx()
                        .animate_value_with_time(id.with("w"), target.width(), 0.22);
                    let moved = Rect::from_min_size(
                        egui::pos2(x, target.top()),
                        Vec2::new(w, target.height()),
                    );
                    ui.painter().set(
                        pill,
                        egui::Shape::rect_filled(moved, Rounding::same(7.0), theme::accent()),
                    );
                }
            });
        picked
    }

    /// The page heading, which doubles as the window's title bar: it moves
    /// the window and carries the pin, minimise and close buttons.
    fn draw_title_bar(
        ui: &mut egui::Ui,
        page: &Page,
        pinned: &mut bool,
        click_through: bool,
        lang: Language,
    ) -> TitleAction {
        let c = SettingsChromeStrings::for_lang(lang);
        let (bar, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 46.0), Sense::hover());
        let drag = ui.interact(bar, egui::Id::new("title_drag"), Sense::click_and_drag());
        if drag.drag_started() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }

        ui.painter().text(
            bar.left_center() + Vec2::new(0.0, 4.0),
            Align2::LEFT_CENTER,
            page.label(lang),
            egui::FontId::proportional(21.0),
            theme::text_primary(),
        );

        let mut action = TitleAction::None;
        let controls = [
            (Glyph::Close, c.close_settings),
            (Glyph::Minimize, c.minimise),
            (
                Glyph::Pin,
                if *pinned {
                    c.pinned_on_top
                } else {
                    c.pin_on_top
                },
            ),
        ];
        let mut right = bar.right() + 6.0;
        for (glyph, tip) in controls {
            let rect = Rect::from_min_size(
                egui::pos2(right - 34.0, bar.center().y - 14.0),
                Vec2::new(34.0, 28.0),
            );
            right -= 36.0;
            let response = ui
                .interact(rect, egui::Id::new(("title_btn", glyph)), Sense::click())
                .on_hover_text(tip);
            let hover =
                ui.ctx()
                    .animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.1);
            let wash = if glyph == Glyph::Close {
                Color32::from_rgb(196, 43, 28)
            } else {
                theme::surface_active()
            };
            if hover > 0.001 {
                ui.painter()
                    .rect_filled(rect, Rounding::same(7.0), wash.gamma_multiply(hover));
            }
            let lit = glyph == Glyph::Pin && *pinned;
            let tone = if lit {
                theme::accent()
            } else if hover > 0.5 {
                theme::text_primary()
            } else {
                theme::text_secondary()
            };
            paint_glyph(ui.painter(), glyph, rect.center(), tone);

            if response.clicked() {
                action = match glyph {
                    Glyph::Close => TitleAction::Close,
                    Glyph::Minimize => TitleAction::Minimize,
                    _ => {
                        *pinned = !*pinned;
                        TitleAction::Pin
                    }
                };
            }
        }

        // Ways out, always within reach: switch click-through off, or put
        // every notch control back to its default.
        let mut x = right - 6.0;
        let mut pill = |label: &str, tip: &str, lit: bool, id: &str| -> bool {
            let galley = ui.painter().layout_no_wrap(
                label.to_owned(),
                egui::FontId::proportional(12.0),
                theme::text_primary(),
            );
            let w = galley.size().x + 24.0;
            let rect =
                Rect::from_min_size(egui::pos2(x - w, bar.center().y - 13.0), Vec2::new(w, 26.0));
            x -= w + 8.0;
            let response = ui
                .interact(rect, egui::Id::new(("title_pill", id)), Sense::click())
                .on_hover_text(tip)
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let hover =
                ui.ctx()
                    .animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.1);
            let fill = if lit {
                theme::accent().gamma_multiply(0.75 + 0.25 * hover)
            } else {
                theme::surface().gamma_multiply(1.0 + hover)
            };
            ui.painter().rect_filled(rect, Rounding::same(13.0), fill);
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                label,
                egui::FontId::proportional(12.0),
                if lit {
                    theme::on_accent()
                } else {
                    theme::text_primary()
                },
            );
            response.clicked()
        };
        if pill(c.reset_controls, c.reset_controls_hint, false, "reset") {
            action = TitleAction::ResetControls;
        }
        if click_through
            && pill(
                c.clicks_pass_through,
                c.clicks_pass_through_hint,
                true,
                "through",
            )
        {
            action = TitleAction::ClickThroughOff;
        }
        action
    }

    // -- tabs --------------------------------------------------------------
    //
    // Each one is a thin arrangement of the sections below it. Keeping the
    // sections separate from the tabs is what lets a section move to another
    // tab without touching its body.

    /// One cell of a segmented control: a button that stays lit when picked.
    ///
    /// Written by hand rather than reached for as a `SelectableLabel` so the
    /// picked cell can carry the accent rather than egui's selection blue.
    pub(super) fn segment(ui: &mut egui::Ui, label: &str, picked: bool) -> egui::Response {
        let galley = ui.painter().layout_no_wrap(
            label.to_owned(),
            egui::FontId::proportional(12.0),
            theme::text_primary(),
        );
        let size = Vec2::new(galley.size().x + 26.0, 28.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());

        let lit = ui
            .ctx()
            .animate_bool_with_time(response.id.with("lit"), picked, 0.14);
        let hover = ui.ctx().animate_bool_with_time(
            response.id.with("hover"),
            response.hovered() && !picked,
            0.11,
        );

        ui.painter().rect_filled(
            rect,
            Rounding::same(8.0),
            theme::surface().gamma_multiply(1.0 - lit),
        );
        if hover > 0.001 {
            ui.painter().rect_filled(
                rect,
                Rounding::same(8.0),
                theme::surface_hover().gamma_multiply(hover),
            );
        }
        if lit > 0.001 {
            ui.painter().rect_filled(
                rect,
                Rounding::same(8.0),
                theme::accent().gamma_multiply(lit),
            );
        }

        let text = if lit > 0.5 {
            theme::on_accent()
        } else {
            theme::text_secondary()
        };
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(12.0),
            text,
        );

        response
    }

    fn draw_preview_bar(ui: &mut egui::Ui, cfg: &AppConfig) {
        ui.horizontal(|ui| {
            let (dot_rect, _) = ui.allocate_exact_size(Vec2::new(8.0, 8.0), Sense::hover());
            ui.painter()
                .circle_filled(dot_rect.center(), 3.0, theme::accent());

            ui.label(
                RichText::new(SettingsChromeStrings::for_lang(cfg.language).preview)
                    .size(10.0)
                    .color(theme::text_tertiary())
                    .strong(),
            );
            ui.add_space(14.0);

            let bg_color = Color32::from_rgba_unmultiplied(
                (cfg.colors.bg_color[0] * 255.0) as u8,
                (cfg.colors.bg_color[1] * 255.0) as u8,
                (cfg.colors.bg_color[2] * 255.0) as u8,
                (cfg.colors.bg_color[3] * 255.0) as u8,
            );
            let fg_color = Color32::from_rgba_unmultiplied(
                (cfg.colors.text_color[0] * 255.0) as u8,
                (cfg.colors.text_color[1] * 255.0) as u8,
                (cfg.colors.text_color[2] * 255.0) as u8,
                (cfg.colors.text_color[3] * 255.0) as u8,
            );

            // Painted rather than laid out: a label in a strip this short gets
            // wrapped or clipped to a sliver, and the preview is only useful
            // if the line reads as one line.
            let (rect, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::hover());
            ui.painter()
                .rect_filled(rect, Rounding::same(6.0), bg_color);

            let spacing_str = " ".repeat(cfg.phrase_spacing as usize);
            let display_text = format!("{}{}{}", cfg.text, spacing_str, cfg.text);
            let mut text_rt = RichText::new(display_text)
                .size(cfg.font.size.clamp(12.0, 18.0))
                .color(fg_color);
            if cfg.font.italic {
                text_rt = text_rt.italics();
            }
            let galley = egui::WidgetText::from(text_rt).into_galley(
                ui,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                egui::TextStyle::Body,
            );
            let pos = egui::pos2(rect.left() + 12.0, rect.center().y - galley.size().y * 0.5);
            ui.painter()
                .with_clip_rect(rect.shrink2(Vec2::new(8.0, 0.0)))
                .galley(pos, galley, fg_color);
        });
    }

    /// A width/height pair of override fields, with the "auto" formatting and
    /// the inherit button they always come with.
    pub(super) fn size_pair(
        ui: &mut egui::Ui,
        width: &mut u32,
        height: &mut u32,
        max_w: u32,
        max_h: u32,
        changed: &mut bool,
        lang: Language,
    ) {
        let c = SettingsChromeStrings::for_lang(lang);
        *changed |= Self::slider_line(
            ui,
            c.width,
            egui::Slider::new(width, 0..=max_w).custom_formatter(|v, _| Self::size_text(v, lang)),
        );
        *changed |= Self::slider_line(
            ui,
            c.height,
            egui::Slider::new(height, 0..=max_h).custom_formatter(|v, _| Self::size_text(v, lang)),
        );
        ui.horizontal(|ui| {
            ui.add_space(SLIDER_LABEL_WIDTH);
            if ui.small_button(c.match_notch).clicked() {
                *width = 0;
                *height = 0;
                *changed = true;
            }
        });
    }

    pub(super) fn color_row(
        ui: &mut egui::Ui,
        label: &str,
        value: &mut [f32; 4],
        changed: &mut bool,
    ) {
        Self::row_inline(ui, label, |ui| {
            if color_picker::color_picker_button(ui, label, value).changed() {
                *changed = true;
            }
        });
    }

    pub(super) fn size_text(value: f64, lang: Language) -> String {
        if value <= 0.0 {
            SettingsChromeStrings::for_lang(lang).auto_value.to_string()
        } else {
            format!("{}", value.round() as i64)
        }
    }
}

/// What a click on the title bar's buttons asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TitleAction {
    None,
    ResetControls,
    ClickThroughOff,
    /// The close button: Settings runs in its own process, so this ends it
    /// without touching the running notch.
    Close,
    Minimize,
    /// The pin was toggled; the new state is already in the config.
    Pin,
}

impl eframe::App for SettingsApp {
    /// The window is transparent so the blur behind it shows; every pixel of
    /// colour comes from the panels' translucent fills.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    /// Last chance to write the config: by the time the window is gone, the
    /// process is on its way out, so anything still dirty would be lost.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_if_dirty();
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.blurred.is_none() {
            self.blurred = Some(glass::apply());
        }

        if ctx.input(|i| i.viewport().close_requested()) {
            // Settings runs in its own process, so closing this window closes
            // Settings and nothing else: the notch keeps running in the
            // background. Hand back whatever has not been written yet and
            // let the viewport go — cancelling the close would leave a
            // process with no window alive on the Wayland session.
            venu_core::startup_log::record_event("settings_gui_close_request_processed");
            self.save_if_dirty();
        }

        if SHOW_REQUESTED.swap(false, Ordering::SeqCst) {
            venu_core::startup_log::record_event("settings_gui_restore_request_processed");
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            self.on_screen = true;
            ctx.request_repaint();
        }

        let mut config_changed = false;
        let mut cfg_guard = self.config.write();

        // -- palette -----------------------------------------------------
        let palette = theme::Palette::glass(
            cfg_guard.settings_window.glass,
            self.blurred.unwrap_or(true),
            cfg_guard.settings_window.accent,
        );
        theme::set(palette);
        if self.palette != Some(palette) {
            theme::apply_style(ctx, palette);
            self.palette = Some(palette);
        }

        // -- keyboard ----------------------------------------------------
        let search_id = egui::Id::new("settings_search");
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F)) {
            ctx.memory_mut(|m| m.request_focus(search_id));
        }
        if !self.query.is_empty() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.query.clear();
            ctx.memory_mut(|m| m.surrender_focus(search_id));
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::W)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        // -- transition --------------------------------------------------
        let dt = ctx.input(|i| i.stable_dt).clamp(0.0, 0.1);
        if self.slide < 1.0 {
            self.slide = (self.slide + dt / 0.22).min(1.0);
            ctx.request_repaint();
        }
        let travel = ease_out(self.slide);
        let before = (self.active, self.tabs[self.active]);
        let lang = cfg_guard.language;

        egui::SidePanel::left("nav")
            .exact_width(SIDEBAR_WIDTH)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::none().fill(theme::sidebar()).inner_margin(Margin {
                left: 12.0,
                right: 12.0,
                top: 12.0,
                bottom: 10.0,
            }))
            .show(ctx, |ui| {
                Self::draw_brand(ui, self.logo.as_ref(), lang);
                ui.add_space(10.0);
                Self::draw_search(ui, &mut self.query, search_id, lang);
                ui.add_space(14.0);

                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    ui.horizontal(|ui| {
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new(concat!("Venu ", env!("CARGO_PKG_VERSION")))
                                .font(egui::FontId::monospace(10.0))
                                .color(theme::text_tertiary()),
                        );
                    });
                    // Bottom-up, so this sits just above the version.
                    ui.horizontal(|ui| {
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new(lang.pick("Made by Efe", "Yap\u{0131}mc\u{0131}: Efe"))
                                .size(11.5)
                                .italics()
                                .color(theme::text_secondary()),
                        );
                    });
                    ui.add_space(4.0);
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        // The rail scrolls like the page beside it does, so
                        // a long list of results is never out of reach.
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                if self.query.trim().is_empty() {
                                    if let Some(page) = Self::draw_nav(ui, self.active, lang) {
                                        self.active = page;
                                    }
                                } else if let Some((page, tab)) =
                                    Self::draw_results(ui, &self.query, lang)
                                {
                                    self.active = page;
                                    self.tabs[page] = tab;
                                    self.query.clear();
                                }
                            });
                    });
                });
            });

        // The preview strip only means anything on the edge-marquee pages, so
        // it is only there for them — and it grows and shrinks rather than
        // appearing, which keeps the content above it from jumping.
        let wants_preview = PAGES[self.active].title == "Edge Marquee";
        let strip =
            ctx.animate_bool_with_time(egui::Id::new("preview_strip"), wants_preview, 0.18) * 52.0;
        if strip > 0.5 {
            egui::TopBottomPanel::bottom("preview")
                .exact_height(strip)
                .show_separator_line(false)
                .frame(
                    Frame::none()
                        .fill(theme::bg())
                        .inner_margin(Margin::symmetric(28.0, 8.0)),
                )
                .show(ctx, |ui| {
                    ui.set_clip_rect(ui.max_rect());
                    let rect = ui.max_rect();
                    ui.painter().hline(
                        rect.x_range(),
                        rect.top() - 8.0,
                        Stroke::new(1.0_f32, theme::divider()),
                    );
                    ui.add_space(4.0);
                    Self::draw_preview_bar(ui, &cfg_guard);
                });
        }

        egui::CentralPanel::default()
            .frame(Frame::none().fill(theme::bg()).inner_margin(Margin {
                left: 28.0,
                right: 12.0,
                top: 8.0,
                bottom: 0.0,
            }))
            .show(ctx, |ui| {
                let page = &PAGES[self.active];

                let mut pinned = cfg_guard.settings_window.pinned;
                let click_through = cfg_guard.notch.click_through;
                match Self::draw_title_bar(ui, page, &mut pinned, click_through, lang) {
                    TitleAction::None => {}
                    TitleAction::ResetControls => {
                        cfg_guard.notch.input.reset_behaviour();
                        cfg_guard.notch.click_through = false;
                        cfg_guard.notch.enabled = true;
                        config_changed = true;
                    }
                    TitleAction::ClickThroughOff => {
                        cfg_guard.notch.click_through = false;
                        config_changed = true;
                    }
                    TitleAction::Close => {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    TitleAction::Minimize => {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                    }
                    TitleAction::Pin => {
                        cfg_guard.settings_window.pinned = pinned;
                        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(if pinned {
                            egui::WindowLevel::AlwaysOnTop
                        } else {
                            egui::WindowLevel::Normal
                        }));
                        config_changed = true;
                    }
                }

                ui.label(
                    RichText::new(page.description(lang))
                        .size(11.5)
                        .color(theme::text_secondary()),
                );
                ui.add_space(14.0);

                if page.tabs.len() > 1 {
                    if let Some(tab) =
                        Self::draw_tabs(ui, self.active, page.tabs, self.tabs[self.active], lang)
                    {
                        self.tabs[self.active] = tab;
                    }
                    ui.add_space(6.0);
                }

                // Content slides in by moving its own margins. Doing it this
                // way rather than by translating a layer keeps every widget's
                // interaction rect where it is painted.
                let shift = self.slide_from * (1.0 - travel);
                let tab = self.tabs[self.active];
                Frame::none()
                    .inner_margin(Margin {
                        left: 16.0 + shift.x * 16.0,
                        right: 16.0 - shift.x * 16.0,
                        top: 12.0 + shift.y * 14.0,
                        bottom: 0.0,
                    })
                    .outer_margin(Margin {
                        left: -16.0,
                        right: 0.0,
                        top: 0.0,
                        bottom: 0.0,
                    })
                    .show(ui, |ui| {
                        // Both ways: a narrow window scrolls sideways rather
                        // than cutting off the right-hand controls.
                        egui::ScrollArea::both()
                            .id_salt(("page", self.active, tab))
                            // Without this the content column shrinks to its
                            // widest widget, so right-aligned controls drift
                            // and rows jump as tabs change.
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.multiply_opacity(travel);
                                // Room for the scroll bar, so it never sits
                                // on top of a right-aligned control; and a
                                // floor, below which the page scrolls.
                                let width = (ui.available_width() - 14.0).max(PAGE_MIN_WIDTH);
                                ui.set_min_width(width);
                                ui.set_max_width(width);

                                let mut cx = PageCtx {
                                    cfg: &mut cfg_guard,
                                    changed: &mut config_changed,
                                    temp_text: &mut self.temp_text,
                                    preview: &mut self.preview,
                                    recording_hotkey: &mut self.recording_hotkey,
                                    plugins: &mut self.plugin_cache,
                                };
                                (page.tabs[tab].draw)(ui, &mut cx);
                                ui.add_space(28.0);
                            });
                    });
            });

        let after = (self.active, self.tabs[self.active]);
        if after != before {
            self.slide = 0.0;
            // A page change may be arriving on Plugins, whose list should
            // reflect what is on disk right now rather than what it was five
            // seconds ago. Rescanning costs a few file reads and only happens
            // on a click.
            self.plugin_cache.invalidate();
            self.slide_from = if after.0 != before.0 {
                Vec2::new(0.0, 1.0)
            } else if after.1 > before.1 {
                Vec2::new(1.0, 0.0)
            } else {
                Vec2::new(-1.0, 0.0)
            };
        }

        // A hairline round the whole window and down the rail's edge. Glass
        // over glass has no edge of its own, and without these the window
        // dissolves into whatever is behind it.
        let frame = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("window_frame"),
        ));
        let screen = ctx.screen_rect();
        frame.vline(
            screen.left() + SIDEBAR_WIDTH,
            screen.y_range(),
            Stroke::new(1.0_f32, theme::divider()),
        );
        frame.rect_stroke(
            screen.shrink(0.5),
            Rounding::same(WINDOW_ROUNDING),
            Stroke::new(1.0_f32, Color32::from_white_alpha(30)),
        );

        Self::resize_grips(ctx);

        if config_changed {
            cfg_guard.save();
            self.dirty.store(true, Ordering::Release);
            if let Some(cb) = &self.on_config_changed {
                cb();
            }
        }
        drop(cfg_guard);

        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        if self.on_screen && !minimized {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(
        f(a.r(), b.r()),
        f(a.g(), b.g()),
        f(a.b(), b.b()),
        f(a.a(), b.a()),
    )
}

/// Small line glyphs for the window's own controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Glyph {
    Search,
    Close,
    Minimize,
    Pin,
}

pub(super) fn paint_glyph(
    painter: &egui::Painter,
    glyph: Glyph,
    center: egui::Pos2,
    color: Color32,
) {
    let stroke = Stroke::new(1.4_f32, color);
    let p = |x: f32, y: f32| center + Vec2::new(x, y);
    match glyph {
        Glyph::Search => {
            painter.circle_stroke(p(-1.0, -1.0), 4.2, stroke);
            painter.line_segment([p(2.2, 2.2), p(5.0, 5.0)], stroke);
        }
        Glyph::Close => {
            painter.line_segment([p(-4.0, -4.0), p(4.0, 4.0)], stroke);
            painter.line_segment([p(4.0, -4.0), p(-4.0, 4.0)], stroke);
        }
        Glyph::Minimize => {
            painter.line_segment([p(-4.5, 0.5), p(4.5, 0.5)], stroke);
        }
        Glyph::Pin => {
            // A push pin seen from the side: head, collar, needle.
            painter.rect_stroke(
                Rect::from_min_max(p(-2.6, -5.5), p(2.6, -0.8)),
                Rounding::same(1.2),
                stroke,
            );
            painter.line_segment([p(-4.6, -0.8), p(4.6, -0.8)], stroke);
            painter.line_segment([p(0.0, -0.8), p(0.0, 5.5)], stroke);
        }
    }
}

/// The rail's page glyphs, drawn as strokes so they follow the palette.
fn paint_icon(painter: &egui::Painter, icon: Icon, center: egui::Pos2, color: Color32) {
    let stroke = Stroke::new(1.35_f32, color);
    let (cx, cy) = (center.x, center.y);
    let p = egui::pos2;

    match icon {
        Icon::Notch => {
            // A capsule hanging from a bezel line.
            painter.line_segment([p(cx - 7.0, cy - 4.5), p(cx + 7.0, cy - 4.5)], stroke);
            let pill = Rect::from_center_size(p(cx, cy), egui::vec2(11.0, 6.5));
            painter.rect_stroke(pill, Rounding::same(3.2), stroke);
        }
        Icon::Palette => {
            painter.circle_stroke(center, 5.5, stroke);
            painter.circle_filled(p(cx - 2.2, cy - 1.8), 1.1, color);
            painter.circle_filled(p(cx + 2.2, cy - 1.8), 1.1, color);
            painter.circle_filled(p(cx, cy + 2.2), 1.1, color);
        }
        Icon::Layers => {
            let r1 = Rect::from_center_size(center + egui::vec2(-1.5, -1.5), egui::vec2(9.5, 7.5));
            let r2 = Rect::from_center_size(center + egui::vec2(1.5, 1.5), egui::vec2(9.5, 7.5));
            painter.rect_stroke(r1, Rounding::same(2.0), stroke);
            painter.rect_stroke(r2, Rounding::same(2.0), stroke);
        }
        Icon::Bell => {
            painter.line_segment([p(cx - 4.6, cy + 2.6), p(cx + 4.6, cy + 2.6)], stroke);
            painter.line_segment([p(cx - 3.4, cy + 2.6), p(cx - 2.6, cy - 2.4)], stroke);
            painter.line_segment([p(cx + 3.4, cy + 2.6), p(cx + 2.6, cy - 2.4)], stroke);
            painter.line_segment([p(cx - 2.6, cy - 2.4), p(cx + 2.6, cy - 2.4)], stroke);
            painter.circle_stroke(p(cx, cy - 3.9), 0.9, stroke);
            painter.circle_filled(p(cx, cy + 4.3), 1.1, color);
        }
        Icon::Monitor => {
            let screen =
                Rect::from_center_size(center + egui::vec2(0.0, -1.2), egui::vec2(13.0, 9.0));
            painter.rect_stroke(screen, Rounding::same(2.0), stroke);
            painter.line_segment([p(cx, cy + 3.3), p(cx, cy + 5.2)], stroke);
            painter.line_segment([p(cx - 2.8, cy + 5.2), p(cx + 2.8, cy + 5.2)], stroke);
        }
        Icon::Bolt => {
            let pts = [
                p(cx + 1.6, cy - 5.4),
                p(cx - 3.2, cy + 0.6),
                p(cx - 0.4, cy + 0.6),
                p(cx - 1.6, cy + 5.4),
                p(cx + 3.2, cy - 0.7),
                p(cx + 0.4, cy - 0.7),
            ];
            for i in 0..pts.len() {
                painter.line_segment([pts[i], pts[(i + 1) % pts.len()]], stroke);
            }
        }
        Icon::Plug => {
            // A two-pin plug: body, prongs above it, lead below.
            let body = Rect::from_center_size(center + egui::vec2(0.0, 0.6), egui::vec2(9.0, 7.0));
            painter.rect_stroke(body, Rounding::same(2.0), stroke);
            painter.line_segment([p(cx - 2.4, cy - 2.9), p(cx - 2.4, cy - 5.4)], stroke);
            painter.line_segment([p(cx + 2.4, cy - 2.9), p(cx + 2.4, cy - 5.4)], stroke);
            painter.line_segment([p(cx, cy + 4.1), p(cx, cy + 5.8)], stroke);
        }
        Icon::Gear => {
            painter.circle_stroke(center, 3.8, stroke);
            painter.circle_filled(center, 1.2, color);
            for i in 0..6 {
                let angle = (i as f32) * (std::f32::consts::PI / 3.0);
                let p1 = center + egui::vec2(angle.cos() * 3.8, angle.sin() * 3.8);
                let p2 = center + egui::vec2(angle.cos() * 5.8, angle.sin() * 5.8);
                painter.line_segment([p1, p2], stroke);
            }
        }
    }
}
