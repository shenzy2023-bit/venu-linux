//! Wayland keyboard handler and dynamic layer-shell keyboard interactivity.

use smithay_client_toolkit::{
    seat::keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
    shell::{wlr_layer::KeyboardInteractivity, WaylandSurface},
};
use wayland_client::{
    protocol::{wl_keyboard, wl_surface},
    Connection, QueueHandle,
};

use super::LinuxAppLoop;

impl LinuxAppLoop {
    /// The keyboard mode the current state asks for: exclusive while typing or
    /// with the menu up, on demand while the panel is open, none while closed.
    pub(super) fn desired_keyboard_interactivity(&self) -> KeyboardInteractivity {
        if self.state.editing || self.menu.is_some() {
            KeyboardInteractivity::Exclusive
        } else if self.state.is_open() {
            KeyboardInteractivity::OnDemand
        } else {
            KeyboardInteractivity::None
        }
    }

    pub(super) fn sync_keyboard_interactivity(&mut self) {
        let desired = self.desired_keyboard_interactivity();
        if desired != self.keyboard_interactivity {
            if let Some(layer) = self.layer.as_ref() {
                layer.set_keyboard_interactivity(desired);
                if !self.needs_redraw && !self.frame_pending {
                    layer.commit();
                }
            }
            self.keyboard_interactivity = desired;
        }
    }
}

impl KeyboardHandler for LinuxAppLoop {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _surface: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _keysyms: &[Keysym],
    ) {
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _surface: &wl_surface::WlSurface,
        _: u32,
    ) {
        self.modifiers = Modifiers::default();
    }

    fn press_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        match event.keysym {
            Keysym::Escape => {
                // The menu and an edit field are transient: Escape always
                // dismisses them. Closing the whole panel is a separate,
                // user-configurable rule.
                if let Some(menu) = self.menu.as_mut() {
                    menu.close();
                }
                if self.state.editing {
                    self.state.cancel_edit();
                }
                if self.state.is_open() && self.cfg.notch.input.close_on_esc {
                    self.state.close_now();
                }
                self.request_redraw();
            }
            Keysym::Up if self.menu.is_some() => {
                if let Some(menu) = &mut self.menu {
                    menu.step_keyboard(false);
                }
                self.request_redraw();
            }
            Keysym::Down if self.menu.is_some() => {
                if let Some(menu) = &mut self.menu {
                    menu.step_keyboard(true);
                }
                self.request_redraw();
            }
            Keysym::Left if !self.state.editing && self.menu.is_none() && self.state.is_open() => {
                self.state.step_slide(-1, &self.cfg);
                self.request_redraw();
            }
            Keysym::Right if !self.state.editing && self.menu.is_none() && self.state.is_open() => {
                self.state.step_slide(1, &self.cfg);
                self.request_redraw();
            }
            Keysym::Return | Keysym::KP_Enter => {
                if let Some(mut menu) = self.menu.take() {
                    if let Some(cmd) = menu.choose_highlighted() {
                        self.apply_menu_command(cmd);
                    }
                    self.request_redraw();
                } else if self.state.editing {
                    self.state.commit_edit(&mut self.cfg);
                    self.request_redraw();
                }
            }
            Keysym::BackSpace if self.state.editing => {
                self.state.backspace();
                self.request_redraw();
            }
            _ if self.state.editing => {
                if let Some(utf8) = event.utf8.as_deref() {
                    for ch in utf8.chars().filter(|c| !c.is_control()) {
                        self.state.type_char(ch);
                    }
                    self.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn repeat_key(
        &mut self,
        conn: &Connection,
        qh: &QueueHandle<Self>,
        keyboard: &wl_keyboard::WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        self.press_key(conn, qh, keyboard, serial, event);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        _event: KeyEvent,
    ) {
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _serial: u32,
        modifiers: Modifiers,
        _raw_modifiers: RawModifiers,
        _layout: u32,
    ) {
        self.modifiers = modifiers;
    }
}
