//! Wayland pointer/seat handlers and notch click hit-testing.

use std::sync::atomic::{AtomicBool, Ordering};

use smithay_client_toolkit::{
    seat::{
        keyboard::Modifiers,
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
        Capability, SeatHandler, SeatState,
    },
    shell::WaylandSurface,
};
use wayland_client::{
    protocol::{wl_pointer, wl_seat},
    Connection, QueueHandle,
};

use venu_core::config::{InputConfig, MouseTrigger, SlideKind};
use venu_core::notch::geom::{self, NotchShape};
use venu_core::notch::layout::{self, Hit, Rect, ShelfRow, Target};
use venu_core::notch::notify;
use venu_core::notch::paint::Toggle;
use venu_core::notch::scene;
use venu_core::notch::shelf;
use venu_core::notch::state::Badge;
use venu_core::notch::timer;
use venu_core::platform::{AudioControl, Clipboard, MediaProvider};

use super::LinuxAppLoop;

/// Linux evdev mouse button codes (`<linux/input-event-codes.h>`).
pub(super) const BTN_LEFT: u32 = 0x110;
pub(super) const BTN_RIGHT: u32 = 0x111;
pub(super) const BTN_MIDDLE: u32 = 0x112;
pub(super) const BTN_SIDE: u32 = 0x113;
pub(super) const BTN_EXTRA: u32 = 0x114;
pub(super) const BTN_FORWARD: u32 = 0x115;
pub(super) const BTN_BACK: u32 = 0x116;

/// True while a left-button drag that started on the Now Playing timeline is
/// still seeking.
///
/// The loop's own fields are declared in `window/mod.rs`, and
/// `NotchState::press` is a click ripple that expires after a few frames, so
/// neither can hold a drag that lasts longer than the ripple. The latch lives
/// here, next to the handlers that set and clear it; there is one notch
/// surface per process, and Wayland delivers the release that clears it.
static MEDIA_SEEKING: AtomicBool = AtomicBool::new(false);

pub(super) fn matches_mouse_trigger(
    trigger: MouseTrigger,
    button: u32,
    modifiers: &Modifiers,
) -> bool {
    match trigger {
        MouseTrigger::Off => false,
        MouseTrigger::MiddleClick => button == BTN_MIDDLE,
        MouseTrigger::BackButton => button == BTN_SIDE || button == BTN_BACK,
        MouseTrigger::ForwardButton => button == BTN_EXTRA || button == BTN_FORWARD,
        MouseTrigger::CtrlClick => button == BTN_LEFT && modifiers.ctrl,
        MouseTrigger::AltClick => button == BTN_LEFT && modifiers.alt,
        MouseTrigger::ShiftClick => button == BTN_LEFT && modifiers.shift,
    }
}

/// Whether a plain left click on the closed pill opens it.
///
/// A middle-click or side-button trigger leaves plain clicks alone, and so do
/// the modifier triggers: a closed Wayland layer surface never receives the
/// modifier keys, so those can never fire there. Keeping plain click working
/// is what stops a config carried over from Windows from locking the user out.
pub(super) fn plain_click_opens(input: &InputConfig) -> bool {
    input.open_with.clicks()
        && (input.mouse_trigger == MouseTrigger::Off || input.mouse_trigger.needs_modifiers())
}

impl LinuxAppLoop {
    pub(super) fn target_at(&self, shape: NotchShape, x: f32, y: f32) -> Option<Target> {
        // A plugin owns the face: its own painted buttons are the panel's
        // targets, and nothing from the built-in slide underneath is drawn, so
        // nothing of it may answer either. The pagination dots below the body
        // are still painted, so they stay reachable.
        if self.plugin_owns_face() {
            if !self.state.is_open() {
                return None;
            }
            if let Some(target) = self.plugin_action_at(x, y) {
                return Some(target);
            }
            return self
                .builtin_target_at(shape, x, y)
                .filter(|target| matches!(target.hit, Hit::SlideDot(_)));
        }
        self.builtin_target_at(shape, x, y)
    }

    /// The built-in slide's own targets, exactly as the painter lays them out.
    fn builtin_target_at(&self, shape: NotchShape, x: f32, y: f32) -> Option<Target> {
        scene::target_at(
            &self.cfg,
            &self.state,
            shape,
            self.target_context(),
            &self.media_snapshot,
            x,
            y,
        )
    }

    /// Whether the open panel is showing Now Playing, the only slide with a
    /// timeline to drag along.
    fn media_slide_active(&self) -> bool {
        self.state.is_open()
            && self
                .cfg
                .notch
                .effective_slides()
                .get(self.state.active)
                .copied()
                == Some(SlideKind::Media)
    }

    /// Seek the current track to wherever `x` falls on `rect`.
    ///
    /// Returns whether a seek happened: a stream whose length the player never
    /// reported has nothing to map a pixel onto, so it stays unseekable rather
    /// than guessing a duration.
    fn seek_media_to(&mut self, x: f32, rect: Rect) -> bool {
        let duration = self.media_snapshot.duration_secs;
        if duration == 0 {
            return false;
        }
        self.media
            .set_position_secs(scene::seek_seconds(x, rect, duration));
        true
    }

    /// The seek strip as it is drawn right now. Recomputed per motion event
    /// rather than latched: it follows the panel if the open panel reflows
    /// mid-drag, and it can never disagree with what is on screen.
    fn media_timeline_rect(&self, shape: NotchShape) -> Rect {
        geom::media_timeline(geom::slide_body(shape))
    }

    fn handle_left_click(&mut self, x: f32, y: f32) {
        if let Some(mut menu) = self.menu.take() {
            if menu.rect.contains(x, y) {
                if let Some(cmd) = menu.choose(x, y) {
                    self.apply_menu_command(cmd);
                }
            } else {
                menu.close();
                if self.state.editing {
                    self.state.cancel_edit();
                }
            }
            self.request_redraw();
            return;
        }

        let shape = self.current_shape();
        if !self.state.is_open() {
            if self.state.editing {
                self.state.cancel_edit();
            }
            // A resting alert toast is its own target: clicking it opens the
            // notification detail, whatever the configured open gesture is.
            // Upstream does the same before its gesture check.
            let toast_id = notify::global_store()
                .read()
                .active_toast
                .as_ref()
                .map(|toast| toast.notification.id);
            if let Some(id) = toast_id {
                let slides = self.cfg.notch.effective_slides();
                if let Some(index) = slides
                    .iter()
                    .position(|slide| *slide == SlideKind::Notifications)
                {
                    self.state.active = index;
                    self.state.selected_notification_id = Some(id);
                    self.state.pinned = true;
                    self.state.dirty = true;
                    let store = notify::global_store();
                    store.write().mark_read(id);
                    store.write().dismiss_toast();
                    self.state.open_sticky();
                    self.request_redraw();
                    return;
                }
            }
            // The resting pill's own transport buttons are targets too; check
            // them before the open gesture, which would otherwise swallow the
            // click (upstream's `pill_targets` runs first for the same reason).
            if let Some(target) = self.target_at(shape, x, y) {
                match target.hit {
                    Hit::Pill(0) => {
                        self.media.prev_track();
                        self.request_redraw();
                        return;
                    }
                    Hit::Pill(1) => {
                        self.media.play_pause();
                        self.request_redraw();
                        return;
                    }
                    Hit::Pill(_) => {
                        self.media.next_track();
                        self.request_redraw();
                        return;
                    }
                    _ => {}
                }
            }
            if plain_click_opens(&self.cfg.notch.input) {
                self.state.open_sticky();
                self.request_redraw();
            }
            return;
        }

        if let Some(target) = self.target_at(shape, x, y) {
            if self.state.editing
                && !matches!(target.hit, Hit::Focus | Hit::StatusAdd | Hit::StatusPlus)
            {
                self.state.cancel_edit();
            }
            self.state.press(target, x, y);
            match target.hit {
                Hit::Pill(0) | Hit::Media(0) => self.media.prev_track(),
                Hit::Pill(1) | Hit::Media(1) => self.media.play_pause(),
                Hit::Pill(_) | Hit::Media(_) => self.media.next_track(),
                Hit::Timer(0) => timer::reset(),
                Hit::Timer(1) => timer::toggle(&self.cfg.notch.timer),
                Hit::Timer(_) => timer::skip(&self.cfg.notch.timer),
                Hit::Toggle(i) => {
                    if let Some(toggle) = Toggle::ALL.get(i as usize) {
                        self.flip_toggle(*toggle);
                    }
                }
                Hit::Shelf(row, index) => {
                    let snap = shelf::snapshot();
                    let list = match row {
                        ShelfRow::Pinned => &snap.pinned,
                        ShelfRow::Recent => &snap.recent,
                    };
                    if let Some(entry) = list.get(index) {
                        shelf::open(&entry.path);
                    }
                }
                Hit::ClipClear => self.clipboard_history.clear(),
                Hit::Clip(index) => {
                    if let Some(text) = self.clipboard_history.get(index).cloned() {
                        if self.clipboard.write_text(&text).is_ok() {
                            self.state.flash(Badge::Copied);
                        }
                    }
                }
                Hit::Focus => self.state.begin_edit(&self.cfg),
                Hit::StatusRow(idx) => {
                    if let Some(item) = self.cfg.status.items.get_mut(idx) {
                        item.done = !item.done;
                        self.state.dirty = true;
                    }
                }
                Hit::StatusAdd | Hit::StatusPlus => {
                    if self.cfg.status.items.len() < layout::STATUS_MAX_ITEMS {
                        self.state.begin_add();
                    }
                }
                Hit::NotifBack => self.state.selected_notification_id = None,
                Hit::NotifDismiss => {
                    if let Some(id) = self.state.selected_notification_id.take() {
                        notify::global_store().write().dismiss_item(id);
                    }
                }
                Hit::NotifClear => notify::global_store().write().clear_all(),
                Hit::NotifRow(index) => {
                    let store = notify::global_store();
                    let id = store.read().items.get(index).map(|item| item.id);
                    if let Some(id) = id {
                        self.state.selected_notification_id = Some(id);
                        store.write().mark_read(id);
                    }
                }
                Hit::UsagePage(delta) => {
                    let store = notify::provider_usage_store();
                    let visible =
                        notify::visible_providers(&store.read(), &self.cfg.notch.usage.providers);
                    let body = geom::slide_body(shape);
                    let per_page = venu_core::notch::layout::usage_rows_per_page(body).max(1);
                    let total_pages = visible.len().div_ceil(per_page).max(1);
                    let current = self.state.usage_page.min(total_pages - 1);
                    self.state.usage_page = if delta < 0 {
                        if current == 0 {
                            total_pages - 1
                        } else {
                            current - 1
                        }
                    } else {
                        (current + 1) % total_pages
                    };
                }
                Hit::MediaSeek => {
                    // Seek on press so a single click jumps, then keep the
                    // latch set so the motion events of a drag follow.
                    let seeking = self.seek_media_to(x, target.rect);
                    MEDIA_SEEKING.store(seeking, Ordering::Relaxed);
                }
                Hit::SlideDot(idx) => {
                    // A dot always means a built-in slide, so it also means the
                    // plugin slide on screen has to give the face back.
                    self.active_plugin_id = None;
                    self.state.cancel_edit();
                    self.state
                        .step_slide(idx as i32 - self.state.active as i32, &self.cfg);
                }
                Hit::PluginAction(idx) => self.press_plugin_action(idx),
            }
            self.request_redraw();
        } else if self.state.editing {
            self.state.cancel_edit();
            self.request_redraw();
        }
    }

    fn flip_toggle(&mut self, toggle: Toggle) {
        // The flip itself stays here: it is a user action, it needs `&mut`, and
        // waiting for the poller's next cycle would make the switch feel dead.
        // What it does not do is read the daemon back — that is the poller's job.
        let mut next = self.toggle_states;
        match toggle {
            Toggle::Mic => {
                let muted = !self.audio.mic_muted().unwrap_or(false);
                self.audio.set_mic_muted(muted);
                next.mic = Some(!muted);
            }
            Toggle::Sound => {
                let muted = !self.audio.is_muted().unwrap_or(false);
                self.audio.set_muted(muted);
                next.sound = Some(!muted);
            }
            Toggle::DarkMode => {
                let dark = !self.toggles.is_dark_mode().unwrap_or(false);
                match self.toggles.set_dark_mode(dark) {
                    Ok(()) => next.dark = Some(dark),
                    Err(err) => eprintln!("[venu-toggles] dark mode toggle failed: {err}"),
                }
            }
            Toggle::KeepAwake => {
                let awake = !self.toggles.is_keep_awake();
                match self.toggles.set_keep_awake(awake) {
                    Ok(()) => next.awake = awake,
                    Err(err) => eprintln!("[venu-toggles] keep-awake toggle failed: {err}"),
                }
            }
        }
        // Keep-awake is a cookie this process owns, so the local value is the
        // only truth for it, whatever the click did.
        next.awake = self.toggles.is_keep_awake();
        if next != self.toggle_states {
            self.toggle_states = next;
        }

        // Ask the poller for the authoritative values on its own thread: no
        // `wpctl`/`kreadconfig6` spawn on the UI thread for a click.
        self.system_poller.trigger_refresh();
    }
}

impl SeatHandler for LinuxAppLoop {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            if let Ok(kb) = self.seat_state.get_keyboard(qh, &seat, None) {
                self.keyboard = Some(kb);
            }
        }
        if capability == Capability::Pointer {
            if self.pointer.is_none() {
                if let Ok(ptr) = self.seat_state.get_pointer(qh, &seat) {
                    self.pointer = Some(ptr);
                }
            }
            // A seat with a pointer is also the seat that carries drag-and-drop.
            self.dnd.attach(&seat, qh);
        }
    }

    fn remove_capability(
        &mut self,
        _conn: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard {
            if let Some(kb) = self.keyboard.take() {
                kb.release();
            }
        }
        if capability == Capability::Pointer {
            if let Some(ptr) = self.pointer.take() {
                ptr.release();
            }
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for LinuxAppLoop {
    fn pointer_frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _pointer: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        use PointerEventKind::*;
        let Some(layer) = self.layer.as_ref() else {
            return;
        };
        let my_surface = layer.wl_surface().clone();

        for event in events {
            if event.surface != my_surface {
                continue;
            }
            let pos = (event.position.0 as f32, event.position.1 as f32);
            match event.kind {
                Enter { .. } => {
                    self.cursor = Some(pos);
                    self.request_redraw();
                }
                Motion { .. } => {
                    self.cursor = Some(pos);
                    // A drag that began on the timeline keeps seeking, even
                    // once the cursor leaves the 3 px line it started on.
                    if self.left_down
                        && MEDIA_SEEKING.load(Ordering::Relaxed)
                        && self.media_slide_active()
                    {
                        let rect = self.media_timeline_rect(self.current_shape());
                        self.seek_media_to(pos.0, rect);
                    }
                    self.request_redraw();
                }
                Leave { .. } => {
                    self.cursor = None;
                    self.state.hot = None;
                    self.request_redraw();
                }
                Press { button, .. } => {
                    self.cursor = Some(pos);
                    if button == BTN_LEFT {
                        self.left_down = true;
                        // A new press starts out not seeking, whatever a
                        // dropped release left behind; the timeline's own
                        // press sets the latch again below.
                        MEDIA_SEEKING.store(false, Ordering::Relaxed);
                    } else if button == BTN_RIGHT {
                        self.right_down = true;
                    }
                    if self.left_down && self.right_down {
                        self.cfg.notch.click_through = !self.cfg.notch.click_through;
                        self.state.dirty = true;
                        self.state.flash(Badge::ClickThrough);
                        self.request_redraw();
                    } else if matches_mouse_trigger(
                        self.cfg.notch.input.mouse_trigger,
                        button,
                        &self.modifiers,
                    ) {
                        self.state.toggle_open();
                        self.request_redraw();
                    } else if button == BTN_LEFT {
                        self.handle_left_click(pos.0, pos.1);
                    } else if button == BTN_RIGHT {
                        let menu_allowed = if self.state.is_open() {
                            self.cfg.notch.input.menu_on_panel
                        } else {
                            self.cfg.notch.input.menu_on_pill
                        };
                        if menu_allowed {
                            self.open_context_menu(pos.0, pos.1);
                        }
                    } else if button == BTN_MIDDLE
                        && self.cfg.notch.input.mouse_trigger == MouseTrigger::Off
                    {
                        self.state.toggle_open();
                        self.request_redraw();
                    }
                }
                Release { button, .. } => {
                    if button == BTN_LEFT {
                        self.left_down = false;
                        // The drag ends here whatever the cursor did: a latch
                        // left set would make the next plain hover seek.
                        MEDIA_SEEKING.store(false, Ordering::Relaxed);
                    } else if button == BTN_RIGHT {
                        self.right_down = false;
                    }
                    if self.state.press.is_some() {
                        self.state.press = None;
                        self.request_redraw();
                    }
                }
                Axis {
                    horizontal,
                    vertical,
                    ..
                } => {
                    if self.cfg.notch.scroll_pages().applies(self.state.is_open()) {
                        let mut steps = 0i32;
                        if vertical.discrete != 0 {
                            steps = if vertical.discrete > 0 { 1 } else { -1 };
                            self.scroll_accum = 0.0;
                        } else if horizontal.discrete != 0 {
                            steps = if horizontal.discrete > 0 { 1 } else { -1 };
                            self.scroll_accum = 0.0;
                        } else if vertical.value120 != 0 || horizontal.value120 != 0 {
                            let delta = if vertical.value120.abs() >= horizontal.value120.abs() {
                                vertical.value120
                            } else {
                                horizontal.value120
                            };
                            self.scroll_accum += delta as f32;
                            while self.scroll_accum >= 120.0 {
                                steps += 1;
                                self.scroll_accum -= 120.0;
                            }
                            while self.scroll_accum <= -120.0 {
                                steps -= 1;
                                self.scroll_accum += 120.0;
                            }
                        } else {
                            let delta = if vertical.absolute.abs() >= horizontal.absolute.abs() {
                                vertical.absolute as f32
                            } else {
                                horizontal.absolute as f32
                            };
                            self.scroll_accum += delta;
                            if self.scroll_accum.abs() >= 15.0 {
                                steps = if self.scroll_accum > 0.0 { 1 } else { -1 };
                                self.scroll_accum = 0.0;
                            }
                        }

                        if steps != 0 {
                            if !self.state.is_open() {
                                self.state.face_override = true;
                            }
                            self.step_carousel(steps);
                            self.request_redraw();
                        }
                    }
                }
            }
        }
    }
}
