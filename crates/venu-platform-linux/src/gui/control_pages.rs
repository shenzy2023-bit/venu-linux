//! Settings for how the notch is driven — opening, the wheel, the mouse
//! trigger and global shortcuts — and for the pages added alongside them:
//! Now Playing, the Shelf and Clipboard.
//!
//! A child module of `gui`, so it uses the same private layout helpers as
//! every other page.

use eframe::egui::{self, Color32, RichText};

use super::{filedlg, theme, PageCtx, SettingsApp, ToggleExt};
use crate::hotkeys::{self, BindOutcome};
use std::sync::Mutex;
use venu_core::config::{
    AppConfig, ClipboardConfig, Hotkey, InputConfig, MouseTrigger, OpenWith, RetractConfig,
    ScrollPages, ShelfConfig, SlideKind,
};
use venu_core::notch::keys::{self, HotkeyStatus};
use venu_core::Language;

/// Colour for a problem the user can fix right here.
const WARNING: Color32 = Color32::from_rgb(244, 160, 92);

/// A request a page raises for the app loop. `PageCtx` lives in `gui/mod.rs`, so
/// a page that needs something outside the config queues it here instead of
/// widening that struct for every page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageAction {
    /// Bind the configured shortcuts through the desktop portal, which shows a
    /// system dialog. [`request`] already forwards it to
    /// [`crate::hotkeys::request_bind`], and the overlay serves it from
    /// `LinuxGlobalHotkeys::poll_triggered` in the process that owns the portal
    /// session; the app only has to drain [`take_pending_actions`] if it wants
    /// to see the action itself.
    BindGlobalShortcuts,
}

static PENDING_ACTIONS: Mutex<Vec<PageAction>> = Mutex::new(Vec::new());

/// Queue a page action for the app loop, and start it where that is safe.
pub fn request(action: PageAction) {
    match action {
        PageAction::BindGlobalShortcuts => hotkeys::request_bind(),
    }
    if let Ok(mut queue) = PENDING_ACTIONS.lock() {
        queue.push(action);
    }
}

/// Take the queued page actions; the app loop calls this once per iteration.
pub fn take_pending_actions() -> Vec<PageAction> {
    PENDING_ACTIONS
        .lock()
        .map(|mut queue| std::mem::take(&mut *queue))
        .unwrap_or_default()
}

impl SettingsApp {
    // -- General › Controls ----------------------------------------------------

    pub(super) fn tab_notch_controls(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        let lang = cx.cfg.language;
        ui.label(
            RichText::new(lang.pick(
                "Everything about driving the notch, in one place. If it ever ends up in a \
                 state you cannot use, Reset controls (here, at the top right, or in the tray \
                 menu) puts all of this back.",
                "\u{00c7}enti\u{011f}i y\u{00f6}netmenin t\u{00fc}m yollar\u{0131} tek yerde. Kullan\u{0131}lamaz bir duruma ge\u{00e7}erse Kontrolleri s\u{0131}f\u{0131}rla t\u{00fc}m\u{00fc}n\u{00fc} geri al\u{0131}r.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );
        ui.add_space(8.0);
        if ui
            .button(lang.pick("Reset controls", "Kontrolleri s\u{0131}f\u{0131}rla"))
            .clicked()
        {
            cx.cfg.notch.input.reset_behaviour();
            cx.cfg.notch.click_through = false;
            *cx.changed = true;
        }
        ui.add_space(14.0);

        Self::sec_opening(ui, cx);
        Self::divider(ui);
        Self::sec_retract(ui, cx);
        Self::divider(ui);
        Self::sec_closing(ui, cx);
        Self::divider(ui);
        Self::sec_click_through(ui, cx);
        Self::divider(ui);
        Self::sec_menu_and_pages(ui, cx);
        Self::divider(ui);
        Self::sec_shortcuts(ui, cx);
        cx.cfg.notch.input.clean();
    }

    /// A labelled group of on/off switches, several of which can be on. Uses
    /// the same switch as every other setting, so an option reads as on or
    /// off at a glance instead of as a button that might be a choice.
    fn switches(
        ui: &mut egui::Ui,
        label: &str,
        items: &mut [(&str, &mut bool)],
        changed: &mut bool,
    ) {
        ui.label(RichText::new(label).size(13.0).color(theme::text_primary()));
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(22.0, 10.0);
            for (name, on) in items.iter_mut() {
                *changed |= ui.toggle(on, *name).changed();
            }
        });
        ui.add_space(10.0);
    }

    fn note(ui: &mut egui::Ui, text: &str) {
        ui.label(
            RichText::new(text)
                .size(11.0)
                .color(theme::text_secondary()),
        );
        ui.add_space(12.0);
    }

    fn sec_opening(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        let lang = cx.cfg.language;
        Self::section_title(ui, lang.pick("OPEN", "A\u{00c7}MA"));
        let input = &mut cx.cfg.notch.input;
        let mut hover = input.open_with.hovers();
        let mut click = input.open_with.clicks();
        let mut edited = false;
        Self::switches(
            ui,
            lang.pick("Open with", "A\u{00e7}ma y\u{00f6}ntemi"),
            &mut [
                (lang.pick("Hover", "\u{00dc}zerine gel"), &mut hover),
                (lang.pick("Click", "T\u{0131}kla"), &mut click),
            ],
            &mut edited,
        );
        if edited {
            // One of the two always stays on.
            input.open_with = match (hover, click) {
                (true, true) => OpenWith::Both,
                (true, false) => OpenWith::Hover,
                (false, true) => OpenWith::Click,
                (false, false) if input.open_with.hovers() => OpenWith::Click,
                (false, false) => OpenWith::Hover,
            };
            *cx.changed = true;
        }
        Self::note(
            ui,
            match input.open_with {
                OpenWith::Click => lang.pick(
                    "Click the pill to open it. Hovering does nothing at all.",
                    "A\u{00e7}mak i\u{00e7}in kaps\u{00fc}le t\u{0131}kla. \u{00dc}zerine gelme tepki vermez.",
                ),
                OpenWith::Hover => lang.pick(
                    "Rest the cursor on the pill to open it. Clicks do not open it.",
                    "A\u{00e7}mak i\u{00e7}in imleci kaps\u{00fc}l\u{00fc}n \u{00fc}zerinde beklet. T\u{0131}klamalar a\u{00e7}maz.",
                ),
                OpenWith::Both => lang.pick(
                    "Either opens it: a click at once, a hover after the delay.",
                    "\u{0130}kisi de a\u{00e7}ar: t\u{0131}klama an\u{0131}nda, \u{00fc}zerine gelme gecikmeden sonra.",
                ),
            },
        );

        if input.open_with.hovers() {
            *cx.changed |= Self::slider_line(
                ui,
                lang.pick("Delay", "Gecikme"),
                egui::Slider::new(
                    &mut input.hover_delay_ms,
                    0..=InputConfig::MAX_HOVER_DELAY_MS,
                )
                .suffix(" ms"),
            );
            ui.add_space(6.0);
            *cx.changed |= ui
                .toggle(
                    &mut input.hover_in_fullscreen,
                    lang.pick(
                        "Reveal on hover while folded over full-screen apps",
                        "Tam ekran uygulamalarda katlanm\u{0131}\u{015f}ken \u{00fc}zerine \
                         gelince a\u{00e7}",
                    ),
                )
                .changed();
            ui.add_space(12.0);
        }

        if input.open_with.clicks() {
            let trigger = input.mouse_trigger;
            let shown = |kind: MouseTrigger| -> &'static str {
                match (lang, kind) {
                    (Language::En, MouseTrigger::Off) => "Plain click",
                    (Language::Tr, MouseTrigger::Off) => "D\u{00fc}z t\u{0131}klama",
                    (Language::Tr, MouseTrigger::MiddleClick) => "Orta tu\u{015f}",
                    (Language::Tr, MouseTrigger::BackButton) => "Geri yan tu\u{015f}u",
                    (Language::Tr, MouseTrigger::ForwardButton) => "\u{0130}leri yan tu\u{015f}u",
                    (Language::Tr, MouseTrigger::CtrlClick) => "Ctrl + t\u{0131}klama",
                    (Language::Tr, MouseTrigger::AltClick) => "Alt + t\u{0131}klama",
                    (Language::Tr, MouseTrigger::ShiftClick) => "Shift + t\u{0131}klama",
                    (Language::En, other) => other.label(),
                }
            };
            let modifier_tip = lang.pick(
                "Not available on Wayland: the closed pill has no keyboard focus, so Ctrl, Alt \
                 and Shift never arrive. Plain click, middle click and the side buttons work.",
                "Wayland'de kullan\u{0131}lamaz: kapal\u{0131} kaps\u{00fc}l\u{00fc}n klavye \
                 oda\u{011f}\u{0131} yoktur, bu y\u{00fc}zden Ctrl, Alt ve Shift gelmez. D\u{00fc}z \
                 t\u{0131}klama, orta tu\u{015f} ve yan tu\u{015f}lar \u{00e7}al\u{0131}\u{015f}\u{0131}r.",
            );
            Self::row_inline(
                ui,
                lang.pick("Click with", "T\u{0131}klama tu\u{015f}u"),
                |ui| {
                    egui::ComboBox::from_id_salt("mouse_trigger")
                        .selected_text(shown(trigger))
                        .show_ui(ui, |ui| {
                            for kind in MouseTrigger::ALL {
                                if kind.needs_modifiers() {
                                    // Shown so a config carried over from
                                    // Windows keeps its value visible, but it
                                    // cannot select something that never fires.
                                    ui.add_enabled(
                                        false,
                                        egui::SelectableLabel::new(trigger == kind, shown(kind)),
                                    )
                                    .on_disabled_hover_text(modifier_tip);
                                } else if ui
                                    .selectable_label(trigger == kind, shown(kind))
                                    .clicked()
                                {
                                    input.mouse_trigger = kind;
                                    *cx.changed = true;
                                }
                            }
                        });
                },
            );
            Self::note(
                ui,
                if trigger.needs_modifiers() {
                    lang.pick(
                        "Ctrl, Alt and Shift clicks need the keys while the notch is closed, and \
                         Wayland does not deliver them then, so a plain click still opens it here. \
                         Pick Plain click, middle click or a side button instead.",
                        "Ctrl, Alt ve Shift t\u{0131}klamalar\u{0131} \u{00e7}entik kapal\u{0131}yken bu \
                         tu\u{015f}lara ihtiya\u{00e7} duyar ve Wayland onlar\u{0131} iletmez; bu y\u{00fc}zden \
                         d\u{00fc}z t\u{0131}klama yine de a\u{00e7}ar. Yerine d\u{00fc}z t\u{0131}klama, \
                         orta tu\u{015f} veya yan tu\u{015f} se\u{00e7}in.",
                    )
                } else if trigger == MouseTrigger::Off {
                    lang.pick(
                        "Any click on the pill opens it.",
                        "Kaps\u{00fc}le yap\u{0131}lan her t\u{0131}klama a\u{00e7}ar.",
                    )
                } else {
                    lang.pick(
                        "Only this gesture opens it; a plain click on the pill does nothing. It \
                         works even while clicks pass through.",
                        "Yaln\u{0131}zca bu hareket a\u{00e7}ar; d\u{00fc}z t\u{0131}klama etkisizdir. T\u{0131}klama ge\u{00e7}i\u{015f}i a\u{00e7}\u{0131}kken de \u{00e7}al\u{0131}\u{015f}\u{0131}r.",
                    )
                },
            );
        }
    }

    /// When the notch folds away, what counts as covering it, and the tab it
    /// leaves on the screen edge. Wayland never reports the global cursor, so
    /// the tab is the whole way back and its size is a real setting.
    fn sec_retract(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        let lang = cx.cfg.language;
        Self::section_title(
            ui,
            lang.pick(
                "AUTO-RETRACT",
                "KEND\u{0130}N\u{0130} GER\u{0130} \u{00c7}EKME",
            ),
        );
        let retract: &mut RetractConfig = &mut cx.cfg.notch.retract;
        let mut edited = false;

        edited |= ui
            .toggle(
                &mut retract.in_fullscreen,
                lang.pick(
                    "Retract for full-screen apps",
                    "Tam ekran uygulamalarda geri \u{00e7}ekil",
                ),
            )
            .changed();
        ui.add_space(6.0);
        edited |= ui
            .toggle(
                &mut retract.near_windows,
                lang.pick(
                    "Retract when a window comes near",
                    "Pencere yakla\u{015f}\u{0131}nca geri \u{00e7}ekil",
                ),
            )
            .changed();
        ui.add_space(6.0);

        // A distance means nothing while the near-window trigger is off, so the
        // slider stays visible but inert instead of vanishing.
        let near = retract.near_windows;
        edited |= ui
            .add_enabled_ui(near, |ui| {
                Self::slider_line(
                    ui,
                    lang.pick("Distance", "Mesafe"),
                    egui::Slider::new(&mut retract.margin_px, 0..=RetractConfig::MAX_MARGIN_PX)
                        .suffix(" px"),
                )
            })
            .inner;
        ui.add_space(6.0);

        edited |= ui
            .toggle(
                &mut retract.peek_on_toast,
                lang.pick(
                    "Show notifications while retracted",
                    "Geri \u{00e7}ekilmi\u{015f}ken bildirimleri g\u{00f6}ster",
                ),
            )
            .changed();
        ui.add_space(6.0);
        edited |= ui
            .toggle(&mut retract.animate, lang.pick("Animate", "Animasyonlu"))
            .changed();
        ui.add_space(6.0);
        edited |= ui
            .toggle(
                &mut retract.follow_system_motion,
                lang.pick(
                    "Follow the desktop's reduce-motion setting",
                    "Masa\u{00fc}st\u{00fc}n\u{00fc}n hareket azaltma ayar\u{0131}na uy",
                ),
            )
            .changed();
        ui.add_space(10.0);

        edited |= Self::slider_line(
            ui,
            lang.pick("Tab width", "Sekme geni\u{015f}li\u{011f}i"),
            egui::Slider::new(
                &mut retract.handle_width,
                RetractConfig::MIN_HANDLE_WIDTH..=RetractConfig::MAX_HANDLE_WIDTH,
            )
            .suffix(" px"),
        );
        ui.add_space(6.0);
        edited |= Self::slider_line(
            ui,
            lang.pick("Tab height", "Sekme y\u{00fc}ksekli\u{011f}i"),
            egui::Slider::new(
                &mut retract.handle_height,
                RetractConfig::MIN_HANDLE_HEIGHT..=RetractConfig::MAX_HANDLE_HEIGHT,
            )
            .suffix(" px"),
        );
        ui.add_space(10.0);

        Self::note(ui, retract_note(lang));

        *cx.changed |= edited;
        if edited {
            // A config edited by hand can hold values the fold maths cannot
            // draw with, and the sliders above are only one way in.
            cx.cfg.notch.retract.clean();
        }
    }

    fn sec_closing(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        let lang = cx.cfg.language;
        Self::section_title(ui, lang.pick("CLOSE", "KAPATMA"));
        let outside_label = lang.pick("Click outside", "D\u{0131}\u{015f}ar\u{0131} t\u{0131}kla");
        // Wayland layer-shell surfaces are only ever told about input on their
        // own surface, so a click on another application's window cannot be
        // seen. The switch stays visible (and keeps its saved value for the
        // Windows build) but cannot be turned on or relied on here.
        let outside_tip = lang.pick(
            "Not available on Wayland: a layer-shell overlay is never told about clicks on \
             other applications' windows. Close with Esc or by leaving instead.",
            "Wayland'de kullan\u{0131}lamaz: katman kabu\u{011f}\u{0131} kaplamas\u{0131}, di\u{011f}er \
             uygulamalar\u{0131}n pencerelerine yap\u{0131}lan t\u{0131}klamalardan haberdar edilmez. \
             Bunun yerine Esc ile veya imle\u{00e7} ayr\u{0131}l\u{0131}nca kapat\u{0131}n.",
        );
        let input = &mut cx.cfg.notch.input;
        ui.label(
            RichText::new(lang.pick("Close with", "Kapatma y\u{00f6}ntemi"))
                .size(13.0)
                .color(theme::text_primary()),
        );
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(22.0, 10.0);
            *cx.changed |= ui
                .toggle(
                    &mut input.close_on_esc,
                    lang.pick("Esc key", "Esc tu\u{015f}u"),
                )
                .changed();
            *cx.changed |= ui
                .toggle(
                    &mut input.close_on_leave,
                    lang.pick(
                        "Cursor leaves",
                        "\u{0130}mle\u{00e7} ayr\u{0131}l\u{0131}nca",
                    ),
                )
                .changed();
            // Disabled, but still shows the saved value, and says why.
            ui.add_enabled_ui(false, |ui| {
                ui.toggle(&mut input.close_on_outside_click, outside_label)
            })
            .response
            .on_disabled_hover_text(outside_tip);
        });
        ui.add_space(10.0);
        Self::note(
            ui,
            lang.pick(
                "Clicking outside cannot close the notch on Wayland, so Esc or leaving the notch \
                 must stay on.",
                "Wayland'de d\u{0131}\u{015f}ar\u{0131} t\u{0131}klama \u{00e7}enti\u{011f}i \
                 kapatamaz; bu y\u{00fc}zden Esc veya imlecin ayr\u{0131}lmas\u{0131} a\u{00e7}\u{0131}k \
                 kalmal\u{0131}d\u{0131}r.",
            ),
        );
        // Outside-click is the last resort Windows has; here it does nothing,
        // so never leave it as the only switch that is on.
        if !input.close_on_esc && !input.close_on_leave {
            input.close_on_leave = true;
            *cx.changed = true;
        }
        input.clean();
        Self::note(
            ui,
            lang.pick(
                "Esc is only taken while the notch is open, so it reaches your other apps the \
                 rest of the time.",
                "Esc yaln\u{0131}zca \u{00e7}entik a\u{00e7}\u{0131}kken yakalan\u{0131}r.",
            ),
        );
        if input.close_on_leave {
            *cx.changed |= Self::slider_line(
                ui,
                lang.pick("After", "S\u{00fc}re"),
                egui::Slider::new(&mut cx.cfg.notch.collapse_delay_ms, 0..=1500).suffix(" ms"),
            );
            ui.add_space(12.0);
        }
    }

    fn sec_click_through(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        let lang = cx.cfg.language;
        Self::section_title(
            ui,
            lang.pick(
                "CLICKS PASS THROUGH",
                "TIKLAMA GE\u{00c7}\u{0130}\u{015e}\u{0130}",
            ),
        );
        *cx.changed |= ui
            .toggle(
                &mut cx.cfg.notch.click_through,
                lang.pick(
                    "Let clicks go to the window underneath",
                    "T\u{0131}klamalar\u{0131} alttaki pencereye ge\u{00e7}ir",
                ),
            )
            .changed();
        ui.add_space(4.0);
        Self::note(
            ui,
            lang.pick(
                "The notch still opens on hover and still answers the wheel, its right-click \
                 menu and your shortcuts. To switch this back off: the right-click menu, both \
                 mouse buttons together on the notch, the tray icon's menu, or the button at the \
                 top right of this window.",
                "\u{00c7}entik \u{00fc}zerine gelince a\u{00e7}\u{0131}lmaya devam eder; tekerlek, sa\u{011f} t\u{0131}k men\u{00fc}s\u{00fc} ve k\u{0131}sayollar \u{00e7}al\u{0131}\u{015f}\u{0131}r.",
            ),
        );
    }

    fn sec_menu_and_pages(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        let lang = cx.cfg.language;
        Self::section_title(
            ui,
            lang.pick("RIGHT-CLICK MENU", "SA\u{011e} TIK MEN\u{00dc}S\u{00dc}"),
        );
        let input = &mut cx.cfg.notch.input;
        Self::switches(
            ui,
            lang.pick(
                "Opens on",
                "A\u{00e7}\u{0131}ld\u{0131}\u{011f}\u{0131} durumlar",
            ),
            &mut [
                (
                    lang.pick("Closed pill", "Kapal\u{0131} kaps\u{00fc}l"),
                    &mut input.menu_on_pill,
                ),
                (
                    lang.pick("Open panel", "A\u{00e7}\u{0131}k panel"),
                    &mut input.menu_on_panel,
                ),
            ],
            cx.changed,
        );
        Self::note(
            ui,
            lang.pick(
                "Settings, keep open, pause hover, click-through, pages and quit. It works even \
                 while clicks pass through.",
                "Ayarlar, a\u{00e7}\u{0131}k tut, \u{00fc}zerine gelmeyi duraklat, t\u{0131}klama ge\u{00e7}i\u{015f}i, slaytlar ve \u{00e7}\u{0131}k\u{0131}\u{015f}.",
            ),
        );

        Self::section_title(
            ui,
            lang.pick(
                "CHANGE PAGES WITH THE WHEEL",
                "TEKERLEKLE SLAYT GE\u{00c7}\u{0130}\u{015e}\u{0130}",
            ),
        );
        let scroll = cx.cfg.notch.scroll_pages();
        let mut closed = scroll.applies(false);
        let mut open = scroll.applies(true);
        let mut edited = false;
        Self::switches(
            ui,
            lang.pick("Scroll on", "Kayd\u{0131}rma hedefi"),
            &mut [
                (
                    lang.pick("Closed pill", "Kapal\u{0131} kaps\u{00fc}l"),
                    &mut closed,
                ),
                (
                    lang.pick("Open panel", "A\u{00e7}\u{0131}k panel"),
                    &mut open,
                ),
            ],
            &mut edited,
        );
        if edited {
            let mode = ScrollPages::from_parts(closed, open);
            cx.cfg.notch.input.scroll = Some(mode);
            // Kept in step for anything that reads the old switch.
            cx.cfg.notch.scroll_to_switch = mode != ScrollPages::Off;
            *cx.changed = true;
        }
        Self::note(
            ui,
            lang.pick(
                "On the closed pill, scrolling changes the face it rests on; on the open panel, \
                 the page.",
                "Kapal\u{0131} kaps\u{00fc}lde bekleme y\u{00fc}z\u{00fc}n\u{00fc}, a\u{00e7}\u{0131}k panelde aktif slayd\u{0131} de\u{011f}i\u{015f}tirir.",
            ),
        );
    }

    fn sec_shortcuts(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        let lang = cx.cfg.language;
        Self::section_title(ui, lang.pick("KEYBOARD SHORTCUTS", "KLAVYE KISAYOLLARI"));
        ui.label(
            RichText::new(lang.pick(
                "Work from any app. Click a shortcut, then press the keys you want; it needs \
                 Ctrl, Alt, Shift or Super. Esc cancels. The desktop has to approve the \
                 combinations once, so press Bind when the list looks right.",
                "Herhangi bir uygulamadan \u{00e7}al\u{0131}\u{015f}\u{0131}r. Bir k\u{0131}sayola t\u{0131}kla, istedi\u{011f}in tu\u{015f}lara bas (Ctrl, Alt, Shift veya Super gerekli). Esc iptal eder. Masa\u{00fc}st\u{00fc} bu tu\u{015f}lar\u{0131} bir kez onaylamal\u{0131}d\u{0131}r; liste haz\u{0131}r olunca Ba\u{011f}la'ya bas.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );
        ui.add_space(10.0);

        let input = &mut cx.cfg.notch.input;
        let rows: [(&str, &mut Option<Hotkey>); 3] = [
            (
                lang.pick(
                    "Open or close the notch",
                    "\u{00c7}enti\u{011f}i a\u{00e7} veya kapat",
                ),
                &mut input.hotkey_toggle,
            ),
            (
                lang.pick("Clicks pass through", "T\u{0131}klamalar ge\u{00e7}sin"),
                &mut input.hotkey_click_through,
            ),
            (
                lang.pick("Pause hover", "\u{00dc}zerine gelmeyi duraklat"),
                &mut input.hotkey_pause_hover,
            ),
        ];
        for (index, (label, slot)) in rows.into_iter().enumerate() {
            Self::hotkey_row(
                ui,
                label,
                index,
                slot,
                cx.recording_hotkey,
                cx.changed,
                lang,
            );
        }
        Self::divider(ui);
        Self::hotkey_bind_row(ui, cx);
    }

    /// One shortcut: its keys as a button that records new ones, a clear
    /// button, and a note if registration failed.
    fn hotkey_row(
        ui: &mut egui::Ui,
        label: &str,
        index: usize,
        slot: &mut Option<Hotkey>,
        recording: &mut Option<usize>,
        changed: &mut bool,
        lang: Language,
    ) {
        let listening = *recording == Some(index);
        let mut rejected = false;
        if listening {
            let events = ui.input(|i| i.events.clone());
            for event in events {
                let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = event
                else {
                    continue;
                };
                if key == egui::Key::Escape {
                    *recording = None;
                    break;
                }
                let candidate = Hotkey {
                    ctrl: modifiers.ctrl,
                    alt: modifiers.alt,
                    shift: modifiers.shift,
                    win: false,
                    key: key.name().to_owned(),
                };
                // Linux validation: letters, digits, F1-F24, arrows, space,
                // tab, escape, and Super as a modifier once a config carries
                // one over from the Windows build.
                if keys::portal_trigger(&candidate).is_some() {
                    *slot = Some(candidate);
                    *recording = None;
                    *changed = true;
                    break;
                }
                rejected = true;
            }
        }

        let status = keys::status(index);
        Self::row_inline(ui, label, |ui| {
            if slot.is_some() && ui.small_button(lang.pick("Clear", "Temizle")).clicked() {
                *slot = None;
                *recording = None;
                *changed = true;
            }
            let text = if *recording == Some(index) {
                lang.pick("Press keys\u{2026}", "Tu\u{015f}lara bas\u{2026}")
                    .to_owned()
            } else {
                slot.as_ref()
                    .map(Hotkey::label)
                    .unwrap_or_else(|| lang.pick("Not set", "Atanmad\u{0131}").to_owned())
            };
            let picked = *recording == Some(index);
            if Self::segment(ui, &text, picked)
                .on_hover_text(lang.pick(
                    "Click, then press the shortcut",
                    "T\u{0131}kla, ard\u{0131}ndan k\u{0131}sayola bas",
                ))
                .clicked()
            {
                *recording = if picked { None } else { Some(index) };
            }
            // Only ever from the platform's own report, never assumed.
            if slot.is_some() && status == HotkeyStatus::Active {
                ui.label(
                    RichText::new(lang.pick("Active", "Etkin"))
                        .size(10.5)
                        .color(theme::accent()),
                );
            }
        });

        let note = if rejected {
            Some((
                lang.pick(
                    "Add Ctrl, Alt, Shift or Super to a letter, number, arrow or F-key.",
                    "Bir harf, rakam, ok veya F tu\u{015f}una Ctrl, Alt, Shift veya Super ekle.",
                ),
                WARNING,
            ))
        } else if slot.is_some() && status == HotkeyStatus::InUse {
            Some((
                lang.pick(
                    "Another app already uses this shortcut. Pick another.",
                    "Ba\u{015f}ka bir uygulama bu k\u{0131}sayolu zaten kullan\u{0131}yor. Ba\u{015f}ka bir tane se\u{00e7}.",
                ),
                WARNING,
            ))
        } else {
            None
        };
        if let Some((text, colour)) = note {
            ui.label(RichText::new(text).size(11.0).color(colour));
            ui.add_space(8.0);
        }
    }

    /// Binding is the one thing here that opens a desktop dialog, so it is a
    /// button and never a side effect of saving a shortcut.
    fn hotkey_bind_row(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        let lang = cx.cfg.language;
        let configured = cx.cfg.notch.input.hotkeys().iter().flatten().count();
        let outcome = hotkeys::last_bind_outcome();
        let binding = outcome == Some(BindOutcome::Pending);
        Self::row_inline(
            ui,
            lang.pick(
                "Bind with the desktop",
                "Masa\u{00fc}st\u{00fc}ne ba\u{011f}la",
            ),
            |ui| {
                if ui
                    .add_enabled(
                        configured > 0 && !binding,
                        egui::Button::new(lang.pick("Bind\u{2026}", "Ba\u{011f}la\u{2026}")),
                    )
                    .on_hover_text(lang.pick(
                        "Opens the desktop's shortcut dialog and claims the keys above. \
                         Approve it there.",
                        "Masa\u{00fc}st\u{00fc}n\u{00fc}n k\u{0131}sayol penceresini a\u{00e7}ar ve \
                         yukar\u{0131}daki tu\u{015f}lar\u{0131} ister. Orada onayla.",
                    ))
                    .clicked()
                {
                    request(PageAction::BindGlobalShortcuts);
                }
            },
        );

        match outcome {
            Some(BindOutcome::Bound) => {
                ui.label(
                    RichText::new(lang.pick(
                        "Bound. The shortcuts work from any app now.",
                        "Ba\u{011f}land\u{0131}. K\u{0131}sayollar art\u{0131}k her uygulamadan \u{00e7}al\u{0131}\u{015f}\u{0131}r.",
                    ))
                    .size(11.0)
                    .color(theme::accent()),
                );
                ui.add_space(8.0);
            }
            Some(BindOutcome::Pending) => {
                ui.label(
                    RichText::new(lang.pick(
                        "Waiting for the desktop dialog\u{2026}",
                        "Masa\u{00fc}st\u{00fc} penceresi bekleniyor\u{2026}",
                    ))
                    .size(11.0)
                    .color(theme::text_secondary()),
                );
                ui.add_space(8.0);
            }
            Some(BindOutcome::Failed(err)) => {
                let text = match lang {
                    Language::En => format!("Could not bind: {err}"),
                    Language::Tr => format!("Ba\u{011f}lanamad\u{0131}: {err}"),
                };
                ui.label(RichText::new(text).size(11.0).color(WARNING));
                ui.add_space(8.0);
            }
            None if configured == 0 => Self::note(
                ui,
                lang.pick(
                    "Set a shortcut above first, then bind it.",
                    "\u{00d6}nce yukar\u{0131}da bir k\u{0131}sayol ayarla, sonra ba\u{011f}la.",
                ),
            ),
            None => {}
        }

        Self::note(
            ui,
            lang.pick(
                "The desktop owns the dialog and can refuse a combination another app already \
                 uses. If its portal cannot bind them at all, KDE Custom Shortcuts in System \
                 Settings works with `venu --toggle` and `venu --click-through`.",
                "Pencere masa\u{00fc}st\u{00fc}n\u{00fc}nd\u{00fc}r ve ba\u{015f}ka bir uygulaman\u{0131}n \
                 kulland\u{0131}\u{011f}\u{0131} bir bile\u{015f}imi reddedebilir. Portal hi\u{00e7} \
                 ba\u{011f}layam\u{0131}yorsa Sistem Ayarlar\u{0131} \u{203a} KDE \u{00d6}zel \
                 K\u{0131}sayollar `venu --toggle` ve `venu --click-through` ile \u{00e7}al\u{0131}\u{015f}\u{0131}r.",
            ),
        );
    }

    // -- Slides › Now Playing -------------------------------------------------

    // -- General › Features ---------------------------------------------------

    /// Which features the notch carries and in what order: one row each,
    /// dragged by its grip to reorder, with a switch to show or hide it.
    pub(super) fn tab_notch_features(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::note(
            ui,
            cx.cfg.language.pick(
                "Drag a row to change the order the notch and the scroll wheel go through. A \
                 feature you switch off keeps its place for when you switch it back on. Each \
                 one's own settings are under Slides.",
                "S\u{0131}ray\u{0131} de\u{011f}i\u{015f}tirmek i\u{00e7}in bir sat\u{0131}r\u{0131} s\u{00fc}r\u{00fc}kle. Kapatt\u{0131}\u{011f}\u{0131}n \u{00f6}zellik tekrar a\u{00e7}\u{0131}ld\u{0131}\u{011f}\u{0131}nda yerini korur. Her birinin ayarlar\u{0131} Slaytlar alt\u{0131}ndad\u{0131}r.",
            ),
        );
        Self::feature_list(ui, cx.cfg, cx.changed);
    }

    fn feature_list(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        let drag_id = egui::Id::new("feature_list_drag");
        let dragging: Option<SlideKind> = ui.ctx().data(|d| d.get_temp(drag_id)).flatten();
        let mut next_drag = dragging;

        let mut order = cfg.notch.deck_order();
        let mut on: Vec<SlideKind> = cfg.notch.slides.clone();
        let on_count = on.len();
        let mut rows: Vec<(SlideKind, egui::Rect)> = Vec::with_capacity(order.len());
        let mut edited = false;
        let mut nudge: Option<(SlideKind, bool)> = None;

        for &kind in &order {
            let row = Self::feature_row(ui, kind, &mut on, on_count, dragging == Some(kind), lang);
            edited |= row.toggled;
            if row.handle.drag_started() {
                next_drag = Some(kind);
            }
            if row.handle.drag_stopped() {
                next_drag = None;
            }
            // Keyboard: focus a row (Tab), then Alt+Up / Alt+Down moves it.
            if row.handle.has_focus() {
                let (up, down) = ui.input(|i| {
                    (
                        i.modifiers.alt && i.key_pressed(egui::Key::ArrowUp),
                        i.modifiers.alt && i.key_pressed(egui::Key::ArrowDown),
                    )
                });
                if up || down {
                    nudge = Some((kind, down));
                }
            }
            rows.push((kind, row.rect));
            ui.add_space(6.0);
        }

        // While dragging, the row trades places with a neighbour as soon as
        // the pointer passes that neighbour's middle, so the list reflows
        // under the cursor rather than on release.
        if let (Some(kind), Some(pointer)) = (next_drag, ui.ctx().pointer_interact_pos()) {
            if let Some(index) = order.iter().position(|k| *k == kind) {
                let above = index.checked_sub(1).map(|i| rows[i].1.center().y);
                let below = rows.get(index + 1).map(|(_, r)| r.center().y);
                if above.is_some_and(|y| pointer.y < y) {
                    order.swap(index, index - 1);
                    edited = true;
                } else if below.is_some_and(|y| pointer.y > y) {
                    order.swap(index, index + 1);
                    edited = true;
                }
            }
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        if let Some((kind, down)) = nudge {
            if let Some(index) = order.iter().position(|k| *k == kind) {
                let target = if down {
                    (index + 1).min(order.len() - 1)
                } else {
                    index.saturating_sub(1)
                };
                if target != index {
                    order.swap(index, target);
                    edited = true;
                }
            }
        }
        // A drag that ended outside the window never reports a stop.
        if !ui.input(|i| i.pointer.any_down()) {
            next_drag = None;
        }
        ui.ctx().data_mut(|d| d.insert_temp(drag_id, next_drag));

        if edited && cfg.notch.set_deck(order, |kind| on.contains(&kind)) {
            *changed = true;
        }
    }

    /// One row: grip, name and switch. The grip and name are the drag handle;
    /// the switch is left to itself so a click on it never starts a drag.
    fn feature_row(
        ui: &mut egui::Ui,
        kind: SlideKind,
        on: &mut Vec<SlideKind>,
        on_count: usize,
        lifted: bool,
        lang: Language,
    ) -> FeatureRow {
        let background = ui.painter().add(egui::Shape::Noop);
        let mut shown = on.contains(&kind);
        // The last feature that is on stays on: the notch needs a face.
        let locked = shown && on_count <= 1;
        let mut toggled = false;
        let mut switch_left = f32::INFINITY;

        let inner = ui.horizontal(|ui| {
            ui.set_min_height(40.0);
            ui.add_space(12.0);
            let (grip, _) = ui.allocate_exact_size(egui::vec2(10.0, 16.0), egui::Sense::hover());
            let dot = if lifted {
                theme::accent()
            } else {
                theme::text_tertiary()
            };
            for col in 0..2 {
                for line in 0..3 {
                    ui.painter().circle_filled(
                        egui::pos2(
                            grip.left() + 2.0 + col as f32 * 6.0,
                            grip.top() + 2.5 + line as f32 * 5.5,
                        ),
                        1.4,
                        dot,
                    );
                }
            }
            ui.add_space(12.0);
            ui.label(
                RichText::new(kind.label_for(lang))
                    .size(13.0)
                    .color(if shown {
                        theme::text_primary()
                    } else {
                        theme::text_tertiary()
                    }),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(12.0);
                let switch = ui
                    .add_enabled_ui(!locked, |ui| ui.toggle(&mut shown, ""))
                    .inner
                    .on_hover_text(if locked {
                        lang.pick(
                            "At least one feature stays on",
                            "En az bir \u{00f6}zellik a\u{00e7}\u{0131}k kalmal\u{0131}d\u{0131}r",
                        )
                    } else if shown {
                        lang.pick("Hide from the notch", "\u{00c7}entikten gizle")
                    } else {
                        lang.pick("Show in the notch", "\u{00c7}entikte g\u{00f6}ster")
                    });
                switch_left = switch.rect.left();
                if switch.changed() {
                    toggled = true;
                }
            });
        });
        let rect = inner.response.rect;

        let handle_rect = egui::Rect::from_min_max(
            rect.min,
            egui::pos2((switch_left - 8.0).min(rect.right()), rect.bottom()),
        );
        let handle = ui
            .interact(
                handle_rect,
                egui::Id::new(("feature_row", kind)),
                egui::Sense::click_and_drag(),
            )
            .on_hover_cursor(egui::CursorIcon::Grab);
        handle.widget_info(|| {
            let text = match lang {
                Language::En => format!("{}, drag or Alt+arrow keys to reorder", kind.label_for(lang)),
                Language::Tr => format!("{}, s\u{0131}ralamak i\u{00e7}in s\u{00fc}r\u{00fc}kle veya Alt+ok tu\u{015f}lar\u{0131}", kind.label_for(lang)),
            };
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text)
        });

        let hover = ui.ctx().animate_bool_with_time(
            egui::Id::new(("feature_row_hover", kind)),
            handle.hovered() || lifted,
            0.12,
        );
        let fill = if lifted {
            theme::surface_active()
        } else {
            lerp(theme::surface(), theme::surface_hover(), hover)
        };
        let stroke = if lifted || handle.has_focus() {
            egui::Stroke::new(1.0_f32, theme::accent().gamma_multiply(0.7))
        } else {
            egui::Stroke::new(1.0_f32, theme::divider())
        };
        ui.painter().set(
            background,
            egui::Shape::rect_filled(rect, egui::Rounding::same(10.0), fill),
        );
        ui.painter()
            .rect_stroke(rect, egui::Rounding::same(10.0), stroke);

        if toggled {
            if shown {
                on.push(kind);
            } else {
                on.retain(|k| *k != kind);
            }
        }
        FeatureRow {
            rect,
            handle,
            toggled,
        }
    }

    pub(super) fn tab_slides_media(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        let lang = cx.cfg.language;
        Self::section_title(
            ui,
            lang.pick("NOW PLAYING", "\u{015e}\u{0130}MD\u{0130} \u{00c7}ALIYOR"),
        );
        let media = &mut cx.cfg.notch.media;
        *cx.changed |= ui
            .toggle(
                &mut media.live_wave,
                lang.pick(
                    "Bars follow the music",
                    "\u{00c7}ubuklar m\u{00fc}zi\u{011f}e e\u{015f}lik etsin",
                ),
            )
            .changed();
        ui.add_space(4.0);
        ui.label(
            RichText::new(lang.pick(
                "The little equaliser on the pill, the media pod and the player moves with \
                 what is actually playing. It redraws 25 times a second while music plays and \
                 not at all otherwise; off, the bars stand still.",
                "Kaps\u{00fc}ldeki ve oynat\u{0131}c\u{0131}daki ekolayzer m\u{00fc}zik \u{00e7}alarken hareket eder; kapal\u{0131}yken sabit kal\u{0131}r.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );
        ui.add_space(14.0);

        Self::row_stacked(
            ui,
            lang.pick("Player size", "Oynat\u{0131}c\u{0131} boyutu"),
            Some(lang.pick(
                "Auto opens a centred player: the cover or video thumbnail large in the middle, \
                 title, channel and the timeline under it. A short, wide size lays it out side \
                 by side instead.",
                "Otomatik mod ortalanm\u{0131}\u{015f} oynat\u{0131}c\u{0131} a\u{00e7}ar; geni\u{015f} ve k\u{0131}sa boyut yan yana d\u{00fc}zen kullan\u{0131}r.",
            )),
            |ui| {
                Self::size_pair(
                    ui,
                    &mut media.panel_width,
                    &mut media.panel_height,
                    1400,
                    700,
                    cx.changed,
                    lang,
                );
            },
        );
    }

    // -- Slides › Shelf ---------------------------------------------------------

    pub(super) fn tab_slides_shelf(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        let lang = cx.cfg.language;
        Self::section_title(ui, lang.pick("PINNED", "SAB\u{0130}TLENENLER"));
        ui.label(
            RichText::new(lang.pick(
                "Files, folders, apps and scripts, one click away in the notch. Venu stores \
                 only the path: nothing is copied or moved. You can also drop files on the \
                 notch, and right-click an item there for more.",
                "Dosyalar, klas\u{00f6}rler, uygulamalar ve betikler tek t\u{0131}kla \u{00e7}entikte. Venu yaln\u{0131}zca yolu saklar; hi\u{00e7}bir \u{015f}ey kopyalanmaz veya ta\u{015f}\u{0131}nmaz.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );
        ui.add_space(10.0);

        let shelf: &mut ShelfConfig = &mut cx.cfg.notch.shelf;
        let mut remove = None;
        for (index, path) in shelf.items.iter().enumerate() {
            ui.horizontal(|ui| {
                let exists = std::path::Path::new(path).exists();
                let name = venu_core::notch::shelf::display_name(path);
                ui.label(RichText::new(name).size(12.5).color(if exists {
                    theme::text_primary()
                } else {
                    theme::text_tertiary()
                }))
                .on_hover_text(path.as_str());
                if !exists {
                    ui.label(
                        RichText::new(lang.pick("missing", "eksik"))
                            .size(10.5)
                            .color(WARNING),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button(lang.pick("Remove", "Kald\u{0131}r"))
                        .clicked()
                    {
                        remove = Some(index);
                    }
                });
            });
            ui.add_space(4.0);
        }
        if let Some(index) = remove {
            shelf.items.remove(index);
            *cx.changed = true;
        }
        if shelf.items.is_empty() {
            ui.label(
                RichText::new(lang.pick("Nothing pinned yet.", "Hen\u{00fc}z sabitlenen yok."))
                    .size(12.0)
                    .color(theme::text_tertiary()),
            );
        }
        ui.add_space(8.0);
        let full = shelf.items.len() >= ShelfConfig::MAX_ITEMS;
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    !full,
                    egui::Button::new(lang.pick(
                        "Add files or apps\u{2026}",
                        "Dosya veya uygulama ekle\u{2026}",
                    )),
                )
                .clicked()
            {
                for path in filedlg::pick_files(lang.pick("Pin to the Shelf", "Rafa Sabitle")) {
                    *cx.changed |= shelf.pin(&path);
                }
            }
            if ui
                .add_enabled(
                    !full,
                    egui::Button::new(
                        lang.pick("Add a folder\u{2026}", "Klas\u{00f6}r ekle\u{2026}"),
                    ),
                )
                .clicked()
            {
                if let Some(path) = filedlg::pick_folder(
                    lang.pick("Pin a folder to the Shelf", "Rafa Klas\u{00f6}r Sabitle"),
                ) {
                    *cx.changed |= shelf.pin(&path);
                }
            }
        });
        if full {
            let msg = match lang {
                Language::En => format!("The shelf holds up to {} items.", ShelfConfig::MAX_ITEMS),
                Language::Tr => format!(
                    "Raf en fazla {} \u{00f6}\u{011f}e tutabilir.",
                    ShelfConfig::MAX_ITEMS
                ),
            };
            ui.label(RichText::new(msg).size(11.0).color(theme::text_tertiary()));
        }

        Self::divider(ui);
        Self::section_title(
            ui,
            lang.pick("FOLDER PEEK", "KLAS\u{00d6}R \u{00d6}N\u{0130}ZLEME"),
        );
        ui.label(
            RichText::new(lang.pick(
                "Show the newest files of one folder beside the pins, such as Screenshots or \
                 Downloads. Click one to open it; right-click to copy it, ready to paste into \
                 a chat or a document. Venu only looks again when the folder changes.",
                "Ekran G\u{00f6}r\u{00fc}nt\u{00fc}leri veya \u{0130}ndirilenler gibi bir klas\u{00f6}rdeki en yeni dosyalar\u{0131} sabitlenenlerin yan\u{0131}nda g\u{00f6}sterir.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let shown = if shelf.folder.trim().is_empty() {
                lang.pick("No folder", "Klas\u{00f6}r yok").to_owned()
            } else {
                shelf.folder.clone()
            };
            ui.label(RichText::new(shown).size(12.0).color(theme::text_primary()));
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui
                .button(lang.pick("Choose folder\u{2026}", "Klas\u{00f6}r se\u{00e7}\u{2026}"))
                .clicked()
            {
                if let Some(path) = filedlg::pick_folder(
                    lang.pick("Folder to peek into", "\u{0130}zlenecek Klas\u{00f6}r"),
                ) {
                    shelf.folder = path;
                    *cx.changed = true;
                }
            }
            if let Some(screens) = screenshots_folder() {
                if shelf.folder != screens
                    && ui
                        .button(lang.pick(
                            "Use Screenshots",
                            "Ekran G\u{00f6}r\u{00fc}nt\u{00fc}lerini Kullan",
                        ))
                        .clicked()
                {
                    shelf.folder = screens;
                    *cx.changed = true;
                }
            }
            if !shelf.folder.is_empty() && ui.small_button(lang.pick("Clear", "Temizle")).clicked()
            {
                shelf.folder.clear();
                *cx.changed = true;
            }
        });
        ui.add_space(12.0);
        if !shelf.folder.is_empty() {
            *cx.changed |= Self::slider_line(
                ui,
                lang.pick("Show", "G\u{00f6}ster"),
                egui::Slider::new(&mut shelf.folder_count, 1..=ShelfConfig::MAX_FOLDER_COUNT)
                    .suffix(lang.pick(" files", " dosya")),
            );
        }
        Self::deck_note(ui, cx, SlideKind::Shelf);
    }

    // -- Slides › Clipboard -----------------------------------------------------

    pub(super) fn tab_slides_clipboard(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        let lang = cx.cfg.language;
        Self::section_title(
            ui,
            lang.pick(
                "CLIPBOARD HISTORY",
                "PANO GE\u{00c7}M\u{0130}\u{015e}\u{0130}",
            ),
        );
        let clip: &mut ClipboardConfig = &mut cx.cfg.notch.clipboard;
        if ui
            .toggle(
                &mut clip.enabled,
                lang.pick(
                    "Remember text I copy",
                    "Kopyalad\u{0131}\u{011f}\u{0131}m metinleri hat\u{0131}rla",
                ),
            )
            .changed()
        {
            *cx.changed = true;
            // Switching it on is asking to see it: put the page in the deck.
            if clip.enabled && !cx.cfg.notch.slides.contains(&SlideKind::Clipboard) {
                cx.cfg.notch.slides.push(SlideKind::Clipboard);
            }
        }
        ui.add_space(4.0);
        ui.label(
            RichText::new(lang.pick(
                "The last few things you copied, one click to copy again. Kept in memory only: \
                 never written to disk, gone when Venu closes or this is switched off. Anything \
                 a password manager marks as private is skipped.",
                "Son kopyalad\u{0131}klar\u{0131}n\u{0131} tek t\u{0131}kla yeniden kopyala. Yaln\u{0131}zca bellekte tutulur, diske yaz\u{0131}lmaz.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );
        ui.add_space(12.0);
        let clip = &mut cx.cfg.notch.clipboard;
        if clip.enabled {
            *cx.changed |= Self::slider_line(
                ui,
                lang.pick("Keep", "Sakla"),
                egui::Slider::new(&mut clip.max_items, 1..=ClipboardConfig::MAX)
                    .suffix(lang.pick(" items", " \u{00f6}\u{011f}e")),
            );
            ui.add_space(6.0);
            if ui
                .button(lang.pick(
                    "Clear history now",
                    "Ge\u{00e7}mi\u{015f}i \u{015f}imdi temizle",
                ))
                .clicked()
            {
                use venu_core::platform::Clipboard as _;
                let _ = crate::clipboard::LinuxClipboard::new().write_text("");
            }
            ui.add_space(6.0);
        }
        Self::deck_note(ui, cx, SlideKind::Clipboard);
    }

    /// A page only shows if its slide is in the carousel; offer to add it.
    fn deck_note(ui: &mut egui::Ui, cx: &mut PageCtx<'_>, kind: SlideKind) {
        if cx.cfg.notch.slides.contains(&kind) {
            return;
        }
        let lang = cx.cfg.language;
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let msg = match lang {
                Language::En => format!(
                    "{} is switched off in General \u{203A} Features.",
                    kind.label_for(lang)
                ),
                Language::Tr => format!(
                    "{} Genel \u{203A} \u{00d6}zellikler alt\u{0131}nda kapal\u{0131}.",
                    kind.label_for(lang)
                ),
            };
            ui.label(RichText::new(msg).size(11.5).color(theme::text_secondary()));
            if ui
                .small_button(lang.pick("Switch it on", "Etkinle\u{015f}tir"))
                .clicked()
            {
                cx.cfg.notch.show_feature(kind);
                *cx.changed = true;
            }
        });
    }
}

/// What a retracted notch is, in one line. Kept out of the egui code so the
/// EN/TR pair can be checked without a UI context.
fn retract_note(lang: Language) -> &'static str {
    match lang {
        Language::En => {
            "Retracted, Venu waits as a small tab on the screen edge. Hover it (or click it) \
             to bring the notch back; a notification opens it for as long as the toast lasts."
        }
        Language::Tr => {
            "Geri \u{00e7}ekildi\u{011f}inde Venu ekran kenar\u{0131}nda k\u{00fc}\u{00e7}\u{00fc}k \
             bir sekme olarak bekler. Geri getirmek i\u{00e7}in \u{00fc}zerine gel veya \
             t\u{0131}kla; bildirim geldi\u{011f}inde bildirim s\u{00fc}resince \
             a\u{00e7}\u{0131}l\u{0131}r."
        }
    }
}

/// The user's Screenshots folder, if it exists.
fn screenshots_folder() -> Option<String> {
    let pictures = std::env::var_os("XDG_PICTURES_DIR")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| std::path::PathBuf::from(h).join("Pictures"))
        })?;
    let path = pictures.join("Screenshots");
    path.is_dir().then(|| path.to_string_lossy().into_owned())
}

/// What [`SettingsApp::feature_row`] reports back to the list.
struct FeatureRow {
    rect: egui::Rect,
    handle: egui::Response,
    toggled: bool,
}

/// Blend two colours, `t` from 0 (`a`) to 1 (`b`).
fn lerp(a: Color32, b: Color32, t: f32) -> Color32 {
    let mix = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t.clamp(0.0, 1.0)).round() as u8;
    Color32::from_rgba_premultiplied(
        mix(a.r(), b.r()),
        mix(a.g(), b.g()),
        mix(a.b(), b.b()),
        mix(a.a(), b.a()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The retraction note is the only place the tab is explained, so both
    /// languages need real text and a translation must not be a copy.
    #[test]
    fn the_retract_note_exists_in_both_languages() {
        let en = retract_note(Language::En);
        let tr = retract_note(Language::Tr);
        assert!(!en.trim().is_empty());
        assert!(!tr.trim().is_empty());
        assert_ne!(en, tr);
    }
}
