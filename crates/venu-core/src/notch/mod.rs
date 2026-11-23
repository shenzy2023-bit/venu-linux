//! Platform-independent notch logic: animations, geometry, layout, state
//! machine, theme tokens, timers, calendar parsing, notifications, shelf,
//! and border effects.

pub mod anim;
pub mod audio;
pub mod battery;
pub mod calendar;
pub mod effects;
pub mod geom;
pub mod icons;
pub mod keys;
pub mod layout;
pub mod menu;
pub mod notify;
pub mod paint;
pub mod paint_panels;
pub mod retract;
pub mod scene;
pub mod shelf;
pub mod state;
pub mod theme;
pub mod timer;
pub mod usage;

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

/// Requests from outside the notch — the tray menu — carried out on the
/// next tick. The way back from a setup the notch itself cannot be used to
/// undo, such as click-through on with hover-only opening.
pub mod rescue {
    use super::*;

    pub const OPEN: u8 = 1;
    pub const TOGGLE_CLICK_THROUGH: u8 = 2;
    pub const RESET_CONTROLS: u8 = 4;

    static PENDING: AtomicU8 = AtomicU8::new(0);
    static CLICK_THROUGH_ON: AtomicBool = AtomicBool::new(false);

    pub fn request(what: u8) {
        PENDING.fetch_or(what, Ordering::AcqRel);
    }

    pub fn take() -> u8 {
        PENDING.swap(0, Ordering::AcqRel)
    }

    /// Whether clicks pass through right now, for the tray menu's tick mark.
    pub fn click_through_on() -> bool {
        CLICK_THROUGH_ON.load(Ordering::Acquire)
    }

    pub fn publish(on: bool) {
        CLICK_THROUGH_ON.store(on, Ordering::Release);
    }
}
