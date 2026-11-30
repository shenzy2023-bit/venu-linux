//! Right-click context menu construction, command dispatch, and settings child launch.

use std::process::{Command, Stdio};
use std::time::Duration;

use venu_core::i18n::MenuStrings;
use venu_core::notch::layout::{Hit, Rect, ShelfRow};
use venu_core::notch::menu::{self, MenuCommand, MenuRow, MenuView};
use venu_core::notch::shelf::{self, ShelfEntry};
use venu_core::notch::state::Badge;
use venu_core::platform::Clipboard;

use super::helpers::spawn_xdg_open;
use super::LinuxAppLoop;

/// Everything [`menu_rows_for`] needs, so the row list can be built and tested
/// without a Wayland loop.
#[derive(Debug, Clone, Copy)]
pub(super) struct MenuInputs<'a> {
    pub menu: &'a MenuStrings,
    /// The shelf tile under the click, already resolved from the live
    /// snapshot. Its path, not its index, ends up in the commands.
    pub shelf: Option<&'a ShelfEntry>,
    pub clipboard_items: usize,
    pub pinned: bool,
    pub hover_paused: bool,
    pub click_through: bool,
    pub open: bool,
}

/// The shelf entry a hit points at, read from the snapshot lists.
///
/// The row and index come from the click target, but the path is copied out
/// here: the menu never stores an index that a later shelf edit could
/// re-point at a different file.
pub(super) fn resolve_shelf_entry(
    hit: &Hit,
    pinned: &[ShelfEntry],
    recent: &[ShelfEntry],
) -> Option<ShelfEntry> {
    let Hit::Shelf(row, index) = hit else {
        return None;
    };
    let list = match row {
        ShelfRow::Pinned => pinned,
        ShelfRow::Recent => recent,
    };
    list.get(*index).cloned()
}

/// The menu's rows: the shelf tile's own actions first, then the global ones.
pub(super) fn menu_rows_for(inputs: MenuInputs<'_>) -> Vec<MenuRow> {
    let m = inputs.menu;
    let mut rows = Vec::new();

    if let Some(entry) = inputs.shelf {
        let path = entry.path.clone();
        rows.push(MenuRow::item(
            MenuCommand::Open(path.clone()),
            m.shelf_open,
            menu::glyph::OPEN,
        ));
        rows.push(MenuRow::item(
            MenuCommand::CopyPath(path.clone()),
            m.shelf_copy,
            menu::glyph::COPY,
        ));
        rows.push(MenuRow::item(
            MenuCommand::Reveal(path.clone()),
            m.shelf_reveal,
            menu::glyph::FOLDER,
        ));
        rows.push(if entry.pinned {
            MenuRow::danger(MenuCommand::Unpin(path), m.shelf_unpin, menu::glyph::UNPIN)
        } else {
            MenuRow::item(MenuCommand::Pin(path), m.shelf_pin, menu::glyph::PIN)
        });
        rows.push(MenuRow::Separator);
    } else if inputs.open && inputs.clipboard_items > 0 {
        rows.push(MenuRow::danger(
            MenuCommand::ClearClipboard,
            m.clear_clipboard,
            menu::glyph::CLEAR,
        ));
        rows.push(MenuRow::Separator);
    }

    rows.push(MenuRow::toggle(
        MenuCommand::TogglePin,
        m.pin_open,
        menu::glyph::PIN,
        inputs.pinned,
    ));
    if inputs.hover_paused {
        rows.push(MenuRow::item(
            MenuCommand::ResumeHover,
            m.resume_hover,
            menu::glyph::PAUSE,
        ));
    } else {
        rows.push(MenuRow::item(
            MenuCommand::PauseHover,
            m.pause_hover,
            menu::glyph::PAUSE,
        ));
    }
    rows.push(MenuRow::toggle(
        MenuCommand::ToggleClickThrough,
        m.click_through,
        menu::glyph::POINTER,
        inputs.click_through,
    ));
    rows.push(MenuRow::Pair(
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
    ));
    if inputs.open {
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
    rows
}

impl LinuxAppLoop {
    /// The shelf tile under `(x, y)`, resolved from the live snapshot.
    fn shelf_entry_at(&self, x: f32, y: f32) -> Option<ShelfEntry> {
        let hit = self.target_at(self.current_shape(), x, y)?.hit;
        let snapshot = shelf::snapshot();
        resolve_shelf_entry(&hit, &snapshot.pinned, &snapshot.recent)
    }

    pub(super) fn open_context_menu(&mut self, x: f32, y: f32) {
        // Folded, the surface is a 6 px tab and the card would be swallowed by
        // the same squash that swallows the panel. A right click there means
        // "bring it back", so unfold and let the next click open the menu.
        if self.state.fold.is_folded() {
            self.state.open_sticky();
            self.request_redraw();
            return;
        }
        let shelf_entry = self.shelf_entry_at(x, y);
        let open = self.state.is_open();
        let rows = menu_rows_for(MenuInputs {
            menu: MenuStrings::for_lang(self.cfg.language),
            shelf: shelf_entry.as_ref(),
            clipboard_items: if open {
                self.clipboard_history.len()
            } else {
                0
            },
            pinned: self.state.pinned,
            hover_paused: self.state.hover_paused(),
            click_through: self.cfg.notch.click_through,
            open,
        });

        let frame = Rect::new(
            4.0,
            4.0,
            self.width as f32 - 4.0,
            (self.height as f32 - 4.0).min(menu::MAX_H),
        );
        self.menu = Some(MenuView::new(rows, (x, y), frame));
        self.request_redraw();
    }

    /// Copy a shelf path onto the clipboard, flashing the same badge the
    /// Clipboard slide uses.
    fn copy_shelf_path(&mut self, path: &str) {
        if self.clipboard.write_text(path).is_ok() {
            self.state.flash(Badge::Copied);
        }
    }

    /// Pin or unpin a shelf path. The shelf worker picks the config change up
    /// on the next tick and rebuilds the snapshot.
    fn set_shelf_pinned(&mut self, path: &str, pinned: bool) {
        if pinned {
            if self.cfg.notch.shelf.pin(path) {
                self.state.dirty = true;
                self.state.flash(Badge::AddedToShelf);
            }
            return;
        }
        let before = self.cfg.notch.shelf.items.len();
        self.cfg.notch.shelf.items.retain(|item| item != path);
        if before != self.cfg.notch.shelf.items.len() {
            self.state.dirty = true;
        }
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
            // The carousel is one deck: built-in slides then the live plugin
            // slides, so the menu's page commands take the same path as a
            // scroll and never strand a plugin slide.
            MenuCommand::NextPage => self.step_carousel(1),
            MenuCommand::PreviousPage => self.step_carousel(-1),
            MenuCommand::ToggleClickThrough => {
                self.cfg.notch.click_through = !self.cfg.notch.click_through;
                self.state.dirty = true;
                self.state.flash_click_through();
                self.tray.set_click_through(self.cfg.notch.click_through);
            }
            MenuCommand::Close => self.state.close_now(),
            MenuCommand::Quit => self.exit = true,
            // Shelf actions carry the path read from the snapshot when the
            // menu was built, so a shelf edited while it was up cannot
            // redirect them to another tile. `spawn_xdg_open` validates its
            // target through `venu_core::launch::validate_open_target`.
            MenuCommand::Open(path) => spawn_xdg_open(&path),
            MenuCommand::CopyPath(path) => self.copy_shelf_path(&path),
            // Put the file itself on the clipboard as `text/uri-list`, which
            // is what file managers paste as a real file copy. Fall back to
            // the path text when no `wl-copy` is available.
            MenuCommand::CopyFile(path) => {
                if self.clipboard.copy_files(&[path.as_str()]).is_ok() {
                    self.state.flash(Badge::Copied);
                } else {
                    self.copy_shelf_path(&path);
                }
            }
            MenuCommand::Reveal(path) => shelf::reveal(&path),
            MenuCommand::Pin(path) => self.set_shelf_pinned(&path, true),
            MenuCommand::Unpin(path) => self.set_shelf_pinned(&path, false),
            MenuCommand::ClearClipboard => {
                self.clipboard_history.clear();
            }
        }
        self.request_redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use venu_core::i18n::Language;

    fn entry(path: &str, pinned: bool) -> ShelfEntry {
        ShelfEntry {
            path: path.to_owned(),
            name: venu_core::notch::shelf::display_name(path),
            pinned,
            exists: true,
        }
    }

    fn global_rows(m: &MenuStrings, open: bool) -> Vec<MenuRow> {
        let mut rows = vec![
            MenuRow::toggle(MenuCommand::TogglePin, m.pin_open, menu::glyph::PIN, false),
            MenuRow::item(MenuCommand::PauseHover, m.pause_hover, menu::glyph::PAUSE),
            MenuRow::toggle(
                MenuCommand::ToggleClickThrough,
                m.click_through,
                menu::glyph::POINTER,
                false,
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
        if open {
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
        rows
    }

    fn inputs<'a>(m: &'a MenuStrings, shelf: Option<&'a ShelfEntry>) -> MenuInputs<'a> {
        MenuInputs {
            menu: m,
            shelf,
            clipboard_items: 0,
            pinned: false,
            hover_paused: false,
            click_through: false,
            open: true,
        }
    }

    #[test]
    fn a_shelf_tile_gets_its_own_rows_then_the_global_ones() {
        let m = MenuStrings::for_lang(Language::En);
        let tile = entry("/home/me/notes.txt", false);
        let rows = menu_rows_for(inputs(m, Some(&tile)));

        // Four tile actions and the separator that closes them off.
        assert_eq!(
            rows[0],
            MenuRow::item(
                MenuCommand::Open("/home/me/notes.txt".to_owned()),
                m.shelf_open,
                menu::glyph::OPEN
            )
        );
        assert_eq!(
            rows[1],
            MenuRow::item(
                MenuCommand::CopyPath("/home/me/notes.txt".to_owned()),
                m.shelf_copy,
                menu::glyph::COPY
            )
        );
        assert_eq!(
            rows[2],
            MenuRow::item(
                MenuCommand::Reveal("/home/me/notes.txt".to_owned()),
                m.shelf_reveal,
                menu::glyph::FOLDER
            )
        );
        assert_eq!(
            rows[3],
            MenuRow::item(
                MenuCommand::Pin("/home/me/notes.txt".to_owned()),
                m.shelf_pin,
                menu::glyph::PIN
            )
        );
        assert_eq!(rows[4], MenuRow::Separator);
        assert_eq!(&rows[5..], global_rows(m, true).as_slice());
    }

    #[test]
    fn a_pinned_tile_offers_unpin_instead_of_pin() {
        let m = MenuStrings::for_lang(Language::Tr);
        let tile = entry("/home/me/notes.txt", true);
        let rows = menu_rows_for(inputs(m, Some(&tile)));
        assert_eq!(
            rows[3],
            MenuRow::danger(
                MenuCommand::Unpin("/home/me/notes.txt".to_owned()),
                m.shelf_unpin,
                menu::glyph::UNPIN
            )
        );
        assert_eq!(m.shelf_unpin, "Kald\u{0131}r");
        assert_eq!(m.shelf_open, "Varsay\u{0131}lan uygulamayla a\u{00E7}");
    }

    #[test]
    fn a_non_shelf_hit_keeps_only_the_global_rows() {
        let m = MenuStrings::for_lang(Language::En);
        let rows = menu_rows_for(inputs(m, None));
        assert_eq!(rows, global_rows(m, true));
        assert!(
            !rows.iter().any(|row| matches!(
                row,
                MenuRow::Item {
                    command: MenuCommand::Open(_)
                        | MenuCommand::CopyPath(_)
                        | MenuCommand::Reveal(_)
                        | MenuCommand::Pin(_)
                        | MenuCommand::Unpin(_),
                    ..
                }
            )),
            "no tile actions without a tile"
        );
    }

    #[test]
    fn a_closed_menu_keeps_the_global_rows_without_close() {
        let m = MenuStrings::for_lang(Language::En);
        let mut i = inputs(m, None);
        i.open = false;
        assert_eq!(menu_rows_for(i), global_rows(m, false));
    }

    #[test]
    fn the_tile_entry_is_resolved_by_row_and_index() {
        let pinned = vec![entry("/home/me/a.txt", true)];
        let recent = vec![entry("/home/me/b.txt", false)];
        assert_eq!(
            resolve_shelf_entry(&Hit::Shelf(ShelfRow::Pinned, 0), &pinned, &recent).map(|e| e.path),
            Some("/home/me/a.txt".to_owned())
        );
        assert_eq!(
            resolve_shelf_entry(&Hit::Shelf(ShelfRow::Recent, 0), &pinned, &recent).map(|e| e.path),
            Some("/home/me/b.txt".to_owned())
        );
        assert_eq!(
            resolve_shelf_entry(&Hit::Shelf(ShelfRow::Recent, 9), &pinned, &recent),
            None
        );
        assert_eq!(resolve_shelf_entry(&Hit::Focus, &pinned, &recent), None);
    }

    #[test]
    fn a_built_menu_keeps_the_path_even_if_the_shelf_changes() {
        // The menu was built from snapshot index 0 ...
        let mut recent = vec![entry("/home/me/first.txt", false)];
        let resolved = resolve_shelf_entry(&Hit::Shelf(ShelfRow::Recent, 0), &[], &recent)
            .expect("tile resolves");
        let rows = menu_rows_for(inputs(MenuStrings::for_lang(Language::En), Some(&resolved)));
        // ... then the shelf was re-listed and index 0 is a different file.
        recent[0] = entry("/home/me/second.txt", false);
        assert_eq!(
            rows[0],
            MenuRow::item(
                MenuCommand::Open("/home/me/first.txt".to_owned()),
                MenuStrings::for_lang(Language::En).shelf_open,
                menu::glyph::OPEN
            )
        );
        assert!(
            !rows.iter().any(|row| matches!(
                row,
                MenuRow::Item {
                    command: MenuCommand::Open(path),
                    ..
                } if path == "/home/me/second.txt"
            )),
            "the action never follows the index"
        );
    }
}
