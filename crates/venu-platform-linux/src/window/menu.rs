//! Right-click context menu construction, command dispatch, and settings child launch.

use std::process::{Command, Stdio};
use std::time::Duration;

use venu_core::i18n::MenuStrings;
use venu_core::notch::layout::Rect;
use venu_core::notch::menu::{self, MenuCommand, MenuRow, MenuView};

use super::LinuxAppLoop;

impl LinuxAppLoop {
    pub(super) fn open_context_menu(&mut self, x: f32, y: f32) {
        let m = MenuStrings::for_lang(self.cfg.language);
        let mut rows = vec![
            MenuRow::toggle(
                MenuCommand::TogglePin,
                m.pin_open,
                menu::glyph::PIN,
                self.state.pinned,
            ),
            if self.state.hover_paused() {
                MenuRow::item(MenuCommand::ResumeHover, m.resume_hover, menu::glyph::PAUSE)
            } else {
                MenuRow::item(MenuCommand::PauseHover, m.pause_hover, menu::glyph::PAUSE)
            },
            MenuRow::toggle(
                MenuCommand::ToggleClickThrough,
                m.click_through,
                menu::glyph::POINTER,
                self.cfg.notch.click_through,
            ),
            MenuRow::Pair(
                menu::Half {
                    command: MenuCommand::PreviousPage,
                    label: m.prev,
                    glyph: menu::glyph::PREVIOUS,
                },
                menu::Half {
                    command: MenuCommand::NextPage,
                    label: m.next,
                    glyph: menu::glyph::NEXT,
                },
            ),
        ];
        if self.state.is_open() {
            rows.push(MenuRow::item(
                MenuCommand::Close,
                m.close_notch,
                menu::glyph::CLOSE,
            ));
        }
        rows.push(MenuRow::item(
            MenuCommand::Settings,
            m.open_settings,
            menu::glyph::SETTINGS,
        ));
        rows.push(MenuRow::Separator);
        rows.push(MenuRow::danger(
            MenuCommand::Quit,
            m.quit_venu,
            menu::glyph::POWER,
        ));

        let frame = Rect::new(
            4.0,
            4.0,
            self.width as f32 - 4.0,
            (self.height as f32 - 4.0).min(menu::MAX_H),
        );
        self.menu = Some(MenuView::new(rows, (x, y), frame));
        self.request_redraw();
    }

    pub(super) fn open_settings(&mut self) {
        if let Some(mut child) = self.settings_child.take() {
            match child.try_wait() {
                Ok(None) => {
                    self.settings_child = Some(child);
                    return;
                }
                Ok(Some(_)) => {}
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        }

        // Launch the eframe Settings window in a dedicated `--settings` subprocess so
        // `winit` owns the main thread of its process without conflicting with the
        // Wayland layer-shell event loop; config edits sync back via `config.json` mtime.
        match std::env::current_exe() {
            Ok(exe) => match Command::new(exe)
                .arg("--settings")
                .env("VENU_SETTINGS_CHILD", "1")
                .stdin(Stdio::null())
                .spawn()
            {
                Ok(child) => self.settings_child = Some(child),
                Err(err) => eprintln!("[venu-settings] failed to spawn settings process: {err}"),
            },
            Err(err) => eprintln!("[venu-settings] failed to resolve current_exe: {err}"),
        }
    }

    pub(super) fn apply_menu_command(&mut self, cmd: MenuCommand) {
        match cmd {
            MenuCommand::Settings => self.open_settings(),
            MenuCommand::TogglePin => {
                self.state.toggle_pinned();
                self.tray.set_pinned(self.state.pinned);
            }
            MenuCommand::PauseHover => self.state.pause_hover(Some(Duration::from_secs(300))),
            MenuCommand::ResumeHover => self.state.pause_hover(None),
            MenuCommand::NextPage => self.state.step_slide(1, &self.cfg),
            MenuCommand::PreviousPage => self.state.step_slide(-1, &self.cfg),
            MenuCommand::ToggleClickThrough => {
                self.cfg.notch.click_through = !self.cfg.notch.click_through;
                self.state.dirty = true;
                self.state.flash_click_through();
                self.tray.set_click_through(self.cfg.notch.click_through);
            }
            MenuCommand::Close => self.state.close_now(),
            MenuCommand::Quit => self.exit = true,
            _ => {}
        }
        self.request_redraw();
    }
}
