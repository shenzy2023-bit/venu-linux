//! Panel-specific drawing routines for the expanded notch slides and
//! floating context menu.
//!
//! A child module of `paint`, so it draws with the painter's own primitives
//! and caches without making them public.

use std::path::Path;
use std::sync::Arc;

use crate::config::AppConfig;
use crate::font_families::GEIST_MONO;
use crate::i18n::NotchStrings;
use crate::notch::audio;
use crate::notch::geom;
use crate::notch::layout::{self, Rect, ShelfRow};
use crate::notch::menu::{self as menu_model, MenuRow, MenuView};
use crate::notch::shelf::{self, Icon, ShelfEntry};
use crate::notch::state::NotchState;
use crate::notch::theme::{self, Rgba};
use crate::platform::{FontWeight, MediaSnapshot, Renderer2D, TextAlign, TextStyle};

use super::paint::{
    rounded_rect_path, CentredText, Motion, PaintInputs, Painter, SwitchSpec, TextBlock,
    TimelineSpec, WaveSpec,
};

/// Bars in the painted wave: the layout's count, so the meter's stored levels
/// (and `NotchState::wave`) line up one to one with the bars drawn.
pub const WAVE_BARS: usize = layout::WAVE_BARS;

/// A warm red for destructive menu items.
const DANGER: Rgba = [0.96, 0.40, 0.38, 1.0];

/// Segoe MDL2 Assets / Fluent Icons glyphs used by panels.
const GLYPH_PASTE: &str = "\u{E77F}";
const GLYPH_PIN: &str = "\u{E718}";
const GLYPH_FOLDER: &str = "\u{E838}";
const GLYPH_FILE: &str = "\u{E8A5}";

/// The Settings window's colours, for the right-click menu, so the two read
/// as one app regardless of the notch theme.
struct MenuColors {
    background: Rgba,
    divider: Rgba,
    track_off: Rgba,
    text_primary: Rgba,
    text_secondary: Rgba,
    text_tertiary: Rgba,
}

impl MenuColors {
    fn new(accent: Rgba) -> Self {
        let rgb = |r: u8, g: u8, b: u8| [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0];
        let base = rgb(16, 16, 22);
        let mix = |i: usize| base[i] + (accent[i].clamp(0.0, 1.0) - base[i]) * 0.09;
        Self {
            background: [mix(0), mix(1), mix(2), 0.97],
            divider: [1.0, 1.0, 1.0, 0.09],
            track_off: [1.0, 1.0, 1.0, 0.14],
            text_primary: rgb(244, 244, 247),
            text_secondary: rgb(178, 178, 190),
            text_tertiary: rgb(128, 128, 142),
        }
    }
}

/// Which shelf entry sits under `(x, y)` inside `body`, if any.
pub fn shelf_entry_at(body: Rect, x: f32, y: f32) -> Option<ShelfEntry> {
    let snap = shelf::snapshot();
    let grid = layout::shelf_layout(body, snap.pinned.len(), snap.recent.len());
    let tile = grid.tiles.iter().find(|tile| tile.rect.contains(x, y))?;
    let list = match tile.row {
        ShelfRow::Pinned => &snap.pinned,
        ShelfRow::Recent => &snap.recent,
    };
    list.get(tile.index).cloned()
}

/// Format playback seconds as `m:ss` or `h:mm:ss`.
pub fn clock_text(secs: f64) -> String {
    let total = secs.max(0.0) as u64;
    let (h, m, s) = (total / 3600, (total / 60) % 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

fn one_line_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Painter {
    /// Round chip button used for `+` on the Status slide.
    pub(super) fn chip_button(
        &self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        (cx, cy, radius): (f32, f32, f32),
        glyph: &str,
        accent: bool,
        alpha: f32,
    ) {
        let chip = radius + 4.0;
        if accent {
            self.dot(r, cx, cy, chip, theme::fade(cfg.notch.accent, alpha * 0.22));
            self.glyph(r, glyph, 12.0, cx, cy, theme::fade(cfg.notch.accent, alpha));
        } else {
            self.dot(r, cx, cy, chip, theme::fade(self.pal.well, alpha * 1.3));
            self.glyph(
                r,
                glyph,
                12.0,
                cx,
                cy,
                theme::fade(self.pal.text_mid, alpha),
            );
        }
    }

    /// Hover highlight and click ripple over interactive targets, clipped to
    /// the target's own rounded rectangle.
    pub(super) fn paint_feedback(
        &self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        state: &NotchState,
        alpha: f32,
    ) {
        if let Some(target) = state.hot_shown {
            let a = state.hot_amount.value.clamp(0.0, 1.0) * alpha;
            if a > 0.004 {
                self.fill_rrect(
                    r,
                    target.rect,
                    target.radius,
                    theme::fade(self.pal.text_hi, a * 0.075),
                );
            }
        }

        let Some(press) = state.press else {
            return;
        };
        let p = press.progress();
        let ease = 1.0 - (1.0 - p).powi(3);
        let fade = (1.0 - p).powi(2) * alpha;
        let rect = press.target.rect;

        // Brief accent wash over the whole target.
        self.fill_rrect(
            r,
            rect,
            press.target.radius,
            theme::fade(cfg.notch.accent, fade * 0.16),
        );

        // Expanding ripple from the click point, clipped to the target's shape.
        let dx = (press.x - rect.left).max(rect.right - press.x);
        let dy = (press.y - rect.top).max(rect.bottom - press.y);
        let reach = (dx * dx + dy * dy).sqrt();
        let clip_cmds = rounded_rect_path(rect, press.target.radius);
        r.push_clip_path(&clip_cmds);
        self.dot(
            r,
            press.x,
            press.y,
            (reach * ease).max(2.0),
            theme::fade(cfg.notch.accent, fade * 0.28),
        );
        r.pop_clip_path();
    }

    /// Floating right-click context menu card, rows, icons, separators,
    /// hover/selection highlight, and toggle switches.
    pub(super) fn paint_menu(&mut self, r: &mut dyn Renderer2D, cfg: &AppConfig, menu: &MenuView) {
        let a = menu.alpha();
        if a <= 0.004 {
            return;
        }
        let open = menu.open.value.clamp(0.0, 1.0);
        let lift = -8.0 * (1.0 - open);
        let card = Rect::new(
            menu.rect.left,
            menu.rect.top + lift,
            menu.rect.right,
            menu.rect.bottom + lift,
        );
        let radius = menu_model::RADIUS;
        let colors = MenuColors::new(cfg.notch.accent);

        // Soft multi-plate shadow under the card.
        let depth = self.pal.shadow_strength.max(0.6);
        for i in 0..4 {
            let grow = 2.0 + i as f32 * 3.0;
            let plate = Rect::new(
                card.left - grow,
                card.top - grow * 0.4,
                card.right + grow,
                card.bottom + grow * 1.4,
            );
            let fall = 0.075 * (1.0 - i as f32 / 4.0) * depth;
            self.fill_rrect(r, plate, radius + grow, [0.0, 0.0, 0.0, fall * a]);
        }

        // Card surface and crisp 1px hairline border.
        self.fill_rrect(r, card, radius, theme::fade(colors.background, a));
        let edge = Rect::new(
            card.left + 0.5,
            card.top + 0.5,
            card.right - 0.5,
            card.bottom - 0.5,
        );
        self.stroke_rrect(r, edge, radius - 0.5, 1.0, theme::fade(colors.divider, a));

        // Sliding hover/press highlight under the rows.
        let hl_alpha = menu.hl_alpha.value.clamp(0.0, 1.0) * a;
        let lit = menu.pressed.or(menu.hot);
        let lit_danger = lit.is_some_and(|slot| {
            matches!(
                menu.rows.get(slot.row),
                Some(MenuRow::Item { danger: true, .. })
            )
        });
        if hl_alpha > 0.004 {
            let tone = if lit_danger { DANGER } else { cfg.notch.accent };
            let strength = if menu.pressed.is_some() { 0.36 } else { 0.22 };
            let hl = menu.highlight();
            self.fill_rrect(
                r,
                Rect::new(hl.left, hl.top + lift, hl.right, hl.bottom + lift),
                8.0,
                theme::fade(tone, hl_alpha * strength),
            );
        }

        let family = &cfg.notch.font_family;
        let left = card.left + menu_model::PAD;
        let right = card.right - menu_model::PAD;
        let mut y = card.top + menu_model::PAD;

        for (index, row) in menu.rows.iter().enumerate() {
            let lit_here = lit.is_some_and(|slot| slot.row == index);
            match row {
                MenuRow::Separator => {
                    let ry = (y + menu_model::SEP_H * 0.5).round();
                    self.fill_rrect(
                        r,
                        Rect::new(left + 8.0, ry - 0.5, right - 8.0, ry + 0.5),
                        0.5,
                        theme::fade(colors.divider, a),
                    );
                    y += menu_model::SEP_H;
                }
                MenuRow::Item {
                    label,
                    glyph,
                    toggle,
                    danger,
                    ..
                } => {
                    let cy = y + menu_model::ROW_H * 0.5;
                    let tone = if *danger && lit_here {
                        DANGER
                    } else if lit_here {
                        cfg.notch.accent
                    } else {
                        colors.text_secondary
                    };
                    self.glyph(r, glyph, 12.0, left + 16.0, cy, theme::fade(tone, a));

                    let text_tone = if *danger && lit_here {
                        DANGER
                    } else {
                        colors.text_primary
                    };
                    let (mut style, sz) =
                        self.measure_text(r, family, label, 12.5, FontWeight::Medium);
                    style.ellipsis = true;
                    let text_right = if toggle.is_some() {
                        right - 40.0
                    } else {
                        right - 8.0
                    };
                    self.draw_text_styled(
                        r,
                        label,
                        &style,
                        Rect::new(
                            left + 34.0,
                            cy - sz.height * 0.5,
                            text_right,
                            cy + sz.height * 0.5 + 4.0,
                        ),
                        theme::fade(text_tone, a),
                    );

                    if let Some(on) = toggle {
                        self.menu_switch(
                            r,
                            cfg,
                            &colors,
                            SwitchSpec {
                                right: right - 10.0,
                                cy,
                                on: *on,
                                alpha: a,
                            },
                        );
                    }
                    y += menu_model::ROW_H;
                }
                MenuRow::Pair(first, second) => {
                    let cy = y + menu_model::ROW_H * 0.5;
                    let mid = (left + right) * 0.5;
                    self.fill_rrect(
                        r,
                        Rect::new(mid - 0.5, cy - 8.0, mid + 0.5, cy + 8.0),
                        0.5,
                        theme::fade(colors.divider, a),
                    );
                    for (half, item) in [(0u8, first), (1u8, second)] {
                        let hot = lit.is_some_and(|s| s.row == index && s.half == half);
                        let tone = if hot {
                            cfg.notch.accent
                        } else {
                            colors.text_secondary
                        };
                        let (from, to) = if half == 0 { (left, mid) } else { (mid, right) };
                        let centre = (from + to) * 0.5;
                        let (style, sz) =
                            self.measure_text(r, family, item.label, 12.5, FontWeight::Medium);
                        let group = sz.width + 20.0;
                        let start = centre - group * 0.5;
                        // Arrows point outward: ‹ Previous | Next ›.
                        let (glyph_x, text_x) = if half == 0 {
                            (start + 6.0, start + 20.0)
                        } else {
                            (start + sz.width + 14.0, start)
                        };
                        self.glyph(r, item.glyph, 11.0, glyph_x, cy, theme::fade(tone, a));
                        self.draw_text_styled(
                            r,
                            item.label,
                            &style,
                            Rect::new(
                                text_x,
                                cy - sz.height * 0.5,
                                text_x + sz.width + 4.0,
                                cy + sz.height * 0.5 + 4.0,
                            ),
                            theme::fade(colors.text_primary, a),
                        );
                    }
                    y += menu_model::ROW_H;
                }
            }
        }
    }

    /// Small on/off switch ending at `right`, centred on `cy`.
    fn menu_switch(
        &self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        colors: &MenuColors,
        spec: SwitchSpec,
    ) {
        let SwitchSpec {
            right,
            cy,
            on,
            alpha: a,
        } = spec;
        let (w, h) = (26.0, 15.0);
        let track = Rect::new(right - w, cy - h * 0.5, right, cy + h * 0.5);
        if on {
            self.fill_rrect(r, track, h * 0.5, theme::fade(cfg.notch.accent, a));
            self.dot(r, right - h * 0.5, cy, h * 0.5 - 2.0, [1.0, 1.0, 1.0, a]);
        } else {
            self.fill_rrect(r, track, h * 0.5, theme::fade(colors.track_off, a));
            self.dot(
                r,
                right - w + h * 0.5,
                cy,
                h * 0.5 - 2.0,
                theme::fade(colors.text_tertiary, a),
            );
        }
    }

    /// Animated 4-bar equalizer wave.
    pub(super) fn wave(&self, r: &mut dyn Renderer2D, spec: WaveSpec<'_>) {
        let WaveSpec {
            cx,
            cy,
            max_h,
            bar_w,
            levels,
            color,
        } = spec;
        let gap = bar_w;
        let span = WAVE_BARS as f32 * bar_w + (WAVE_BARS - 1) as f32 * gap;
        let start_x = cx - span * 0.5;
        for (i, &lvl) in levels.iter().enumerate() {
            let half = (max_h * lvl.clamp(0.1, 1.0) * 0.5).max(bar_w * 0.5);
            let x = start_x + i as f32 * (bar_w + gap);
            let bar = Rect::new(x, cy - half, x + bar_w, cy + half);
            self.fill_rrect(r, bar, bar_w * 0.5, color);
        }
    }

    /// Bar heights for [`Painter::wave`]: the meter's levels while something
    /// is playing, a resting row otherwise.
    ///
    /// The levels come from `state.wave`, which the window writes on its tick
    /// from the real output loudness — there is no synthetic animation left
    /// here. A playing track whose meter has not lifted a bar above rest yet
    /// draws the resting row and asks for no frames, so `media.live_wave` off
    /// (or no meter at all) costs nothing.
    pub(super) fn wave_levels(&self, state: &NotchState, playing: bool) -> [f32; WAVE_BARS] {
        if !playing || state.wave.iter().all(|&bar| bar <= audio::REST + 0.005) {
            return [audio::REST; WAVE_BARS];
        }
        self.report(Motion::Continuous);
        state.wave
    }

    /// Expanded Now Playing slide: album art thumbnail, track title, artist,
    /// album, seek bar timeline with elapsed/duration timestamps, and
    /// play/pause/prev/next controls.
    pub(super) fn paint_now_playing(
        &mut self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        state: &NotchState,
        inputs: &PaintInputs<'_>,
        body: Rect,
        alpha: f32,
    ) {
        let s = NotchStrings::for_lang(cfg.language);
        let family = &cfg.notch.font_family;
        let default_media = MediaSnapshot::default();
        let now = inputs.media.unwrap_or(&default_media);

        if !now.has_session {
            let cx = (body.left + body.right) * 0.5;
            let cy = (body.top + body.bottom) * 0.5;
            self.wave(
                r,
                WaveSpec {
                    cx,
                    cy: cy - 18.0,
                    max_h: 18.0,
                    bar_w: 4.0,
                    levels: &[audio::REST; WAVE_BARS],
                    color: theme::fade(self.pal.text_lo, alpha * 0.8),
                },
            );
            self.centred_label(
                r,
                CentredText {
                    family,
                    text: s.media_empty_title,
                    size: theme::SIZE_LABEL,
                    weight: FontWeight::ExtraBold,
                    tracking: 0.0,
                    area: body,
                    y: cy + 2.0,
                    color: theme::fade(self.pal.text_lo, alpha),
                },
            );
            self.centred_label(
                r,
                CentredText {
                    family,
                    text: s.media_empty_hint,
                    size: 11.5,
                    weight: FontWeight::Medium,
                    tracking: 0.0,
                    area: body,
                    y: cy + 20.0,
                    color: theme::fade(self.pal.text_lo, alpha * 0.8),
                },
            );
            return;
        }

        let stacked = body.bottom - body.top >= geom::MEDIA_STACKED_MIN_H;
        let aspect = if stacked {
            self.media_art_aspect(inputs)
        } else {
            1.0
        };
        let art = geom::media_art(body, aspect);
        let radius = if stacked { 12.0 } else { 9.0 };

        // Soft accent halo behind the album art when stacked.
        if stacked {
            for (grow, a) in [(10.0, 0.05), (5.0, 0.08)] {
                self.fill_rrect(
                    r,
                    Rect::new(
                        art.left - grow,
                        art.top - grow * 0.6,
                        art.right + grow,
                        art.bottom + grow,
                    ),
                    radius + grow,
                    theme::fade(cfg.notch.accent, alpha * a),
                );
            }
        }

        let drawn = self.fill_media_art(r, inputs, art, radius, alpha);
        if !drawn {
            self.fill_rrect(r, art, radius, theme::fade(self.pal.well, alpha * 2.0));
            let side = (art.right - art.left).min(art.bottom - art.top);
            let levels = self.wave_levels(state, now.is_playing);
            self.wave(
                r,
                WaveSpec {
                    cx: (art.left + art.right) * 0.5,
                    cy: (art.top + art.bottom) * 0.5,
                    max_h: side * 0.36,
                    bar_w: (side * 0.07).max(3.0),
                    levels: &levels,
                    color: theme::fade(cfg.notch.accent, alpha * 0.9),
                },
            );
        }

        let title = if now.title.trim().is_empty() {
            s.media_unknown_title
        } else {
            now.title.trim()
        };
        let mut byline = now.artist.trim().to_owned();
        if !now.album.trim().is_empty() && now.album.trim() != title {
            if !byline.is_empty() {
                byline.push_str("  \u{00B7}  ");
            }
            byline.push_str(now.album.trim());
        }

        let column = geom::media_text_column(body);
        // The same rect the window hit-tests: the painter draws the track and
        // the timestamps across this span, so a click maps onto the line.
        let timeline = geom::media_timeline(body);
        let timeline_hot = state
            .hot
            .is_some_and(|target| target.hit == layout::Hit::MediaSeek);
        let timeline_spec = TimelineSpec {
            left: timeline.left,
            right: timeline.right,
            cy: (timeline.top + timeline.bottom) * 0.5,
            alpha,
        };

        if stacked {
            let mut y = art.bottom + 12.0;
            y += self.centred_label(
                r,
                CentredText {
                    family,
                    text: title,
                    size: 15.0,
                    weight: FontWeight::SemiBold,
                    tracking: 0.0,
                    area: column,
                    y,
                    color: theme::fade(self.pal.text_hi, alpha),
                },
            );
            if !byline.is_empty() {
                y += 2.0;
                self.centred_label(
                    r,
                    CentredText {
                        family,
                        text: &byline,
                        size: 12.0,
                        weight: FontWeight::Medium,
                        tracking: 0.0,
                        area: column,
                        y,
                        color: theme::fade(self.pal.text_mid, alpha),
                    },
                );
            }
            self.paint_timeline(r, cfg, now, timeline_spec, timeline_hot);
        } else {
            let mut y = column.top + 2.0;
            y += self.label(
                r,
                TextBlock {
                    family,
                    text: title,
                    size: 15.0,
                    weight: FontWeight::SemiBold,
                    tracking: 0.0,
                    max_w: column.right - column.left,
                    x: column.left,
                    y,
                    color: theme::fade(self.pal.text_hi, alpha),
                },
            );
            if !byline.is_empty() {
                self.label(
                    r,
                    TextBlock {
                        family,
                        text: &byline,
                        size: 12.0,
                        weight: FontWeight::Medium,
                        tracking: 0.0,
                        max_w: column.right - column.left,
                        x: column.left,
                        y: y + 2.0,
                        color: theme::fade(self.pal.text_mid, alpha),
                    },
                );
            }
            self.paint_timeline(r, cfg, now, timeline_spec, timeline_hot);
        }

        self.paint_media_controls(r, cfg, body, now.is_playing, alpha);
    }

    fn media_art_aspect(&self, inputs: &PaintInputs<'_>) -> f32 {
        let (w, h) = if let Some((_, data)) = inputs.media_art {
            (data.width, data.height)
        } else if let Some(cached) = &self.media_art {
            (cached.width, cached.height)
        } else {
            return 1.0;
        };
        if w == 0 || h == 0 {
            return 1.0;
        }
        if (w as f32 / h as f32) > 1.2 {
            16.0 / 9.0
        } else {
            1.0
        }
    }

    /// Elapsed time, thin progress track with accent fill + thumb, total time.
    fn paint_timeline(
        &self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        now: &MediaSnapshot,
        spec: TimelineSpec,
        hovered: bool,
    ) {
        let TimelineSpec {
            left,
            right,
            cy,
            alpha,
        } = spec;
        if now.duration_secs == 0 || right - left < 80.0 {
            return;
        }
        let duration = now.duration_secs as f64;
        let position = (now.position_secs.min(now.duration_secs)) as f64;
        let elapsed = clock_text(position);
        let total = clock_text(duration);
        let size = 10.0;

        let (elapsed_style, elapsed_sz) =
            self.measure_text(r, GEIST_MONO, &elapsed, size, FontWeight::Medium);
        let (total_style, total_sz) =
            self.measure_text(r, GEIST_MONO, &total, size, FontWeight::Medium);
        let dim = theme::fade(self.pal.text_lo, alpha);

        self.draw_text_styled(
            r,
            &elapsed,
            &elapsed_style,
            Rect::new(
                left,
                cy - elapsed_sz.height * 0.5,
                left + elapsed_sz.width + 4.0,
                cy + elapsed_sz.height * 0.5 + 2.0,
            ),
            dim,
        );
        self.draw_text_styled(
            r,
            &total,
            &total_style,
            Rect::new(
                right - total_sz.width,
                cy - total_sz.height * 0.5,
                right + 4.0,
                cy + total_sz.height * 0.5 + 2.0,
            ),
            dim,
        );

        let track_left = left + elapsed_sz.width + 10.0;
        let track_right = right - total_sz.width - 10.0;
        if track_right - track_left < 20.0 {
            return;
        }
        // The visible line stays thin; hovering thickens it so the narrow
        // strip reads as a control instead of decoration.
        let half = if hovered { 2.25 } else { 1.5 };
        let track = Rect::new(track_left, cy - half, track_right, cy + half);
        self.fill_rrect(r, track, half, theme::fade(self.pal.well, alpha * 2.2));
        let fraction = (position / duration).clamp(0.0, 1.0) as f32;
        let filled_right = track_left + (track_right - track_left) * fraction;
        if filled_right > track_left + 1.0 {
            self.fill_rrect(
                r,
                Rect::new(track.left, track.top, filled_right, track.bottom),
                half,
                theme::fade(cfg.notch.accent, alpha),
            );
            self.dot(
                r,
                filled_right,
                cy,
                if hovered { 4.5 } else { 3.5 },
                theme::fade(self.pal.text_hi, alpha),
            );
        }
    }

    /// One line centred across `area`, top at `y`. Returns its height.
    fn centred_label(&self, r: &mut dyn Renderer2D, spec: CentredText<'_>) -> f32 {
        let CentredText {
            family,
            text,
            size,
            weight,
            tracking,
            area,
            y,
            color,
        } = spec;
        let style = TextStyle {
            family: Some(family.to_string()),
            size,
            weight,
            ellipsis: true,
            align: TextAlign::Center,
            tracking,
            ..Default::default()
        };
        let width = (area.right - area.left).max(10.0);
        let measured = r.measure_text(text, &style, width);
        let rect = Rect::new(area.left, y, area.right, y + size * 2.4);
        self.draw_text_styled(r, text, &style, rect, color);
        measured.height
    }

    /// Expanded Shelf slide: pinned & recent folder grid tiles, uploaded icon
    /// bitmaps or clean vector fallback glyphs, labels, overflow badge, and
    /// empty state.
    pub(super) fn paint_shelf(
        &mut self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        body: Rect,
        alpha: f32,
    ) {
        let s = NotchStrings::for_lang(cfg.language);
        let family = &cfg.notch.font_family;
        let snap = shelf::snapshot();

        if snap.pinned.is_empty() && snap.recent.is_empty() {
            let cy = (body.top + body.bottom) * 0.5;
            self.glyph(
                r,
                GLYPH_PIN,
                20.0,
                (body.left + body.right) * 0.5,
                cy - 26.0,
                theme::fade(self.pal.text_lo, alpha),
            );
            self.centred_label(
                r,
                CentredText {
                    family,
                    text: s.shelf_empty_title,
                    size: 13.0,
                    weight: FontWeight::SemiBold,
                    tracking: 0.0,
                    area: body,
                    y: cy - 6.0,
                    color: theme::fade(self.pal.text_hi, alpha),
                },
            );
            self.centred_label(
                r,
                CentredText {
                    family,
                    text: s.shelf_empty_hint,
                    size: 11.0,
                    weight: FontWeight::Medium,
                    tracking: 0.0,
                    area: body,
                    y: cy + 14.0,
                    color: theme::fade(self.pal.text_lo, alpha),
                },
            );
            return;
        }

        let grid = layout::shelf_layout(body, snap.pinned.len(), snap.recent.len());
        for &(row, x, y) in &grid.headings {
            let heading = match row {
                ShelfRow::Pinned => s.shelf_pinned_heading.to_owned(),
                ShelfRow::Recent => s.shelf_newest_in(&snap.folder_name.to_uppercase()),
            };
            self.label(
                r,
                TextBlock {
                    family,
                    text: &heading,
                    size: theme::SIZE_LABEL - 1.0,
                    weight: FontWeight::ExtraBold,
                    tracking: theme::TRACK_LABEL,
                    max_w: body.right - x - 60.0,
                    x,
                    y,
                    color: theme::fade(self.pal.text_lo, alpha),
                },
            );
            if row == ShelfRow::Pinned && grid.pinned_overflow > 0 {
                self.label(
                    r,
                    TextBlock {
                        family,
                        text: &format!("+{} MORE IN SETTINGS", grid.pinned_overflow),
                        size: theme::SIZE_LABEL - 1.5,
                        weight: FontWeight::Bold,
                        tracking: theme::TRACK_LABEL,
                        max_w: 160.0,
                        x: body.right - 150.0,
                        y,
                        color: theme::fade(self.pal.text_lo, alpha * 0.8),
                    },
                );
            }
        }

        for tile in &grid.tiles {
            let list = match tile.row {
                ShelfRow::Pinned => &snap.pinned,
                ShelfRow::Recent => &snap.recent,
            };
            let Some(entry) = list.get(tile.index) else {
                continue;
            };
            let shown = if entry.exists { alpha } else { alpha * 0.4 };
            let tile_rect = tile.rect;
            self.fill_rrect(r, tile_rect, 10.0, theme::fade(self.pal.well, shown * 1.2));

            let cx = (tile_rect.left + tile_rect.right) * 0.5;
            let icon_rect = Rect::new(
                cx - 16.0,
                tile_rect.top + 6.0,
                cx + 16.0,
                tile_rect.top + 38.0,
            );
            let drawn = snap.icons.get(&entry.path).is_some_and(|icon_px| {
                self.draw_shelf_icon(r, &entry.path, icon_px, icon_rect, shown)
            });
            if !drawn {
                self.fill_rrect(r, icon_rect, 7.0, theme::fade(self.pal.well, shown * 2.5));
                let is_folder = Path::new(&entry.path).extension().is_none();
                let glyph = if is_folder { GLYPH_FOLDER } else { GLYPH_FILE };
                self.glyph(
                    r,
                    glyph,
                    15.0,
                    cx,
                    (icon_rect.top + icon_rect.bottom) * 0.5,
                    theme::fade(self.pal.text_mid, shown),
                );
            }

            self.centred_label(
                r,
                CentredText {
                    family,
                    text: &entry.name,
                    size: 9.5,
                    weight: FontWeight::Medium,
                    tracking: 0.0,
                    area: Rect::new(
                        tile_rect.left + 3.0,
                        tile_rect.top,
                        tile_rect.right - 3.0,
                        tile_rect.bottom,
                    ),
                    y: tile_rect.top + 41.0,
                    color: theme::fade(self.pal.text_mid, shown),
                },
            );
        }
    }

    fn draw_shelf_icon(
        &mut self,
        r: &mut dyn Renderer2D,
        path: &str,
        icon: &Arc<Icon>,
        dst: Rect,
        alpha: f32,
    ) -> bool {
        if icon.width == 0 || icon.height == 0 {
            return false;
        }
        let id = self.icons.get_or_upload(r, path, icon);
        let (w, h) = (icon.width as f32, icon.height as f32);
        let scale = ((dst.right - dst.left) / w).min((dst.bottom - dst.top) / h);
        let (dw, dh) = (w * scale, h * scale);
        let cx = (dst.left + dst.right) * 0.5;
        let cy = (dst.top + dst.bottom) * 0.5;
        let fit = Rect::new(cx - dw * 0.5, cy - dh * 0.5, cx + dw * 0.5, cy + dh * 0.5);
        r.draw_image(id, fit, 6.0, alpha);
        true
    }

    /// Expanded Clipboard slide: two-column history list, index badges, text
    /// preview, clear button, and empty/disabled states.
    pub(super) fn paint_clipboard(
        &mut self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        inputs: &PaintInputs<'_>,
        body: Rect,
        alpha: f32,
    ) {
        let s = NotchStrings::for_lang(cfg.language);
        let family = &cfg.notch.font_family;
        let cy = (body.top + body.bottom) * 0.5;

        if !cfg.notch.clipboard.enabled {
            self.glyph(
                r,
                GLYPH_PASTE,
                20.0,
                (body.left + body.right) * 0.5,
                cy - 26.0,
                theme::fade(self.pal.text_lo, alpha),
            );
            self.centred_label(
                r,
                CentredText {
                    family,
                    text: s.clip_off_title,
                    size: 13.0,
                    weight: FontWeight::SemiBold,
                    tracking: 0.0,
                    area: body,
                    y: cy - 6.0,
                    color: theme::fade(self.pal.text_hi, alpha),
                },
            );
            self.centred_label(
                r,
                CentredText {
                    family,
                    text: s.clip_off_hint,
                    size: 11.0,
                    weight: FontWeight::Medium,
                    tracking: 0.0,
                    area: body,
                    y: cy + 14.0,
                    color: theme::fade(self.pal.text_lo, alpha),
                },
            );
            return;
        }

        let fallback_slice: Vec<String>;
        let items: &[String] = if !inputs.clipboard_history.is_empty() {
            inputs.clipboard_history
        } else if let Some(latest) = inputs.clipboard_latest {
            fallback_slice = vec![latest.to_string()];
            &fallback_slice
        } else {
            &[]
        };

        self.label(
            r,
            TextBlock {
                family,
                text: &format!("{}  \u{00B7}  {}", s.clip_heading_prefix, items.len()),
                size: theme::SIZE_LABEL - 1.0,
                weight: FontWeight::ExtraBold,
                tracking: theme::TRACK_LABEL,
                max_w: body.right - body.left - 70.0,
                x: body.left,
                y: body.top,
                color: theme::fade(self.pal.text_lo, alpha),
            },
        );

        if items.is_empty() {
            self.centred_label(
                r,
                CentredText {
                    family,
                    text: s.clip_empty_hint,
                    size: 12.0,
                    weight: FontWeight::Medium,
                    tracking: 0.0,
                    area: body,
                    y: cy - 4.0,
                    color: theme::fade(self.pal.text_lo, alpha),
                },
            );
            return;
        }

        let clear = layout::clipboard_clear_button(body);
        self.label(
            r,
            TextBlock {
                family,
                text: s.clip_clear,
                size: theme::SIZE_LABEL - 1.0,
                weight: FontWeight::Bold,
                tracking: theme::TRACK_LABEL,
                max_w: clear.right - clear.left,
                x: clear.left + 8.0,
                y: body.top,
                color: theme::fade(cfg.notch.accent, alpha),
            },
        );

        let rows = layout::clipboard_rows(body, items.len());
        for (idx, (row, text)) in rows.iter().zip(items.iter()).enumerate() {
            self.fill_rrect(r, *row, 7.0, theme::fade(self.pal.well, alpha * 1.1));

            // Compact index badge on the left of each row.
            let badge_w = 18.0;
            let badge_h = 16.0;
            let row_cy = (row.top + row.bottom) * 0.5;
            let badge = Rect::new(
                row.left + 6.0,
                row_cy - badge_h * 0.5,
                row.left + 6.0 + badge_w,
                row_cy + badge_h * 0.5,
            );
            self.fill_rrect(r, badge, 4.0, theme::fade(cfg.notch.accent, alpha * 0.18));
            let badge_style = TextStyle {
                family: Some(GEIST_MONO.to_string()),
                size: 9.5,
                weight: FontWeight::Bold,
                align: TextAlign::Center,
                ..Default::default()
            };
            self.draw_text_styled(
                r,
                &(idx + 1).to_string(),
                &badge_style,
                Rect::new(badge.left, badge.top + 1.5, badge.right, badge.bottom + 2.0),
                theme::fade(cfg.notch.accent, alpha),
            );

            let text_x = badge.right + 8.0;
            self.label(
                r,
                TextBlock {
                    family,
                    text: &one_line_text(text),
                    size: 11.5,
                    weight: FontWeight::Medium,
                    tracking: 0.0,
                    max_w: (row.right - text_x - 8.0).max(16.0),
                    x: text_x,
                    y: row.top + 6.0,
                    color: theme::fade(self.pal.text_hi, alpha * 0.92),
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{audio, clock_text, Painter, WAVE_BARS};
    use crate::config::AppConfig;
    use crate::notch::state::NotchState;

    #[test]
    fn times_read_like_a_player() {
        assert_eq!(clock_text(0.0), "0:00");
        assert_eq!(clock_text(187.4), "3:07");
        assert_eq!(clock_text(3765.0), "1:02:45");
    }

    #[test]
    fn the_wave_draws_the_meter_levels_and_rests_when_paused() {
        let painter = Painter::new();
        let cfg = AppConfig::default();
        let mut state = NotchState::new(&cfg);
        state.wave = [0.31, 0.58, 0.94];

        assert_eq!(painter.wave_levels(&state, true), [0.31, 0.58, 0.94]);
        assert_eq!(painter.wave_levels(&state, false), [audio::REST; WAVE_BARS]);
    }
}
