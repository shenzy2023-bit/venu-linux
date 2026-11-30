//! Plugins settings page: the host switch, the plugins found on disk, and each
//! plugin's own declared settings.
//!
//! Discovery here only reads `plugin.json` files — no plugin is started — so the
//! page can scan on the UI thread. Running a plugin is the overlay's job;
//! `Reload All` asks it to rescan through the control socket.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Frame, Layout, Margin, Rect, RichText, Rounding, Sense, Stroke, Vec2,
};

use venu_core::config::PluginConfig;
use venu_core::i18n::{Language, PluginSettingsStrings};
use venu_core::plugin::{PluginRecord, SettingField, SettingKind};

use crate::plugin_host::{discover_plugins, system_plugins_dir, user_plugins_dir};

use super::{theme, PageCtx, SettingsApp, ToggleExt};

/// How long a scan stays good. Short enough that a folder dropped in from a
/// terminal shows up on its own, long enough that the list is not re-read on
/// every frame.
const SCAN_TTL: Duration = Duration::from_secs(5);

/// Height of one row in the installed-plugins list.
const ROW_HEIGHT: f32 = 46.0;

/// Width reserved on the right of a row for the state label and its switch.
const ROW_ACTION_WIDTH: f32 = 168.0;

/// The plugins found on disk, kept between frames.
///
/// Discovery is filesystem work, not process work, but it still costs a few
/// `read_dir`/`read_to_string` calls; caching it for [`SCAN_TTL`] keeps the page
/// from repeating them sixty times a second.
#[derive(Debug, Default)]
pub(super) struct PluginCache {
    records: Vec<PluginRecord>,
    scanned_at: Option<Instant>,
    selected: Option<String>,
}

impl PluginCache {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// Drops the cached scan, so the next [`Self::refresh`] reads the folders
    /// again whatever the TTL says.
    pub(super) fn invalidate(&mut self) {
        self.scanned_at = None;
    }

    pub(super) fn records(&self) -> &[PluginRecord] {
        &self.records
    }

    /// The plugin whose settings card is open, if any.
    pub(super) fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    pub(super) fn select(&mut self, id: &str) {
        self.selected = Some(id.to_owned());
    }

    /// Re-reads the plugin folders when the cache is empty, older than
    /// [`SCAN_TTL`], or `force`d.
    ///
    /// `disabled_ids` comes from the config rather than the cache so the list
    /// always agrees with the switches on screen.
    pub(super) fn refresh(&mut self, disabled_ids: &[String], force: bool) {
        let fresh = !force && self.scanned_at.is_some_and(|at| at.elapsed() < SCAN_TTL);
        if fresh {
            return;
        }
        self.records = discover_plugins(&search_dirs(), disabled_ids);
        self.scanned_at = Some(Instant::now());

        // The open settings card follows the plugin list: if the plugin it was
        // showing is gone, fall back to the first one instead of a blank card.
        let still_there = self
            .selected
            .as_deref()
            .is_some_and(|id| self.records.iter().any(|record| record.id().as_str() == id));
        if !still_there {
            self.selected = self
                .records
                .first()
                .map(|record| record.id().as_str().to_owned());
        }
    }
}

/// The directories Venu discovers plugins in, in shadowing order.
fn search_dirs() -> Vec<PathBuf> {
    [user_plugins_dir(), Some(system_plugins_dir())]
        .into_iter()
        .flatten()
        .collect()
}

// -- setting values ------------------------------------------------------
//
// A plugin declares its settings; the user's answers live in `PluginConfig`.
// These helpers are the only place that knows how a `SettingKind` maps onto a
// JSON value, so reading, writing and resetting cannot drift apart — and they
// are pure, so the mapping is tested without a window.

/// What a field falls back to when the user has not answered it.
fn default_value(field: &SettingField) -> serde_json::Value {
    let declared = field
        .default
        .as_ref()
        .filter(|value| matches_kind(value, &field.kind));
    match declared {
        Some(value) => value.clone(),
        None => match &field.kind {
            SettingKind::Text => serde_json::json!(""),
            SettingKind::Bool => serde_json::json!(false),
            SettingKind::Number { min, .. } => serde_json::json!(min.unwrap_or(0.0)),
            SettingKind::Select { options } => {
                serde_json::json!(options.first().cloned().unwrap_or_default())
            }
        },
    }
}

/// Whether `value` can be shown by an editor of this `kind`.
///
/// A plugin that changed a setting's kind between versions leaves an answer of
/// the old shape behind; showing it would either panic an editor or write a
/// value the plugin cannot read.
fn matches_kind(value: &serde_json::Value, kind: &SettingKind) -> bool {
    match kind {
        SettingKind::Text => value.is_string(),
        SettingKind::Bool => value.is_boolean(),
        SettingKind::Number { .. } => value.is_number(),
        SettingKind::Select { options } => value
            .as_str()
            .is_some_and(|text| options.iter().any(|option| option == text)),
    }
}

/// The value in force for `field`: the saved answer when it has the right
/// shape, otherwise the field's default.
fn effective_value(cfg: &PluginConfig, id: &str, field: &SettingField) -> serde_json::Value {
    cfg.settings
        .get(id)
        .and_then(|saved| saved.get(&field.key))
        .filter(|value| matches_kind(value, &field.kind))
        .cloned()
        .unwrap_or_else(|| default_value(field))
}

/// Clamps a number into the range the plugin declared.
///
/// A manifest is third-party data: it may declare `min` above `max`, and it may
/// declare nothing at all. Neither is worth a panic in the settings window.
fn clamp_number(number: f64, kind: &SettingKind) -> f64 {
    let SettingKind::Number { min, max } = kind else {
        return number;
    };
    let number = if number.is_finite() { number } else { 0.0 };
    match (min, max) {
        (Some(lo), Some(hi)) if lo <= hi => number.clamp(*lo, *hi),
        // An inverted range is a manifest bug; the upper bound is the one a
        // reader of the manifest would expect to win.
        (Some(_), Some(hi)) => *hi,
        (Some(lo), None) => number.max(*lo),
        (None, Some(hi)) => number.min(*hi),
        (None, None) => number,
    }
}

/// The declared range, when it is usable as one.
fn number_range(kind: &SettingKind) -> Option<std::ops::RangeInclusive<f64>> {
    match kind {
        SettingKind::Number {
            min: Some(lo),
            max: Some(hi),
        } if lo <= hi => Some(*lo..=*hi),
        _ => None,
    }
}

fn read_text(cfg: &PluginConfig, id: &str, field: &SettingField) -> String {
    effective_value(cfg, id, field)
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

fn read_bool(cfg: &PluginConfig, id: &str, field: &SettingField) -> bool {
    effective_value(cfg, id, field)
        .as_bool()
        .unwrap_or_default()
}

fn read_number(cfg: &PluginConfig, id: &str, field: &SettingField) -> f64 {
    let number = effective_value(cfg, id, field).as_f64().unwrap_or_default();
    clamp_number(number, &field.kind)
}

fn read_select(cfg: &PluginConfig, id: &str, field: &SettingField) -> String {
    effective_value(cfg, id, field)
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// Stores one answer. Returns whether anything changed, so a page only marks
/// the config dirty when it really is.
fn write_value(cfg: &mut PluginConfig, id: &str, key: &str, value: serde_json::Value) -> bool {
    let saved = cfg.settings.entry(id.to_owned()).or_default();
    if saved.get(key) == Some(&value) {
        return false;
    }
    saved.insert(key.to_owned(), value);
    true
}

/// Drops every answer for `id`, so the plugin falls back to its own defaults.
/// Returns whether there was anything to drop.
fn reset_settings(cfg: &mut PluginConfig, id: &str) -> bool {
    cfg.settings.remove(id).is_some()
}

/// Switches one plugin on or off, keeping `disabled_ids` free of duplicates.
fn set_plugin_enabled(cfg: &mut PluginConfig, id: &str, enabled: bool) -> bool {
    let currently_off = cfg.disabled_ids.iter().any(|off| off == id);
    if enabled {
        if !currently_off {
            return false;
        }
        cfg.disabled_ids.retain(|off| off != id);
    } else {
        if currently_off {
            return false;
        }
        cfg.disabled_ids.push(id.to_owned());
    }
    true
}

// -- page ----------------------------------------------------------------

/// One row of the installed-plugins list, already resolved for the current
/// language so the list can be drawn without borrowing the cache.
struct PluginRow {
    id: String,
    name: String,
    version: String,
    chip: String,
    enabled: bool,
}

fn row_data(records: &[PluginRecord], lang: Language) -> Vec<PluginRow> {
    records
        .iter()
        .map(|record| PluginRow {
            id: record.id().as_str().to_owned(),
            name: record.manifest.name.resolve(lang).to_owned(),
            version: record.manifest.version.clone(),
            chip: format!(
                "{} \u{00B7} {}s",
                record.manifest.mode.label().to_lowercase(),
                record.manifest.interval_secs
            ),
            enabled: record.enabled,
        })
        .collect()
}

impl SettingsApp {
    /// Renders the Plugins page.
    pub(super) fn page_plugins(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        let lang = cx.cfg.language;
        let s = PluginSettingsStrings::for_lang(lang);

        cx.plugins.refresh(&cx.cfg.plugins.disabled_ids, false);

        // Header first: where plugins live and the two buttons that act on
        // the folder, then the master switch, then what is installed.
        draw_folder_row(ui, cx, s);
        draw_note(ui);
        ui.add_space(4.0);
        draw_host_row(ui, cx, s);

        Self::divider(ui);
        Self::section_title(ui, s.installed_heading);

        let rows = row_data(cx.plugins.records(), lang);
        if rows.is_empty() {
            draw_empty(ui, s);
            return;
        }
        draw_list(ui, cx, s, &rows);

        Self::divider(ui);
        draw_selected_settings(ui, cx, s, lang);
    }
}

/// The master switch, and what off means.
fn draw_host_row(ui: &mut egui::Ui, cx: &mut PageCtx<'_>, s: &PluginSettingsStrings) {
    SettingsApp::row_inline(ui, s.enable_host, |ui| {
        if ui.toggle(&mut cx.cfg.plugins.enabled, "").changed() {
            *cx.changed = true;
            cx.plugins.invalidate();
            let _ = crate::ipc::send_control_command(crate::ipc::CMD_PLUGINS_RELOAD);
        }
    });
    ui.label(
        RichText::new(if cx.cfg.plugins.enabled {
            s.enable_host_hint
        } else {
            s.host_off_hint
        })
        .size(11.0)
        .color(theme::text_tertiary()),
    );
}

/// The folder the user drops plugins into, and the two buttons that act on it.
fn draw_folder_row(ui: &mut egui::Ui, cx: &mut PageCtx<'_>, s: &PluginSettingsStrings) {
    SettingsApp::section_title(ui, s.folder_heading);

    let folder = user_plugins_dir();
    let path = folder
        .as_deref()
        .map(display_path)
        .unwrap_or_else(|| "~/.config/venu/plugins".to_owned());
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(path)
                .font(egui::FontId::monospace(11.0))
                .color(theme::text_secondary()),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button(s.open_folder).clicked() {
                if let Err(err) = open_plugins_folder() {
                    set_note(ui, format!("{} {err}", s.open_failed), true);
                }
            }
            if ui.button(s.reload_all).clicked() {
                cx.plugins.invalidate();
                cx.plugins.refresh(&cx.cfg.plugins.disabled_ids, true);
                match crate::ipc::send_control_command(crate::ipc::CMD_PLUGINS_RELOAD) {
                    Ok(true) => set_note(ui, s.reloaded.to_owned(), false),
                    Ok(false) => set_note(ui, s.overlay_off.to_owned(), false),
                    Err(err) => set_note(ui, err, true),
                }
            }
        });
    });
}

/// Where the folder and reload buttons leave their last result.
fn note_id() -> egui::Id {
    egui::Id::new("plugins_note")
}

fn set_note(ui: &egui::Ui, text: String, error: bool) {
    ui.data_mut(|data| data.insert_temp(note_id(), (error, text)));
}

fn draw_note(ui: &mut egui::Ui) {
    if let Some((error, text)) = ui.data(|data| data.get_temp::<(bool, String)>(note_id())) {
        ui.add_space(6.0);
        ui.label(RichText::new(text).size(11.0).color(if error {
            theme::text_primary()
        } else {
            theme::text_tertiary()
        }));
    }
}

fn draw_empty(ui: &mut egui::Ui, s: &PluginSettingsStrings) {
    Frame::none()
        .fill(theme::surface())
        .rounding(Rounding::same(9.0))
        .stroke(Stroke::new(1.0_f32, theme::divider()))
        .inner_margin(Margin::symmetric(14.0, 14.0))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                RichText::new(s.empty)
                    .size(13.0)
                    .color(theme::text_primary()),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new(s.empty_hint)
                    .size(11.0)
                    .color(theme::text_secondary()),
            );
            ui.add_space(8.0);
            let galley = ui.painter().layout_no_wrap(
                s.cli_hint.to_owned(),
                egui::FontId::monospace(11.0),
                theme::text_secondary(),
            );
            let (rect, _) =
                ui.allocate_exact_size(Vec2::new(galley.size().x + 16.0, 24.0), Sense::hover());
            ui.painter()
                .rect_filled(rect, Rounding::same(6.0), theme::surface_hover());
            ui.painter().galley(
                egui::pos2(rect.left() + 8.0, rect.center().y - galley.size().y * 0.5),
                galley,
                theme::text_secondary(),
            );
        });
}

/// The plugin list, plus whatever the user clicked on it.
fn draw_list(
    ui: &mut egui::Ui,
    cx: &mut PageCtx<'_>,
    s: &PluginSettingsStrings,
    rows: &[PluginRow],
) {
    let selected = cx.plugins.selected().map(str::to_owned);
    let mut picked: Option<String> = None;
    let mut switched: Option<(String, bool)> = None;

    for row in rows {
        let is_selected = selected.as_deref() == Some(row.id.as_str());
        let (clicked, toggle) = draw_row(ui, s, row, is_selected);
        if clicked && !is_selected {
            picked = Some(row.id.clone());
        }
        if let Some(on) = toggle {
            switched = Some((row.id.clone(), on));
        }
        ui.add_space(6.0);
    }

    if let Some(id) = picked {
        cx.plugins.select(&id);
    }
    if let Some((id, on)) = switched {
        if set_plugin_enabled(&mut cx.cfg.plugins, &id, on) {
            *cx.changed = true;
            cx.plugins.invalidate();
            let _ = crate::ipc::send_control_command(crate::ipc::CMD_PLUGINS_RELOAD);
        }
    }
}

/// One clickable plugin row. Returns whether the row was clicked, and the new
/// state when its switch was flipped.
fn draw_row(
    ui: &mut egui::Ui,
    s: &PluginSettingsStrings,
    row: &PluginRow,
    selected: bool,
) -> (bool, Option<bool>) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, ROW_HEIGHT), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, &row.name)
    });

    let hover =
        ui.ctx()
            .animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.11);
    let fill = if selected {
        theme::surface_hover()
    } else {
        theme::surface().gamma_multiply(1.0 + 0.5 * hover)
    };
    let stroke = if selected {
        Stroke::new(1.0_f32, theme::text_tertiary())
    } else {
        Stroke::new(1.0_f32, theme::divider())
    };
    ui.painter().rect(rect, Rounding::same(9.0), fill, stroke);

    let inner = rect.shrink2(Vec2::new(12.0, 0.0));
    let split = (inner.right() - ROW_ACTION_WIDTH).max(inner.left() + 40.0);
    let left_rect = Rect::from_min_max(inner.min, egui::pos2(split, inner.bottom()));
    let right_rect = Rect::from_min_max(egui::pos2(split + 8.0, inner.top()), inner.max);

    let mut left = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(left_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    left.set_clip_rect(left_rect);

    let (dot_rect, _) = left.allocate_exact_size(Vec2::new(10.0, ROW_HEIGHT), Sense::hover());
    left.painter().circle_filled(
        dot_rect.center(),
        3.5,
        if row.enabled {
            theme::text_primary()
        } else {
            theme::text_tertiary()
        },
    );
    left.add_space(6.0);

    let name_width = (left_rect.width() - 190.0).max(80.0);
    left.allocate_ui_with_layout(
        Vec2::new(name_width, ROW_HEIGHT),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(&row.name)
                        .size(13.0)
                        .color(theme::text_primary()),
                )
                .truncate(),
            );
        },
    );
    if !row.version.is_empty() {
        left.add_space(4.0);
        left.label(
            RichText::new(format!("v{}", row.version))
                .font(egui::FontId::monospace(10.5))
                .color(theme::text_tertiary()),
        );
    }
    left.add_space(8.0);
    chip(&mut left, &row.chip);

    let mut right = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(right_rect)
            .layout(Layout::right_to_left(Align::Center)),
    );
    let mut on = row.enabled;
    let mut toggle = None;
    if right.toggle(&mut on, "").changed() {
        toggle = Some(on);
    }
    right.add_space(10.0);
    let (state, tone) = if row.enabled {
        (s.running, theme::text_primary())
    } else {
        (s.disabled, theme::text_tertiary())
    };
    right.label(RichText::new(state).size(11.5).color(tone));

    (response.clicked(), toggle)
}

/// A small monospace pill, used for a plugin's mode and interval.
fn chip(ui: &mut egui::Ui, text: &str) {
    let galley = ui.painter().layout_no_wrap(
        text.to_owned(),
        egui::FontId::monospace(10.0),
        theme::text_secondary(),
    );
    let (rect, _) = ui.allocate_exact_size(Vec2::new(galley.size().x + 14.0, 18.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, Rounding::same(9.0), theme::surface_hover());
    ui.painter().galley(
        egui::pos2(rect.left() + 7.0, rect.center().y - galley.size().y * 0.5),
        galley,
        theme::text_secondary(),
    );
}

/// The selected plugin's own settings, rendered from its `settings_schema`.
fn draw_selected_settings(
    ui: &mut egui::Ui,
    cx: &mut PageCtx<'_>,
    s: &PluginSettingsStrings,
    lang: Language,
) {
    let Some(id) = cx.plugins.selected().map(str::to_owned) else {
        return;
    };
    let Some((name, version, schema)) = cx
        .plugins
        .records()
        .iter()
        .find(|record| record.id().as_str() == id)
        .map(|record| {
            (
                record.manifest.name.resolve(lang).to_owned(),
                record.manifest.version.clone(),
                record.manifest.settings_schema.clone(),
            )
        })
    else {
        return;
    };

    SettingsApp::section_title(ui, s.settings_heading);
    ui.horizontal(|ui| {
        ui.label(RichText::new(name).size(13.5).color(theme::text_primary()));
        if !version.is_empty() {
            ui.label(
                RichText::new(format!("v{version}"))
                    .font(egui::FontId::monospace(10.5))
                    .color(theme::text_tertiary()),
            );
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button(s.reset_defaults).clicked() && reset_settings(&mut cx.cfg.plugins, &id) {
                *cx.changed = true;
                let _ = crate::ipc::send_control_command(crate::ipc::CMD_PLUGINS_RELOAD);
            }
        });
    });
    ui.add_space(10.0);

    if schema.is_empty() {
        ui.label(
            RichText::new(s.no_settings)
                .size(11.5)
                .color(theme::text_secondary()),
        );
        return;
    }

    Frame::none()
        .fill(theme::surface())
        .rounding(Rounding::same(9.0))
        .stroke(Stroke::new(1.0_f32, theme::divider()))
        .inner_margin(Margin::symmetric(14.0, 12.0))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            for (index, field) in schema.iter().enumerate() {
                if index > 0 {
                    SettingsApp::divider(ui);
                }
                draw_field(ui, &mut cx.cfg.plugins, &id, field, lang, cx.changed);
            }
        });
}

/// One row of a plugin's settings card, chosen by the declared [`SettingKind`].
fn draw_field(
    ui: &mut egui::Ui,
    cfg: &mut PluginConfig,
    id: &str,
    field: &SettingField,
    lang: Language,
    changed: &mut bool,
) {
    let label = field.label.resolve(lang);
    match &field.kind {
        SettingKind::Text => {
            let mut text = read_text(cfg, id, field);
            SettingsApp::row_inline(ui, label, |ui| {
                let response = ui.add(
                    egui::TextEdit::singleline(&mut text)
                        .desired_width(220.0)
                        .font(egui::FontId::proportional(12.5)),
                );
                if response.changed() {
                    *changed |= write_value(cfg, id, &field.key, serde_json::json!(text));
                }
            });
        }
        SettingKind::Bool => {
            let mut on = read_bool(cfg, id, field);
            SettingsApp::row_inline(ui, label, |ui| {
                if ui.toggle(&mut on, "").changed() {
                    *changed |= write_value(cfg, id, &field.key, serde_json::json!(on));
                }
            });
        }
        SettingKind::Number { .. } => {
            let mut number = read_number(cfg, id, field);
            SettingsApp::row_inline(ui, label, |ui| {
                let mut drag = egui::DragValue::new(&mut number).speed(1.0);
                if let Some(range) = number_range(&field.kind) {
                    drag = drag.range(range);
                }
                if ui.add(drag).changed() {
                    let clamped = clamp_number(number, &field.kind);
                    number = clamped;
                    *changed |= write_value(cfg, id, &field.key, serde_json::json!(clamped));
                }
            });
        }
        SettingKind::Select { options } => {
            let mut selected = read_select(cfg, id, field);
            SettingsApp::row_inline(ui, label, |ui| {
                egui::ComboBox::from_id_salt(("plugin_setting", id, field.key.as_str()))
                    .selected_text(selected.clone())
                    .width(180.0)
                    .show_ui(ui, |ui| {
                        for option in options {
                            let picked = &selected == option;
                            if ui.selectable_label(picked, option).clicked() && !picked {
                                selected = option.clone();
                                *changed |=
                                    write_value(cfg, id, &field.key, serde_json::json!(selected));
                            }
                        }
                    });
            });
        }
    }
}

// -- host folder ---------------------------------------------------------

/// `path` with the home directory shortened to `~`, which keeps the folder row
/// one line long without hiding where the folder is.
fn shorten_home(path: &Path, home: Option<&Path>) -> String {
    if let Some(home) = home {
        if let Ok(rest) = path.strip_prefix(home) {
            if rest.as_os_str().is_empty() {
                return "~".to_owned();
            }
            return format!("~/{}", rest.display());
        }
    }
    path.display().to_string()
}

fn display_path(path: &Path) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    shorten_home(path, home.as_deref())
}

/// Makes sure the folder exists, then hands it to the desktop's file manager.
fn open_plugins_folder() -> Result<(), String> {
    let dir = user_plugins_dir().ok_or_else(|| "no home directory".to_owned())?;
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let target = venu_core::launch::validate_open_target(&dir.display().to_string())
        .map_err(str::to_owned)?;
    Command::new("xdg-open")
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;
    use venu_core::config::AppConfig;
    use venu_core::plugin::{LocalizedText, PluginId, PluginManifest, PluginMode, API_VERSION};

    use super::*;

    fn field(key: &str, kind: SettingKind, default: serde_json::Value) -> SettingField {
        SettingField {
            key: key.to_owned(),
            label: LocalizedText::plain(key),
            kind,
            default: Some(default),
        }
    }

    fn text_field() -> SettingField {
        field("city", SettingKind::Text, json!("Istanbul"))
    }

    fn bool_field() -> SettingField {
        field("alerts", SettingKind::Bool, json!(true))
    }

    fn number_field() -> SettingField {
        field(
            "days",
            SettingKind::Number {
                min: Some(1.0),
                max: Some(7.0),
            },
            json!(3),
        )
    }

    fn select_field() -> SettingField {
        field(
            "units",
            SettingKind::Select {
                options: vec!["metric".to_owned(), "imperial".to_owned()],
            },
            json!("metric"),
        )
    }

    fn manifest(name: &str) -> PluginManifest {
        PluginManifest {
            api_version: API_VERSION,
            id: PluginId::parse("weather").unwrap(),
            name: LocalizedText::plain(name),
            version: "1.2.3".to_owned(),
            description: None,
            icon: None,
            entry: "run.sh".to_owned(),
            mode: PluginMode::Poll,
            interval_secs: 60,
            timeout_ms: 3000,
            capabilities: Vec::new(),
            preferred_width: None,
            preferred_height: None,
            settings_schema: Vec::new(),
        }
    }

    fn saved(entries: &[(&str, serde_json::Value)]) -> PluginConfig {
        let mut cfg = PluginConfig::default();
        cfg.settings.insert(
            "weather".to_owned(),
            entries
                .iter()
                .map(|(key, value)| ((*key).to_owned(), value.clone()))
                .collect::<BTreeMap<_, _>>(),
        );
        cfg
    }

    #[test]
    fn a_setting_with_no_answer_reads_as_its_manifest_default() {
        let cfg = PluginConfig::default();
        assert_eq!(read_text(&cfg, "weather", &text_field()), "Istanbul");
        assert!(read_bool(&cfg, "weather", &bool_field()));
        assert_eq!(read_number(&cfg, "weather", &number_field()), 3.0);
        assert_eq!(read_select(&cfg, "weather", &select_field()), "metric");

        // Another plugin's answers must not leak into this one.
        let cfg = saved(&[("city", json!("Ankara"))]);
        assert_eq!(read_text(&cfg, "music", &text_field()), "Istanbul");
    }

    #[test]
    fn a_saved_answer_wins_over_the_default() {
        let cfg = saved(&[
            ("city", json!("Ankara")),
            ("alerts", json!(false)),
            ("days", json!(5)),
            ("units", json!("imperial")),
        ]);
        assert_eq!(read_text(&cfg, "weather", &text_field()), "Ankara");
        assert!(!read_bool(&cfg, "weather", &bool_field()));
        assert_eq!(read_number(&cfg, "weather", &number_field()), 5.0);
        assert_eq!(read_select(&cfg, "weather", &select_field()), "imperial");
    }

    /// A plugin that changed a setting's kind between versions leaves an
    /// answer of the old shape behind. Showing it would hand an editor the
    /// wrong type; the declared default is the safe read.
    #[test]
    fn an_answer_of_the_wrong_shape_falls_back_to_the_default() {
        let cfg = saved(&[
            ("city", json!(7)),
            ("alerts", json!("yes")),
            ("days", json!("three")),
            ("units", json!("kelvin")),
        ]);
        assert_eq!(read_text(&cfg, "weather", &text_field()), "Istanbul");
        assert!(read_bool(&cfg, "weather", &bool_field()));
        assert_eq!(read_number(&cfg, "weather", &number_field()), 3.0);
        assert_eq!(read_select(&cfg, "weather", &select_field()), "metric");
    }

    #[test]
    fn numbers_are_clamped_to_the_declared_range() {
        let cfg = saved(&[("days", json!(99.0))]);
        assert_eq!(read_number(&cfg, "weather", &number_field()), 7.0);
        let cfg = saved(&[("days", json!(-5.0))]);
        assert_eq!(read_number(&cfg, "weather", &number_field()), 1.0);

        // A default outside the range is clamped the same way.
        let out_of_range = field(
            "days",
            SettingKind::Number {
                min: Some(1.0),
                max: Some(7.0),
            },
            json!(99),
        );
        assert_eq!(
            read_number(&PluginConfig::default(), "weather", &out_of_range),
            7.0
        );

        // A manifest may declare an inverted range; that must not panic.
        let inverted = field(
            "days",
            SettingKind::Number {
                min: Some(10.0),
                max: Some(1.0),
            },
            json!(5),
        );
        assert_eq!(
            read_number(&PluginConfig::default(), "weather", &inverted),
            1.0
        );

        // One bound, no bound, and a missing default all read sanely.
        let floor_only = field(
            "days",
            SettingKind::Number {
                min: Some(2.0),
                max: None,
            },
            json!(0),
        );
        assert_eq!(
            read_number(&PluginConfig::default(), "weather", &floor_only),
            2.0
        );
        let unbounded = SettingField {
            default: None,
            ..field(
                "days",
                SettingKind::Number {
                    min: None,
                    max: None,
                },
                json!(0),
            )
        };
        assert_eq!(
            read_number(&PluginConfig::default(), "weather", &unbounded),
            0.0
        );
    }

    #[test]
    fn writing_a_value_reports_a_change_only_once() {
        let mut cfg = PluginConfig::default();
        assert!(write_value(&mut cfg, "weather", "city", json!("Ankara")));
        assert!(!write_value(&mut cfg, "weather", "city", json!("Ankara")));
        assert!(write_value(&mut cfg, "weather", "city", json!("Izmir")));
        assert_eq!(
            cfg.settings_for("weather").get("city"),
            Some(&json!("Izmir"))
        );

        // And the write is what the readers see.
        assert_eq!(read_text(&cfg, "weather", &text_field()), "Izmir");
    }

    #[test]
    fn resetting_drops_one_plugins_answers_and_keeps_the_others() {
        let mut cfg = PluginConfig::default();
        write_value(&mut cfg, "weather", "city", json!("Ankara"));
        write_value(&mut cfg, "music", "volume", json!(4));

        assert!(reset_settings(&mut cfg, "weather"));
        assert!(!cfg.settings.contains_key("weather"));
        assert_eq!(cfg.settings_for("music").get("volume"), Some(&json!(4)));
        assert_eq!(read_text(&cfg, "weather", &text_field()), "Istanbul");

        // Nothing left to reset the second time.
        assert!(!reset_settings(&mut cfg, "weather"));
    }

    #[test]
    fn enabling_and_disabling_keeps_disabled_ids_a_set() {
        let mut cfg = PluginConfig::default();
        assert!(set_plugin_enabled(&mut cfg, "weather", false));
        assert_eq!(cfg.disabled_ids, vec!["weather".to_owned()]);
        assert!(!cfg.enabled_for("weather"));

        assert!(!set_plugin_enabled(&mut cfg, "weather", false));
        assert_eq!(cfg.disabled_ids.len(), 1, "no duplicate entries");

        assert!(set_plugin_enabled(&mut cfg, "weather", true));
        assert!(cfg.disabled_ids.is_empty());
        assert!(cfg.enabled_for("weather"));
        assert!(!set_plugin_enabled(&mut cfg, "weather", true));
    }

    #[test]
    fn list_rows_carry_the_localized_name_mode_and_interval() {
        let record = PluginRecord::new(manifest("Weather"), "/plugins/weather");
        let rows = row_data(std::slice::from_ref(&record), Language::En);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "weather");
        assert_eq!(rows[0].name, "Weather");
        assert_eq!(rows[0].version, "1.2.3");
        assert_eq!(rows[0].chip, "poll \u{00B7} 60s");
        assert!(rows[0].enabled);

        let mut localized = manifest("Weather");
        localized.name = LocalizedText::Map {
            en: "Weather".to_owned(),
            tr: Some("Hava durumu".to_owned()),
        };
        let record = PluginRecord::new(localized, "/plugins/weather");
        let rows = row_data(std::slice::from_ref(&record), Language::Tr);
        assert_eq!(rows[0].name, "Hava durumu");
    }

    #[test]
    fn the_home_directory_is_shortened_to_a_tilde() {
        let home = Path::new("/home/efe");
        assert_eq!(
            shorten_home(Path::new("/home/efe/.config/venu/plugins"), Some(home)),
            "~/.config/venu/plugins"
        );
        assert_eq!(shorten_home(Path::new("/home/efe"), Some(home)), "~");
        // Not a prefix on a component boundary, so it stays absolute.
        assert_eq!(
            shorten_home(Path::new("/home/efe2/plugins"), Some(home)),
            "/home/efe2/plugins"
        );
        assert_eq!(
            shorten_home(Path::new("/usr/share/venu/plugins"), Some(home)),
            "/usr/share/venu/plugins"
        );
        assert_eq!(
            shorten_home(Path::new("/usr/share/venu/plugins"), None),
            "/usr/share/venu/plugins"
        );
    }

    /// The rail entry, its blurb and the page's own strings must be the same
    /// table: a page whose sidebar says one thing and whose body says another
    /// is worse than a missing translation.
    #[test]
    fn the_rail_entry_is_the_translation_table() {
        let page = crate::gui::PAGES
            .iter()
            .find(|page| page.title == "Plugins")
            .expect("the rail must carry a Plugins page");
        let en = PluginSettingsStrings::for_lang(Language::En);
        let tr = PluginSettingsStrings::for_lang(Language::Tr);

        assert_eq!(page.title, en.page_title);
        assert_eq!(page.title_tr, tr.page_title);
        assert_eq!(page.blurb, en.blurb);
        assert_eq!(page.blurb_tr, tr.blurb);
        assert_eq!(page.group, crate::gui::Group::App);

        assert_eq!(page.tabs.len(), 1, "one tab: no tab bar on this page");
        assert_eq!(page.tabs[0].title, en.page_title);
        assert_eq!(page.tabs[0].title_tr, tr.page_title);
    }

    #[test]
    fn the_page_is_found_by_either_language_in_search() {
        for query in ["plugins", "eklenti", "plugin folder", "eklenti motoru"] {
            let hits = crate::gui::search(query);
            assert!(
                hits.iter()
                    .any(|(page, _)| crate::gui::PAGES[*page].title == "Plugins"),
                "{query:?} should find the Plugins page"
            );
        }
    }

    /// The page has to draw in both states — empty, and with a plugin whose
    /// schema uses every setting kind — without panicking. A layout that
    /// divides by an empty rect or an editor handed the wrong JSON type only
    /// shows up when the widgets are actually laid out.
    #[test]
    fn the_page_draws_with_no_plugins_and_with_every_setting_kind() {
        fn draw(cache: &mut PluginCache) {
            let ctx = egui::Context::default();
            let mut cfg = AppConfig::default();
            let mut changed = false;
            let mut temp_text = String::new();
            let mut preview = crate::gui::wallpaper::PreviewCache::new();
            let mut recording = None;

            for _ in 0..2 {
                let _ = ctx.run(egui::RawInput::default(), |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let mut cx = PageCtx {
                            cfg: &mut cfg,
                            changed: &mut changed,
                            temp_text: &mut temp_text,
                            preview: &mut preview,
                            recording_hotkey: &mut recording,
                            plugins: cache,
                        };
                        SettingsApp::page_plugins(ui, &mut cx);
                    });
                });
            }
        }

        // Empty: the empty state, its hint and the CLI line.
        let mut empty = PluginCache::new();
        empty.scanned_at = Some(Instant::now());
        draw(&mut empty);

        // One plugin, one field of every kind, selected so its card renders.
        let mut with_schema = manifest("Weather");
        with_schema.settings_schema =
            vec![text_field(), bool_field(), number_field(), select_field()];
        let mut cache = PluginCache::new();
        cache.scanned_at = Some(Instant::now());
        cache.records = vec![PluginRecord::new(with_schema, "/plugins/weather")];
        cache.selected = Some("weather".to_owned());
        draw(&mut cache);
    }
}
