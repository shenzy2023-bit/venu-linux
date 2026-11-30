//! Linux system tray integration via `ksni` (KDE/freedesktop StatusNotifierItem).
//!
//! Exposes [`LinuxTrayIcon`] implementing [`venu_core::platform::TrayIcon`] and
//! a non-blocking [`TrayAction`] queue so the main event loop can react to
//! menu activations and icon clicks without blocking the D-Bus tray thread.

use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{Duration, Instant};

use ksni::blocking::TrayMethods;
use ksni::menu::{CheckmarkItem, MenuItem, StandardItem};
use venu_core::i18n::{Language, TrayStrings};
use venu_core::platform::TrayIcon;

const MAX_TRAY_ACTIONS: usize = 64;

/// First wait before retrying a failed StatusNotifierItem registration.
const RETRY_MIN_DELAY: Duration = Duration::from_secs(2);
/// Upper bound for that wait, so a long-dead watcher costs almost nothing but a
/// freshly started plasmashell is still picked up within half a minute.
const RETRY_MAX_DELAY: Duration = Duration::from_secs(30);

/// Actions emitted by the system tray icon and its context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    OpenNotch,
    OpenSettings,
    TogglePin,
    ToggleClickThrough,
    ResetControls,
    Quit,
}

struct VenuTray {
    tx: SyncSender<TrayAction>,
    visible: bool,
    tooltip: String,
    pinned: bool,
    click_through: bool,
    language: Language,
    icon: ksni::Icon,
}

impl VenuTray {
    fn send(&self, action: TrayAction) {
        let _ = self.tx.try_send(action);
    }
}

impl ksni::Tray for VenuTray {
    fn id(&self) -> String {
        "venu".to_owned()
    }

    fn title(&self) -> String {
        "Venu".to_owned()
    }

    fn status(&self) -> ksni::Status {
        if self.visible {
            ksni::Status::Active
        } else {
            ksni::Status::Passive
        }
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![self.icon.clone()]
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "Venu".to_owned(),
            description: self.tooltip.clone(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(TrayAction::OpenSettings);
    }

    fn secondary_activate(&mut self, _x: i32, _y: i32) {
        self.send(TrayAction::OpenNotch);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let t = TrayStrings::for_lang(self.language);
        vec![
            StandardItem {
                label: t.open_toggle_notch.to_owned(),
                activate: Box::new(|this: &mut Self| this.send(TrayAction::OpenNotch)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: t.open_settings.to_owned(),
                activate: Box::new(|this: &mut Self| this.send(TrayAction::OpenSettings)),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: t.pin_open.to_owned(),
                checked: self.pinned,
                activate: Box::new(|this: &mut Self| {
                    this.pinned = !this.pinned;
                    this.send(TrayAction::TogglePin);
                }),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: t.click_through.to_owned(),
                checked: self.click_through,
                activate: Box::new(|this: &mut Self| {
                    this.click_through = !this.click_through;
                    this.send(TrayAction::ToggleClickThrough);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: t.reset_controls.to_owned(),
                activate: Box::new(|this: &mut Self| this.send(TrayAction::ResetControls)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: t.quit.to_owned(),
                activate: Box::new(|this: &mut Self| this.send(TrayAction::Quit)),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// Backoff bookkeeping for StatusNotifierItem re-registration.
///
/// Deliberately free of D-Bus and clock side effects and driven by an injected
/// `Instant`, so the timing decision can be unit-tested without a session bus.
struct RetrySchedule {
    failures: u32,
    next_attempt: Option<Instant>,
}

impl RetrySchedule {
    fn new() -> Self {
        Self {
            failures: 0,
            next_attempt: None,
        }
    }

    /// Wait after `failures` consecutive failed attempts: 2 s, 4 s, 8 s, 16 s,
    /// then capped at 30 s. Exponential rather than fixed so a watcher that
    /// never shows up (headless session) is not hammered every couple of
    /// seconds, while a restarted plasmashell is re-registered quickly.
    fn delay(failures: u32) -> Duration {
        let doublings = failures.saturating_sub(1).min(8);
        (RETRY_MIN_DELAY * (1u32 << doublings)).min(RETRY_MAX_DELAY)
    }

    fn may_attempt(&self, now: Instant) -> bool {
        self.next_attempt.is_none_or(|at| now >= at)
    }

    fn record_success(&mut self) {
        self.failures = 0;
        self.next_attempt = None;
    }

    fn record_failure(&mut self, now: Instant) {
        self.failures = self.failures.saturating_add(1);
        self.next_attempt = Some(now + Self::delay(self.failures));
    }
}

/// System tray icon and menu for Linux desktops supporting StatusNotifierItem.
pub struct LinuxTrayIcon {
    handle: Option<ksni::blocking::Handle<VenuTray>>,
    /// Kept so a retry can hand the rebuilt tray a sender to the same queue.
    tx: SyncSender<TrayAction>,
    rx: Receiver<TrayAction>,
    pending: VecDeque<TrayAction>,
    visible: bool,
    tooltip: String,
    pinned: bool,
    click_through: bool,
    language: Language,
    retry: RetrySchedule,
}

impl Default for LinuxTrayIcon {
    fn default() -> Self {
        Self::new()
    }
}

impl LinuxTrayIcon {
    /// Create and register the StatusNotifierItem tray service.
    ///
    /// If D-Bus or a StatusNotifierWatcher is unavailable (e.g. in headless
    /// test environments), the tray degrades gracefully to a no-op stub and
    /// keeps retrying in [`Self::ensure_registered`].
    pub fn new() -> Self {
        let mut icon = Self::unregistered();
        icon.ensure_registered();
        icon
    }

    /// The exact state [`Self::new`] starts from, built without touching D-Bus.
    ///
    /// Split out of [`Self::new`] so the "no handle yet, a registration is
    /// still owed" contract can be asserted deterministically, whether or not
    /// the test runner happens to have a live session bus and watcher.
    fn unregistered() -> Self {
        let (tx, rx) = mpsc::sync_channel(MAX_TRAY_ACTIONS);
        Self {
            handle: None,
            tx,
            rx,
            pending: VecDeque::new(),
            visible: true,
            tooltip: TrayStrings::for_lang(Language::En).tooltip.to_owned(),
            pinned: false,
            click_through: false,
            language: Language::En,
            retry: RetrySchedule::new(),
        }
    }

    /// Build a tray object carrying the current icon state.
    ///
    /// Factored out of [`Self::new`] so a retry registers exactly the same
    /// StatusNotifierItem the first attempt would have (same id, icon, menu
    /// labels and checkmark state) instead of a bare default instance.
    fn build_tray(&self) -> VenuTray {
        VenuTray {
            tx: self.tx.clone(),
            visible: self.visible,
            tooltip: self.tooltip.clone(),
            pinned: self.pinned,
            click_through: self.click_through,
            language: self.language,
            icon: build_ksni_icon(),
        }
    }

    /// Register the tray again when the first attempt could not reach
    /// `org.kde.StatusNotifierWatcher`.
    ///
    /// ksni only starts watching the watcher name once a registration attempt
    /// succeeded, so starting before plasmashell (or right while it restarts)
    /// used to leave the tray dead for the whole process — and with it the
    /// tray-only recovery path for click-through. Retrying on the poll path
    /// costs one failed D-Bus call per backoff step, and once a registration
    /// succeeds ksni itself re-registers on watcher restarts.
    fn ensure_registered(&mut self) {
        if self.handle.is_some() {
            return;
        }
        let now = Instant::now();
        if !self.retry.may_attempt(now) {
            return;
        }
        match self.build_tray().assume_sni_available(true).spawn() {
            Ok(handle) => {
                self.handle = Some(handle);
                self.retry.record_success();
            }
            Err(_) => self.retry.record_failure(now),
        }
    }

    /// Synchronize the tray menu labels and tooltip with the active language.
    pub fn set_language(&mut self, language: Language) {
        let tooltip = TrayStrings::for_lang(language).tooltip.to_owned();
        self.language = language;
        self.tooltip = tooltip.clone();
        if let Some(handle) = &self.handle {
            handle.update(|tray| {
                tray.language = language;
                tray.tooltip = tooltip;
            });
        }
    }

    /// Synchronize the "Pin Open" checkmark state in the tray menu.
    pub fn set_pinned(&mut self, pinned: bool) {
        self.pinned = pinned;
        if let Some(handle) = &self.handle {
            handle.update(|tray| tray.pinned = pinned);
        }
    }

    /// Synchronize the "Clicks pass through the notch" checkmark state in the tray menu.
    pub fn set_click_through(&mut self, enabled: bool) {
        self.click_through = enabled;
        if let Some(handle) = &self.handle {
            handle.update(|tray| tray.click_through = enabled);
        }
    }

    /// Whether the StatusNotifierItem still has no handle, i.e. a later
    /// [`Self::poll_action`] may still register it.
    ///
    /// The window loop uses this to keep its one-second wake alive while the
    /// session is idle: without a wake there is no poll, and without a poll a
    /// tray that started before plasmashell would never come back.
    pub fn needs_registration(&self) -> bool {
        self.handle.is_none()
    }

    /// Pop the next queued [`TrayAction`], if any.
    ///
    /// Also drives the registration retry: the window loop calls this every
    /// frame, so a tray that failed to start later appears without a timer.
    pub fn poll_action(&mut self) -> Option<TrayAction> {
        self.ensure_registered();
        self.poll_events();
        self.pending.pop_front()
    }
}

impl TrayIcon for LinuxTrayIcon {
    fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
        if let Some(handle) = &self.handle {
            handle.update(|tray| tray.visible = visible);
        }
    }

    fn set_tooltip(&mut self, tooltip: &str) {
        self.tooltip = tooltip.to_owned();
        let owned = self.tooltip.clone();
        if let Some(handle) = &self.handle {
            handle.update(|tray| tray.tooltip = owned);
        }
    }

    fn poll_events(&mut self) {
        while let Ok(action) = self.rx.try_recv() {
            if self.pending.len() >= MAX_TRAY_ACTIONS {
                self.pending.pop_front();
            }
            self.pending.push_back(action);
        }
    }
}

impl Drop for LinuxTrayIcon {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            handle.shutdown();
        }
    }
}

const ICON_SIZE: u32 = 32;

/// Generate a crisp 32x32 RGBA32 bitmap of the Venu notch pill with a warm accent indicator.
pub fn generate_tray_icon_rgba() -> (u32, u32, Vec<u8>) {
    let w = ICON_SIZE;
    let h = ICON_SIZE;
    let mut rgba = vec![0u8; (w * h * 4) as usize];

    // Pill geometry centered at (16, 16): width 26, height 13, corner radius 6.5.
    let cx = 15.5_f32;
    let cy = 15.5_f32;
    let half_w = 13.0_f32;
    let half_h = 6.5_f32;
    let radius = 6.5_f32;

    // Accent dot inside the right side of the pill.
    let dot_x = 22.0_f32;
    let dot_y = 15.5_f32;
    let dot_r = 2.4_f32;

    for y in 0..h {
        for x in 0..w {
            let px = x as f32;
            let py = y as f32;

            // Signed distance to rounded rectangle.
            let qx = (px - cx).abs() - (half_w - radius);
            let qy = (py - cy).abs() - (half_h - radius);
            let sdf = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius;

            // Anti-aliased outer edge and subtle 1px light rim.
            let body_alpha = (0.5 - sdf).clamp(0.0, 1.0);
            if body_alpha <= 0.0 {
                continue;
            }

            let rim = ((-sdf).clamp(0.0, 1.2) / 1.2) * (1.0 - ((-sdf - 1.2).clamp(0.0, 1.0)));
            let dot_dist = (px - dot_x).hypot(py - dot_y) - dot_r;
            let dot_alpha = (0.5 - dot_dist).clamp(0.0, 1.0);

            // Base dark pill (#14151B) with crisp light rim and warm amber/blue accent dot.
            let base_r = 20.0_f32 + rim * 195.0;
            let base_g = 21.0_f32 + rim * 200.0;
            let base_b = 27.0_f32 + rim * 215.0;

            let r = base_r * (1.0 - dot_alpha) + 118.0 * dot_alpha;
            let g = base_g * (1.0 - dot_alpha) + 148.0 * dot_alpha;
            let b = base_b * (1.0 - dot_alpha) + 250.0 * dot_alpha;

            let idx = ((y * w + x) * 4) as usize;
            rgba[idx] = r.round().clamp(0.0, 255.0) as u8;
            rgba[idx + 1] = g.round().clamp(0.0, 255.0) as u8;
            rgba[idx + 2] = b.round().clamp(0.0, 255.0) as u8;
            rgba[idx + 3] = (body_alpha * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }

    (w, h, rgba)
}

fn rgba_to_argb_icon(width: u32, height: u32, mut rgba: Vec<u8>) -> ksni::Icon {
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.rotate_right(1);
    }
    ksni::Icon {
        width: width as i32,
        height: height as i32,
        data: rgba,
    }
}

fn build_ksni_icon() -> ksni::Icon {
    let (w, h, rgba) = generate_tray_icon_rgba();
    rgba_to_argb_icon(w, h, rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_bitmap_has_expected_dimensions_and_non_empty_pixels() {
        let (w, h, rgba) = generate_tray_icon_rgba();
        assert_eq!(w, 32);
        assert_eq!(h, 32);
        assert_eq!(rgba.len(), (w * h * 4) as usize);

        let opaque_pixels = rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 0).count();
        assert!(opaque_pixels > 100, "expected visible pill bitmap");
        // Corners outside the pill should remain transparent.
        assert_eq!(rgba[3], 0);
    }

    #[test]
    fn argb_conversion_swaps_rgba_to_argb() {
        let icon = rgba_to_argb_icon(1, 1, vec![10, 20, 30, 255]);
        assert_eq!(icon.width, 1);
        assert_eq!(icon.height, 1);
        assert_eq!(icon.data, vec![255, 10, 20, 30]);
    }

    #[test]
    fn needs_registration_is_true_before_the_first_registration() {
        // `LinuxTrayIcon::new()` starts from this state and only then tries to
        // spawn the StatusNotifierItem. Asserting on the pre-registration
        // state keeps the test honest on a machine whose session bus and
        // `org.kde.StatusNotifierWatcher` are live (where `new()` really does
        // register and then correctly reports `false`).
        let icon = LinuxTrayIcon::unregistered();
        assert!(
            icon.needs_registration(),
            "a tray without a handle still owes a registration"
        );
    }

    #[test]
    fn retry_delay_doubles_and_caps() {
        assert_eq!(RetrySchedule::delay(1), Duration::from_secs(2));
        assert_eq!(RetrySchedule::delay(2), Duration::from_secs(4));
        assert_eq!(RetrySchedule::delay(3), Duration::from_secs(8));
        assert_eq!(RetrySchedule::delay(4), Duration::from_secs(16));
        assert_eq!(RetrySchedule::delay(5), RETRY_MAX_DELAY);
        assert_eq!(RetrySchedule::delay(u32::MAX), RETRY_MAX_DELAY);
    }

    #[test]
    fn retry_schedule_gates_attempts_and_resets_after_success() {
        let start = Instant::now();
        let mut retry = RetrySchedule::new();

        // The very first attempt is immediate; there is nothing to wait for.
        assert!(retry.may_attempt(start));

        retry.record_failure(start);
        assert!(!retry.may_attempt(start + Duration::from_millis(1_999)));
        assert!(retry.may_attempt(start + RETRY_MIN_DELAY));

        // A second consecutive failure backs off to 4 s even when the caller
        // polls back immediately after the first delay elapsed.
        retry.record_failure(start);
        assert!(!retry.may_attempt(start + RETRY_MIN_DELAY));
        assert!(retry.may_attempt(start + Duration::from_secs(4)));

        retry.record_success();
        assert!(
            retry.may_attempt(start),
            "a successful registration clears the backoff"
        );
    }
}
