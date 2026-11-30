//! The declarative plugin slide: resting pill, satellite pod and panel.
//!
//! A plugin never draws. It answers with a [`PluginResponse`], and this module
//! turns that response into Venu's own chrome — the same type ramp, hairlines
//! and grayscale contrast as every built-in slide — so a plugin looks native in
//! all themes and languages and can never forge the notch itself.
//!
//! Layout and painting share one tree of rectangles ([`panel_layout`]). The
//! click targets returned by [`layout_plugin_actions`] are those same rects, so
//! a painted button and the place that answers for it can never drift apart.

use super::*;

use std::borrow::Cow;

use crate::notch::icons::{self, IconKind};
use crate::platform::{TextAlign, TextVAlign};
use crate::plugin::{
    BadgeTone, ButtonStyle, PluginId, PluginPill, PluginPod, PluginResponse, PluginStatus,
    WidgetNode,
};

/// The action a press on the error card's Retry button sends.
pub const RETRY_ACTION: &str = "__retry";
/// The action a press on the error card's Disable button sends.
pub const DISABLE_ACTION: &str = "__disable";

// -- metrics -----------------------------------------------------------------
//
// Every value here is a logical pixel at scale 1.0. They are shared by the
// layout pass and the paint pass, which is the whole point: the two passes may
// not disagree about where anything sits.

const HEADER_H: f32 = 24.0;
const RULE_GAP: f32 = 7.0;
const ROW_GAP: f32 = 8.0;
const COLUMN_GAP: f32 = 6.0;
const HEADING_H: f32 = 20.0;
const HEADING_SIZE: f32 = 12.5;
const TEXT_SIZE: f32 = 11.5;
const TEXT_LINE_H: f32 = 15.0;
const METRIC_H: f32 = 52.0;
const PROGRESS_H: f32 = 30.0;
const BUTTON_H: f32 = 26.0;
const LIST_ITEM_H: f32 = 32.0;
const LIST_ITEM_TALL_H: f32 = 44.0;
const BADGE_H: f32 = 18.0;
const DIVIDER_H: f32 = 9.0;
const CARD_RADIUS: f32 = 8.0;
const ERROR_BUTTON_H: f32 = 28.0;
/// Width of the "Error" chip in the failure card.
const ERROR_CHIP_W: f32 = 58.0;

// -- public view types -------------------------------------------------------

/// Everything one plugin slide needs to paint itself, borrowed for one frame.
#[derive(Debug, Clone, Copy)]
pub struct PluginSlideView<'a> {
    /// Which plugin this slide belongs to; also the fallback title.
    pub id: &'a PluginId,
    /// The plugin's localized display name.
    pub title: &'a str,
    /// The manifest's icon, already resolved from its name.
    pub icon: Option<IconKind>,
    /// The last good response, if the plugin has answered at least once.
    pub response: Option<&'a PluginResponse>,
    /// The host's own failure text (spawn failure, timeout, bad JSON), which
    /// outranks anything inside the response.
    pub last_error: Option<&'a str>,
    /// How many times in a row the plugin has failed, for the failure card.
    pub consecutive_failures: u32,
}

/// One pressable thing in a plugin panel: which plugin, and which action id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginActionRef {
    pub plugin_id: PluginId,
    pub action_id: String,
}

// -- layout ------------------------------------------------------------------

fn gap_of(gap: Option<f32>, default: f32) -> f32 {
    gap.unwrap_or(default).clamp(0.0, 48.0)
}

fn child_width(total: f32, count: usize, gap: f32) -> f32 {
    if count == 0 {
        return total.max(1.0);
    }
    ((total - gap * count.saturating_sub(1) as f32) / count as f32).max(1.0)
}

fn line_count(text: &str, width: f32) -> usize {
    let per_line = (width / (TEXT_SIZE * 0.55)).floor().max(1.0) as usize;
    text.chars().count().max(1).div_ceil(per_line).clamp(1, 4)
}

/// Trim `text` to the number of lines the layout reserved for it, using the
/// same average-advance estimate as [`line_count`]. The renderer may still
/// wrap differently, but the copy can no longer grow past its box.
fn clamp_to_lines<'a>(text: &'a str, width: f32, size: f32, max_lines: usize) -> Cow<'a, str> {
    let per_line = (width / (size * 0.55)).floor().max(1.0) as usize;
    let budget = per_line.saturating_mul(max_lines.max(1));
    let count = text.chars().count();
    if count <= budget {
        return Cow::Borrowed(text);
    }
    let mut out: String = text.chars().take(budget.saturating_sub(1)).collect();
    out.push('\u{2026}');
    Cow::Owned(out)
}

fn node_height(node: &WidgetNode, width: f32) -> f32 {
    match node {
        WidgetNode::Heading { .. } => HEADING_H,
        WidgetNode::Text { text, .. } => line_count(text, width) as f32 * TEXT_LINE_H + 2.0,
        WidgetNode::Metric { .. } => METRIC_H,
        WidgetNode::Progress { .. } => PROGRESS_H,
        WidgetNode::Row { children, gap } => {
            let g = gap_of(*gap, ROW_GAP);
            let w = child_width(width, children.len(), g);
            children
                .iter()
                .map(|child| node_height(child, w))
                .fold(0.0, f32::max)
        }
        WidgetNode::Column { children, gap } => {
            let g = gap_of(*gap, COLUMN_GAP);
            let sum: f32 = children.iter().map(|child| node_height(child, width)).sum();
            sum + g * children.len().saturating_sub(1) as f32
        }
        WidgetNode::Button { .. } => BUTTON_H,
        WidgetNode::ListItem { subtitle, .. } => {
            if subtitle
                .as_deref()
                .is_some_and(|text| !text.trim().is_empty())
            {
                LIST_ITEM_TALL_H
            } else {
                LIST_ITEM_H
            }
        }
        WidgetNode::Badge { .. } => BADGE_H,
        WidgetNode::Divider => DIVIDER_H,
    }
}

/// A node and the rectangle it was given, plus its laid-out children.
struct Placed<'a> {
    node: &'a WidgetNode,
    rect: Rect,
    children: Vec<Placed<'a>>,
}

fn place_node<'a>(node: &'a WidgetNode, rect: Rect) -> Placed<'a> {
    let children = match node {
        WidgetNode::Row { children, gap } => {
            place_nodes(children, rect, gap_of(*gap, ROW_GAP), true)
        }
        WidgetNode::Column { children, gap } => {
            place_nodes(children, rect, gap_of(*gap, COLUMN_GAP), false)
        }
        _ => Vec::new(),
    };
    Placed {
        node,
        rect,
        children,
    }
}

/// Place siblings inside `area`; a row divides the width, a column the height.
fn place_nodes<'a>(
    nodes: &'a [WidgetNode],
    area: Rect,
    gap: f32,
    horizontal: bool,
) -> Vec<Placed<'a>> {
    let mut out = Vec::with_capacity(nodes.len());
    if horizontal {
        let width = child_width(area.width(), nodes.len(), gap);
        for (i, node) in nodes.iter().enumerate() {
            let left = area.left + i as f32 * (width + gap);
            let height = node_height(node, width);
            out.push(place_node(
                node,
                Rect::new(left, area.top, left + width, area.top + height),
            ));
        }
    } else {
        let mut y = area.top;
        for node in nodes {
            let height = node_height(node, area.width());
            out.push(place_node(
                node,
                Rect::new(area.left, y, area.right, y + height),
            ));
            y += height + gap;
        }
    }
    out
}

#[derive(Debug, Clone, Copy)]
struct ErrorCard {
    card: Rect,
    chip: Rect,
    message: Rect,
    retry: Rect,
    disable: Rect,
}

struct PanelLayout<'a> {
    header: Rect,
    rule: Rect,
    content: Rect,
    items: Vec<Placed<'a>>,
    error: Option<ErrorCard>,
}

/// Whether this slide should show the failure card instead of the panel.
fn is_error(view: &PluginSlideView<'_>) -> bool {
    view.last_error.is_some()
        || matches!(
            view.response.and_then(|response| response.status.as_ref()),
            Some(PluginStatus::Error(_))
        )
}

fn error_card(content: Rect) -> ErrorCard {
    // The card's own border is its edge; everything inside sits on a 12 px
    // inset, so the chip, the message and the buttons never touch the line.
    const PAD: f32 = 12.0;
    let inner = Rect::new(
        content.left + PAD,
        content.top + PAD,
        (content.right - PAD).max(content.left + PAD + 1.0),
        (content.bottom - PAD).max(content.top + PAD + 1.0),
    );
    let chip = Rect::new(
        inner.left,
        inner.top,
        inner.left + ERROR_CHIP_W,
        inner.top + 16.0,
    );
    let button_h = ERROR_BUTTON_H.min(inner.height()).max(0.0);
    let button_top = inner.bottom - button_h;
    let message_top = (chip.bottom + 7.0).min((button_top - 8.0).max(inner.top));
    let message_bottom = (message_top + 2.0 * 13.0).min((button_top - 8.0).max(message_top));
    let message = Rect::new(inner.left, message_top, inner.right, message_bottom);
    let gap = 8.0;
    let mid = inner.left + ((inner.width() - gap) * 0.5).max(0.0);
    ErrorCard {
        card: content,
        chip,
        message,
        retry: Rect::new(inner.left, button_top, mid, button_top + button_h),
        disable: Rect::new(mid + gap, button_top, inner.right, button_top + button_h),
    }
}

fn panel_layout<'a>(body: Rect, view: &PluginSlideView<'a>) -> PanelLayout<'a> {
    let body_bottom = body.bottom.max(body.top + 1.0);
    let header_bottom = (body.top + HEADER_H).min(body_bottom);
    let header = Rect::new(body.left, body.top, body.right, header_bottom);
    let rule_y = (header_bottom + 2.0).min(body_bottom);
    let rule = Rect::new(body.left, rule_y, body.right, rule_y + 1.0);
    let content_top = (rule_y + RULE_GAP).min(body_bottom);
    let content = Rect::new(body.left, content_top, body.right, body_bottom);

    if is_error(view) {
        return PanelLayout {
            header,
            rule,
            content,
            items: Vec::new(),
            error: Some(error_card(content)),
        };
    }

    let items = match view.response {
        Some(response) => place_nodes(&response.panel, content, COLUMN_GAP, false),
        None => Vec::new(),
    };
    PanelLayout {
        header,
        rule,
        content,
        items,
        error: None,
    }
}

fn collect_actions(placed: &[Placed<'_>], out: &mut Vec<(Rect, String)>) {
    for item in placed {
        match item.node {
            WidgetNode::Button { id, .. } => out.push((item.rect, id.clone())),
            WidgetNode::ListItem {
                action_id: Some(id),
                ..
            } => out.push((item.rect, id.clone())),
            _ => {}
        }
        collect_actions(&item.children, out);
    }
}

/// The exact hit rectangles of every action in this plugin slide, in document
/// order. Error cards answer with [`RETRY_ACTION`] and [`DISABLE_ACTION`].
///
/// These are the rectangles [`Painter::paint_plugin_panel`] paints, produced by
/// the same layout pass, so a click lands on the button it looks like.
pub fn layout_plugin_actions(body: Rect, view: &PluginSlideView<'_>) -> Vec<(Rect, String)> {
    let layout = panel_layout(body, view);
    if let Some(card) = layout.error {
        return vec![
            (card.retry, RETRY_ACTION.to_string()),
            (card.disable, DISABLE_ACTION.to_string()),
        ];
    }
    let mut actions = Vec::new();
    collect_actions(&layout.items, &mut actions);
    actions
}

// -- small shared shapes -----------------------------------------------------

fn pill_of<'a>(view: &PluginSlideView<'a>) -> Option<&'a PluginPill> {
    view.response.and_then(|response| response.pill.as_ref())
}

fn icon_of<'a>(view: &PluginSlideView<'a>) -> Option<IconKind> {
    view.icon.or_else(|| {
        pill_of(view).and_then(|pill| pill.icon.as_deref().and_then(IconKind::from_name))
    })
}

fn title_of<'a>(view: &PluginSlideView<'a>) -> &'a str {
    let title = view.title.trim();
    if title.is_empty() {
        view.id.as_str()
    } else {
        title
    }
}

struct ChipSpec<'a> {
    text: &'a str,
    rect: Rect,
    tone: BadgeTone,
    alpha: f32,
}

struct ButtonSpec<'a> {
    rect: Rect,
    label: &'a str,
    icon: Option<IconKind>,
    style: ButtonStyle,
    hovered: bool,
}

struct ListRow<'a> {
    title: &'a str,
    subtitle: Option<&'a str>,
    trailing: Option<&'a str>,
    hovered: bool,
}

struct PanelCtx<'a> {
    family: &'a str,
    alpha: f32,
    hover: Option<u16>,
}

// -- painting ----------------------------------------------------------------

impl Painter {
    /// The closed pill: icon, title, then either a subtitle or a badge chip.
    pub fn paint_plugin_pill(
        &mut self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        body: Rect,
        alpha: f32,
        view: &PluginSlideView<'_>,
    ) {
        if alpha <= 0.004 || body.height() <= 1.0 || body.width() <= 1.0 {
            return;
        }
        let s = NotchStrings::for_lang(cfg.language);
        let family = &cfg.notch.font_family;
        let error = is_error(view);

        let inner = Rect::new(
            body.left + 13.0,
            body.top + 2.0,
            (body.right - 13.0).max(body.left + 14.0),
            body.bottom - 2.0,
        );
        let cy = (inner.top + inner.bottom) * 0.5;
        let mut left = inner.left;

        if let Some(kind) = icon_of(view) {
            let size = inner.height().clamp(11.0, 17.0);
            self.draw_plugin_icon(
                r,
                kind,
                Rect::new(left, cy - size * 0.5, left + size, cy + size * 0.5),
                theme::fade(self.pal.text_hi, alpha * 0.92),
            );
            left += size + 8.0;
        }

        let pill = pill_of(view);
        let badge = if error {
            Some(s.plugin_error_badge)
        } else {
            pill.and_then(|pill| pill.badge.as_deref())
                .map(str::trim)
                .filter(|text| !text.is_empty())
        };
        let mut right = inner.right;
        if let Some(text) = badge {
            let width = self.chip_width(r, family, text);
            let chip = Rect::new(right - width, cy - 8.0, right, cy + 8.0);
            self.paint_chip(
                r,
                family,
                ChipSpec {
                    text,
                    rect: chip,
                    tone: if error {
                        BadgeTone::Danger
                    } else {
                        BadgeTone::Neutral
                    },
                    alpha,
                },
            );
            right = chip.left - 8.0;
        }

        let max_w = (right - left).max(8.0);
        let title = title_of(view);
        let subtitle = pill
            .and_then(|pill| pill.subtitle.as_deref())
            .map(str::trim)
            .filter(|text| !text.is_empty());

        let style = TextStyle {
            family: Some(family.clone()),
            size: theme::SIZE_PILL,
            weight: FontWeight::SemiBold,
            ellipsis: true,
            ..Default::default()
        };
        let measured = r.measure_text(title, &style, max_w);

        match subtitle {
            Some(subtitle) => {
                let title_y = cy - 13.0;
                self.draw_text_styled(
                    r,
                    title,
                    &style,
                    Rect::new(left, title_y, left + max_w, title_y + measured.height + 4.0),
                    theme::fade(self.pal.text_hi, alpha),
                );
                let sub_style = TextStyle {
                    family: Some(family.clone()),
                    size: 9.5,
                    weight: FontWeight::Medium,
                    ellipsis: true,
                    ..Default::default()
                };
                let sub_h = r.measure_text(subtitle, &sub_style, max_w).height;
                self.draw_text_styled(
                    r,
                    subtitle,
                    &sub_style,
                    Rect::new(left, cy + 2.0, left + max_w, cy + 2.0 + sub_h + 4.0),
                    theme::fade(self.pal.text_mid, alpha * 0.9),
                );
            }
            None => {
                let y = cy - measured.height * 0.5;
                self.draw_text_styled(
                    r,
                    title,
                    &style,
                    Rect::new(left, y, left + max_w, y + measured.height + 4.0),
                    theme::fade(self.pal.text_hi, alpha),
                );
            }
        }
    }

    /// A satellite pod: icon, label, and an optional thin progress bar.
    pub fn paint_plugin_pod(
        &mut self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        rect: Rect,
        alpha: f32,
        pod: &PluginPod,
    ) {
        if alpha <= 0.004 || rect.width() <= 2.0 || rect.height() <= 2.0 {
            return;
        }
        let family = &cfg.notch.font_family;
        let cy = (rect.top + rect.bottom) * 0.5;
        let inner = Rect::new(
            rect.left + 11.0,
            rect.top,
            (rect.right - 11.0).max(rect.left + 12.0),
            rect.bottom,
        );
        let tone = if pod.active {
            self.pal.text_hi
        } else {
            self.pal.text_mid
        };

        r.push_clip_rect(rect);

        let mut left = inner.left;
        if let Some(kind) = pod.icon.as_deref().and_then(IconKind::from_name) {
            let size = (inner.height() - 10.0).clamp(10.0, 15.0);
            self.draw_plugin_icon(
                r,
                kind,
                Rect::new(left, cy - size * 0.5, left + size, cy + size * 0.5),
                theme::fade(tone, alpha),
            );
            left += size + 7.0;
        }

        let bar_w = 30.0;
        let text_right = if pod.progress.is_some() {
            inner.right - bar_w - 9.0
        } else {
            inner.right
        };
        let avail = (text_right - left).max(8.0);
        let label_style = TextStyle {
            family: Some(family.clone()),
            size: 10.5,
            weight: FontWeight::SemiBold,
            ellipsis: true,
            ..Default::default()
        };
        let label_h = r.measure_text(&pod.label, &label_style, avail).height;
        self.draw_text_styled(
            r,
            &pod.label,
            &label_style,
            Rect::new(
                left,
                cy - label_h * 0.5,
                left + avail,
                cy + label_h * 0.5 + 4.0,
            ),
            theme::fade(tone, alpha * 0.92),
        );

        if let Some(fraction) = pod.progress {
            let fraction = fraction.clamp(0.0, 1.0);
            let track = Rect::new(inner.right - bar_w, cy - 2.0, inner.right, cy + 2.0);
            self.fill_rrect(r, track, 2.0, theme::fade(self.pal.well, alpha * 1.4));
            if fraction > 0.01 {
                self.fill_rrect(
                    r,
                    Rect {
                        right: track.left + bar_w * fraction,
                        ..track
                    },
                    2.0,
                    theme::fade(self.pal.text_hi, alpha * 0.90),
                );
            }
        }

        r.pop_clip_rect();
    }

    /// The open panel: header, hairline, then the plugin's widget tree — or the
    /// failure card, or the waiting placeholder.
    pub fn paint_plugin_panel(
        &mut self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        body: Rect,
        alpha: f32,
        view: &PluginSlideView<'_>,
        hover_action: Option<u16>,
    ) {
        if alpha <= 0.004 || body.height() <= 1.0 || body.width() <= 1.0 {
            return;
        }
        let s = NotchStrings::for_lang(cfg.language);
        let family = &cfg.notch.font_family;
        let error = is_error(view);
        let layout = panel_layout(body, view);
        let ctx = PanelCtx {
            family,
            alpha,
            hover: hover_action,
        };

        let header_cy = (layout.header.top + layout.header.bottom) * 0.5;
        let mut left = layout.header.left;
        if let Some(kind) = icon_of(view) {
            let size = 16.0;
            self.draw_plugin_icon(
                r,
                kind,
                Rect::new(
                    left,
                    header_cy - size * 0.5,
                    left + size,
                    header_cy + size * 0.5,
                ),
                theme::fade(self.pal.text_hi, alpha * 0.92),
            );
            left += size + 8.0;
        }

        let pill = pill_of(view);
        let chip_text = if error {
            Some(s.plugin_error_badge)
        } else {
            pill.and_then(|pill| pill.badge.as_deref())
                .or_else(|| pill.and_then(|pill| pill.subtitle.as_deref()))
                .map(str::trim)
                .filter(|text| !text.is_empty())
        };
        let mut right = layout.header.right;
        if let Some(text) = chip_text {
            let width = self.chip_width(r, family, text);
            let chip = Rect::new(right - width, header_cy - 8.0, right, header_cy + 8.0);
            self.paint_chip(
                r,
                family,
                ChipSpec {
                    text,
                    rect: chip,
                    tone: if error {
                        BadgeTone::Danger
                    } else {
                        BadgeTone::Neutral
                    },
                    alpha,
                },
            );
            right = chip.left - 8.0;
        }

        let title = title_of(view);
        let max_w = (right - left).max(8.0);
        let title_style = TextStyle {
            family: Some(family.clone()),
            size: theme::SIZE_LABEL + 2.0,
            weight: FontWeight::ExtraBold,
            tracking: 0.5,
            ellipsis: true,
            ..Default::default()
        };
        let title_h = r.measure_text(title, &title_style, max_w).height;
        self.draw_text_styled(
            r,
            title,
            &title_style,
            Rect::new(
                left,
                header_cy - title_h * 0.5,
                left + max_w,
                header_cy + title_h * 0.5 + 4.0,
            ),
            theme::fade(self.pal.text_hi, alpha),
        );

        self.fill_rrect(r, layout.rule, 0.5, theme::fade(self.pal.rule, alpha));

        if let Some(card) = layout.error {
            self.paint_error_card(r, &ctx, view, &card, s);
            return;
        }

        if view.response.is_none() {
            let style = TextStyle {
                family: Some(family.clone()),
                size: 11.0,
                weight: FontWeight::Medium,
                wrap: true,
                align: TextAlign::Center,
                ..Default::default()
            };
            self.draw_text_styled(
                r,
                s.plugin_loading,
                &style,
                layout.content,
                theme::fade(self.pal.text_mid, alpha * 0.85),
            );
            return;
        }

        let mut index = 0u16;
        self.paint_placed(r, &ctx, &layout.items, &mut index);
    }

    fn paint_error_card(
        &self,
        r: &mut dyn Renderer2D,
        ctx: &PanelCtx<'_>,
        view: &PluginSlideView<'_>,
        card: &ErrorCard,
        s: &NotchStrings,
    ) {
        self.fill_rrect(
            r,
            card.card,
            CARD_RADIUS,
            theme::fade(self.pal.well, ctx.alpha * 1.1),
        );
        self.stroke_rrect(
            r,
            card.card.inset(0.5, 0.5),
            CARD_RADIUS - 0.5,
            1.0,
            theme::fade(self.pal.edge, ctx.alpha),
        );

        // Inverted monochrome chip: white on Dark, black on Light.
        self.fill_rrect(
            r,
            card.chip,
            4.0,
            theme::fade(self.pal.text_hi, ctx.alpha * 0.92),
        );
        let chip_style = TextStyle {
            family: Some(ctx.family.to_string()),
            size: 8.8,
            weight: FontWeight::Bold,
            align: TextAlign::Center,
            valign: TextVAlign::Center,
            tracking: 0.8,
            ..Default::default()
        };
        self.draw_text_styled(
            r,
            s.plugin_error_badge,
            &chip_style,
            card.chip,
            theme::fade(self.pal.scrim, ctx.alpha),
        );

        if view.consecutive_failures > 1 {
            let count = format!("\u{00D7}{}", view.consecutive_failures);
            let count_style = TextStyle {
                family: Some(GEIST_MONO.to_string()),
                size: 8.8,
                weight: FontWeight::SemiBold,
                valign: TextVAlign::Center,
                ..Default::default()
            };
            self.draw_text_styled(
                r,
                &count,
                &count_style,
                Rect::new(
                    card.chip.right + 6.0,
                    card.chip.top,
                    card.chip.right + 46.0,
                    card.chip.bottom,
                ),
                theme::fade(self.pal.text_lo, ctx.alpha * 0.85),
            );
        }

        let message = view
            .last_error
            .or_else(|| view.response.and_then(PluginResponse::error_message))
            .unwrap_or("");
        let message_style = TextStyle {
            family: Some(ctx.family.to_string()),
            size: 10.5,
            weight: FontWeight::Normal,
            wrap: true,
            ellipsis: true,
            ..Default::default()
        };
        let message = clamp_to_lines(message, card.message.width(), 10.5, 2);
        self.draw_text_styled(
            r,
            &message,
            &message_style,
            card.message,
            theme::fade(self.pal.text_mid, ctx.alpha * 0.95),
        );

        self.paint_button(
            r,
            ctx.family,
            ctx.alpha,
            ButtonSpec {
                rect: card.retry,
                label: s.plugin_retry,
                icon: Some(IconKind::Refresh),
                style: ButtonStyle::Accent,
                hovered: ctx.hover == Some(0),
            },
        );
        self.paint_button(
            r,
            ctx.family,
            ctx.alpha,
            ButtonSpec {
                rect: card.disable,
                label: s.plugin_disable,
                icon: None,
                style: ButtonStyle::Default,
                hovered: ctx.hover == Some(1),
            },
        );
    }

    fn paint_placed(
        &self,
        r: &mut dyn Renderer2D,
        ctx: &PanelCtx<'_>,
        placed: &[Placed<'_>],
        index: &mut u16,
    ) {
        for item in placed {
            let action = match item.node {
                WidgetNode::Button { .. }
                | WidgetNode::ListItem {
                    action_id: Some(_), ..
                } => {
                    let current = *index;
                    *index = (*index).saturating_add(1);
                    Some(current)
                }
                _ => None,
            };
            self.paint_node(r, ctx, item.node, item.rect, action);
            self.paint_placed(r, ctx, &item.children, index);
        }
    }

    fn paint_node(
        &self,
        r: &mut dyn Renderer2D,
        ctx: &PanelCtx<'_>,
        node: &WidgetNode,
        rect: Rect,
        action: Option<u16>,
    ) {
        let hovered = action.is_some_and(|index| ctx.hover == Some(index));
        match node {
            WidgetNode::Heading { text } => {
                let style = TextStyle {
                    family: Some(ctx.family.to_string()),
                    size: HEADING_SIZE,
                    weight: FontWeight::ExtraBold,
                    ellipsis: true,
                    ..Default::default()
                };
                let max_w = rect.width().max(8.0);
                let height = r.measure_text(text, &style, max_w).height;
                self.draw_text_styled(
                    r,
                    text,
                    &style,
                    Rect::new(
                        rect.left,
                        rect.top + 2.0,
                        rect.left + max_w,
                        rect.top + 2.0 + height + 4.0,
                    ),
                    theme::fade(self.pal.text_hi, ctx.alpha),
                );
            }
            WidgetNode::Text { text, muted } => {
                let style = TextStyle {
                    family: Some(ctx.family.to_string()),
                    size: TEXT_SIZE,
                    weight: FontWeight::Normal,
                    wrap: true,
                    ..Default::default()
                };
                let color = if *muted {
                    self.pal.text_mid
                } else {
                    self.pal.text_hi
                };
                // The layout reserved a whole number of lines; trim the copy
                // to exactly that many so a long paragraph cannot push the
                // siblings below it off the panel.
                let shown = clamp_to_lines(
                    text,
                    rect.width(),
                    TEXT_SIZE,
                    line_count(text, rect.width()),
                );
                self.draw_text_styled(
                    r,
                    &shown,
                    &style,
                    rect,
                    theme::fade(color, ctx.alpha * if *muted { 0.9 } else { 0.96 }),
                );
            }
            WidgetNode::Metric { label, value, unit } => {
                self.paint_metric(r, ctx, rect, label, value, unit.as_deref());
            }
            WidgetNode::Progress { label, fraction } => {
                self.paint_progress(r, ctx, rect, label, *fraction);
            }
            // Rows and columns only position: their children are painted by
            // `paint_placed`, in the same order `collect_actions` walks them.
            WidgetNode::Row { .. } | WidgetNode::Column { .. } => {}
            WidgetNode::Button {
                label, icon, style, ..
            } => {
                let icon = icon.as_deref().and_then(IconKind::from_name);
                self.paint_button(
                    r,
                    ctx.family,
                    ctx.alpha,
                    ButtonSpec {
                        rect,
                        label,
                        icon,
                        style: *style,
                        hovered,
                    },
                );
            }
            WidgetNode::ListItem {
                title,
                subtitle,
                trailing,
                ..
            } => {
                self.paint_list_item(
                    r,
                    ctx,
                    rect,
                    ListRow {
                        title,
                        subtitle: subtitle.as_deref(),
                        trailing: trailing.as_deref(),
                        hovered,
                    },
                );
            }
            WidgetNode::Badge { text, tone } => {
                let text = text.trim();
                if text.is_empty() {
                    return;
                }
                let width = self
                    .chip_width(r, ctx.family, text)
                    .min(rect.width().max(8.0));
                let top = rect.top + (rect.height() - BADGE_H) * 0.5;
                let chip = Rect::new(rect.left, top, rect.left + width, top + BADGE_H);
                self.paint_chip(
                    r,
                    ctx.family,
                    ChipSpec {
                        text,
                        rect: chip,
                        tone: *tone,
                        alpha: ctx.alpha,
                    },
                );
            }
            WidgetNode::Divider => {
                let y = (rect.top + rect.bottom) * 0.5;
                self.fill_rrect(
                    r,
                    Rect::new(rect.left, y - 0.5, rect.right, y + 0.5),
                    0.5,
                    theme::fade(self.pal.rule, ctx.alpha),
                );
            }
        }
    }

    fn paint_metric(
        &self,
        r: &mut dyn Renderer2D,
        ctx: &PanelCtx<'_>,
        rect: Rect,
        label: &str,
        value: &str,
        unit: Option<&str>,
    ) {
        if rect.width() <= 8.0 || rect.height() <= 8.0 {
            return;
        }
        self.fill_rrect(r, rect, CARD_RADIUS, theme::fade(self.pal.well, ctx.alpha));
        self.stroke_rrect(
            r,
            rect.inset(0.5, 0.5),
            CARD_RADIUS - 0.5,
            1.0,
            theme::fade(self.pal.rule, ctx.alpha),
        );

        let label_style = TextStyle {
            family: Some(ctx.family.to_string()),
            size: 8.6,
            weight: FontWeight::ExtraBold,
            tracking: theme::TRACK_LABEL * 0.6,
            ellipsis: true,
            ..Default::default()
        };
        self.draw_text_styled(
            r,
            &label.to_uppercase(),
            &label_style,
            Rect::new(
                rect.left + 10.0,
                rect.top + 7.0,
                rect.right - 10.0,
                rect.top + 21.0,
            ),
            theme::fade(self.pal.text_lo, ctx.alpha),
        );

        let value_style = TextStyle {
            family: Some(GEIST_MONO.to_string()),
            size: 18.0,
            weight: FontWeight::ExtraBold,
            ellipsis: true,
            ..Default::default()
        };
        let max_w = (rect.width() - 20.0).max(8.0);
        let measured = r.measure_text(value, &value_style, max_w);
        let value_x = rect.left + 10.0;
        let value_y = rect.bottom - 10.0 - measured.height;
        self.draw_text_styled(
            r,
            value,
            &value_style,
            Rect::new(
                value_x,
                value_y,
                value_x + measured.width + 4.0,
                value_y + measured.height + 4.0,
            ),
            theme::fade(self.pal.text_hi, ctx.alpha),
        );

        if let Some(unit) = unit.map(str::trim).filter(|unit| !unit.is_empty()) {
            let unit_style = TextStyle {
                family: Some(ctx.family.to_string()),
                size: 9.0,
                weight: FontWeight::SemiBold,
                ..Default::default()
            };
            let unit_w = r.measure_text(unit, &unit_style, 42.0).width;
            let unit_x = value_x + measured.width + 3.0;
            if unit_x + unit_w < rect.right - 8.0 {
                self.draw_text_styled(
                    r,
                    unit,
                    &unit_style,
                    Rect::new(
                        unit_x,
                        value_y + measured.height - unit_style.size * 1.2,
                        unit_x + unit_w + 4.0,
                        value_y + measured.height + 4.0,
                    ),
                    theme::fade(self.pal.text_mid, ctx.alpha * 0.9),
                );
            }
        }
    }

    fn paint_progress(
        &self,
        r: &mut dyn Renderer2D,
        ctx: &PanelCtx<'_>,
        rect: Rect,
        label: &str,
        fraction: f32,
    ) {
        if rect.width() <= 8.0 {
            return;
        }
        let fraction = fraction.clamp(0.0, 1.0);
        let label_style = TextStyle {
            family: Some(ctx.family.to_string()),
            size: 10.2,
            weight: FontWeight::SemiBold,
            ellipsis: true,
            ..Default::default()
        };
        self.draw_text_styled(
            r,
            label,
            &label_style,
            Rect::new(
                rect.left,
                rect.top,
                (rect.right - 48.0).max(rect.left + 8.0),
                rect.top + 15.0,
            ),
            theme::fade(self.pal.text_mid, ctx.alpha * 0.95),
        );

        let percent = format!("{:.0}%", fraction * 100.0);
        let percent_style = TextStyle {
            family: Some(GEIST_MONO.to_string()),
            size: 9.5,
            weight: FontWeight::SemiBold,
            align: TextAlign::Right,
            ..Default::default()
        };
        self.draw_text_styled(
            r,
            &percent,
            &percent_style,
            Rect::new(rect.right - 46.0, rect.top, rect.right, rect.top + 15.0),
            theme::fade(self.pal.text_hi, ctx.alpha * 0.85),
        );

        let track = Rect::new(rect.left, rect.bottom - 6.0, rect.right, rect.bottom - 2.0);
        self.fill_rrect(r, track, 2.0, theme::fade(self.pal.well, ctx.alpha * 1.4));
        if fraction > 0.005 {
            self.fill_rrect(
                r,
                Rect {
                    right: track.left + track.width() * fraction,
                    ..track
                },
                2.0,
                theme::fade(self.pal.text_hi, ctx.alpha * 0.90),
            );
        }
    }

    fn paint_list_item(
        &self,
        r: &mut dyn Renderer2D,
        ctx: &PanelCtx<'_>,
        rect: Rect,
        row: ListRow<'_>,
    ) {
        let ListRow {
            title,
            subtitle,
            trailing,
            hovered,
        } = row;
        if hovered {
            self.fill_rrect(
                r,
                rect.inset(2.0, 1.0),
                6.0,
                theme::fade(self.pal.text_hi, ctx.alpha * 0.06),
            );
        }

        let subtitle = subtitle
            .map(str::trim)
            .filter(|subtitle| !subtitle.is_empty());
        let trailing = trailing
            .map(str::trim)
            .filter(|trailing| !trailing.is_empty());
        let reserve = if trailing.is_some() { 64.0 } else { 0.0 };
        let text_right = (rect.right - reserve).max(rect.left + 8.0);

        let title_top = if subtitle.is_some() {
            rect.top + 4.0
        } else {
            rect.top + (rect.height() * 0.5 - 7.0)
        };
        let title_style = TextStyle {
            family: Some(ctx.family.to_string()),
            size: 11.2,
            weight: FontWeight::SemiBold,
            ellipsis: true,
            ..Default::default()
        };
        self.draw_text_styled(
            r,
            title,
            &title_style,
            Rect::new(rect.left + 2.0, title_top, text_right, title_top + 16.0),
            theme::fade(self.pal.text_hi, ctx.alpha),
        );

        if let Some(subtitle) = subtitle {
            let subtitle_style = TextStyle {
                family: Some(ctx.family.to_string()),
                size: 9.5,
                weight: FontWeight::Normal,
                ellipsis: true,
                ..Default::default()
            };
            self.draw_text_styled(
                r,
                subtitle,
                &subtitle_style,
                Rect::new(
                    rect.left + 2.0,
                    rect.top + 21.0,
                    text_right,
                    rect.top + 35.0,
                ),
                theme::fade(self.pal.text_mid, ctx.alpha * 0.85),
            );
        }

        if let Some(trailing) = trailing {
            let trailing_style = TextStyle {
                family: Some(GEIST_MONO.to_string()),
                size: 9.5,
                weight: FontWeight::SemiBold,
                align: TextAlign::Right,
                valign: TextVAlign::Center,
                ellipsis: true,
                ..Default::default()
            };
            self.draw_text_styled(
                r,
                trailing,
                &trailing_style,
                Rect::new(
                    rect.right - reserve,
                    rect.top,
                    rect.right - 2.0,
                    rect.bottom,
                ),
                theme::fade(self.pal.text_mid, ctx.alpha * 0.9),
            );
        }

        let y = rect.bottom - 1.0;
        self.fill_rrect(
            r,
            Rect::new(rect.left, y, rect.right, y + 1.0),
            0.5,
            theme::fade(self.pal.rule, ctx.alpha * 0.85),
        );
    }

    fn paint_button(&self, r: &mut dyn Renderer2D, family: &str, alpha: f32, spec: ButtonSpec<'_>) {
        let ButtonSpec {
            rect,
            label,
            icon,
            style,
            hovered,
        } = spec;
        if rect.width() <= 1.0 || rect.height() <= 1.0 {
            return;
        }
        let radius = (rect.height() * 0.3).min(8.0);
        let (fill, ink, edge): (Rgba, Rgba, Option<Rgba>) = match style {
            // Inverted monochrome: a crisp white face with dark ink on Dark,
            // a black face with light ink on Light.
            ButtonStyle::Accent => (
                theme::fade(self.pal.text_hi, alpha * if hovered { 1.0 } else { 0.94 }),
                theme::fade(self.pal.scrim, alpha),
                None,
            ),
            // Outlined: a subtle well with one hairline, not a filled block.
            ButtonStyle::Danger => (
                theme::fade(self.pal.well, alpha * if hovered { 1.6 } else { 0.8 }),
                theme::fade(self.pal.text_hi, alpha),
                Some(theme::fade(self.pal.text_hi, alpha * 0.45)),
            ),
            ButtonStyle::Default => (
                theme::fade(self.pal.well, alpha * if hovered { 2.4 } else { 1.6 }),
                theme::fade(self.pal.text_hi, alpha),
                Some(theme::fade(self.pal.edge, alpha)),
            ),
        };
        self.fill_rrect(r, rect, radius, fill);
        if let Some(edge) = edge {
            self.stroke_rrect(r, rect.inset(0.5, 0.5), radius - 0.5, 1.0, edge);
        }
        if hovered && matches!(style, ButtonStyle::Accent) {
            // A faint specular lift, still monochrome.
            self.fill_rrect(r, rect, radius, [1.0, 1.0, 1.0, alpha * 0.08]);
        }

        let cy = (rect.top + rect.bottom) * 0.5;
        let icon_size = 13.0;
        let icon_gap = if icon.is_some() { icon_size + 6.0 } else { 0.0 };
        let text_style = TextStyle {
            family: Some(family.to_string()),
            size: 10.5,
            weight: FontWeight::SemiBold,
            ..Default::default()
        };
        let measured = r.measure_text(label, &text_style, (rect.width() - 14.0).max(8.0));
        let label_w = measured
            .width
            .min((rect.width() - 16.0 - icon_gap).max(8.0));
        let start = (rect.left + rect.right) * 0.5 - (label_w + icon_gap) * 0.5;

        if let Some(kind) = icon {
            self.draw_plugin_icon(
                r,
                kind,
                Rect::new(
                    start,
                    cy - icon_size * 0.5,
                    start + icon_size,
                    cy + icon_size * 0.5,
                ),
                ink,
            );
        }
        let text_x = start + icon_gap;
        let text_y = cy - measured.height * 0.5;
        self.draw_text_styled(
            r,
            label,
            &text_style,
            Rect::new(
                text_x,
                text_y,
                text_x + label_w,
                text_y + measured.height + 4.0,
            ),
            ink,
        );
    }

    fn chip_width(&self, r: &mut dyn Renderer2D, family: &str, text: &str) -> f32 {
        let style = TextStyle {
            family: Some(family.to_string()),
            size: 9.0,
            weight: FontWeight::Bold,
            ..Default::default()
        };
        (r.measure_text(text, &style, 140.0).width + 16.0).clamp(24.0, 140.0)
    }

    fn paint_chip(&self, r: &mut dyn Renderer2D, family: &str, spec: ChipSpec<'_>) {
        let ChipSpec {
            text,
            rect,
            tone,
            alpha,
        } = spec;
        let (fill, ink, strength, bordered) = self.tone_face(tone);
        self.fill_rrect(r, rect, 4.0, theme::fade(fill, alpha * strength));
        if bordered {
            self.stroke_rrect(
                r,
                rect.inset(0.5, 0.5),
                3.5,
                1.0,
                theme::fade(self.pal.edge, alpha),
            );
        }
        let style = TextStyle {
            family: Some(family.to_string()),
            size: 9.0,
            weight: FontWeight::Bold,
            align: TextAlign::Center,
            valign: TextVAlign::Center,
            tracking: 0.3,
            ..Default::default()
        };
        self.draw_text_styled(r, text, &style, rect, theme::fade(ink, alpha));
    }

    /// A chip is monochrome: the tone picks a grayscale fill tier and its ink,
    /// never a hue. Tiers stay distinguishable on both Dark and Light because
    /// they are built from `text_hi`, `well` and `scrim`, which already flip
    /// with the theme.
    fn tone_face(&self, tone: BadgeTone) -> (Rgba, Rgba, f32, bool) {
        let ink = self.pal.text_hi;
        let tint = |alpha: f32| [ink[0], ink[1], ink[2], alpha];
        match tone {
            BadgeTone::Neutral => (self.pal.well, self.pal.text_mid, 2.0, true),
            BadgeTone::Accent => (tint(0.14), ink, 1.0, true),
            BadgeTone::Success => (tint(0.09), ink, 1.0, true),
            BadgeTone::Warning => (tint(0.20), ink, 1.0, true),
            BadgeTone::Danger => (tint(0.90), self.pal.scrim, 1.0, false),
        }
    }

    fn draw_plugin_icon(&self, r: &mut dyn Renderer2D, kind: IconKind, rect: Rect, color: Rgba) {
        icons::draw_icon(r, kind, rect, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct CountingRenderer {
        draws: usize,
        texts: usize,
    }

    impl Renderer2D for CountingRenderer {
        fn begin_frame(&mut self, _width: u32, _height: u32, _scale: f32) {}
        fn clear(&mut self, _color: Rgba) {}
        fn fill_rect(&mut self, _rect: Rect, _brush: &Brush) {
            self.draws += 1;
        }
        fn stroke_rect(&mut self, _rect: Rect, _stroke: StrokeStyle, _brush: &Brush) {
            self.draws += 1;
        }
        fn fill_rounded_rect(&mut self, _rect: Rect, _radius: f32, _brush: &Brush) {
            self.draws += 1;
        }
        fn stroke_rounded_rect(
            &mut self,
            _rect: Rect,
            _radius: f32,
            _stroke: StrokeStyle,
            _brush: &Brush,
        ) {
            self.draws += 1;
        }
        fn fill_ellipse(&mut self, _cx: f32, _cy: f32, _rx: f32, _ry: f32, _brush: &Brush) {
            self.draws += 1;
        }
        fn stroke_ellipse(
            &mut self,
            _cx: f32,
            _cy: f32,
            _rx: f32,
            _ry: f32,
            _stroke: StrokeStyle,
            _brush: &Brush,
        ) {
            self.draws += 1;
        }
        fn draw_line(&mut self, _a: Point, _b: Point, _stroke: StrokeStyle, _brush: &Brush) {
            self.draws += 1;
        }
        fn fill_path(&mut self, _path: &[PathCmd], _brush: &Brush) {
            self.draws += 1;
        }
        fn stroke_path(&mut self, _path: &[PathCmd], _stroke: StrokeStyle, _brush: &Brush) {
            self.draws += 1;
        }
        fn upload_image(&mut self, _id: ImageId, _data: &ImageData) {}
        fn evict_image(&mut self, _id: ImageId) {}
        fn draw_image(&mut self, _id: ImageId, _dst: Rect, _corner_radius: f32, _opacity: f32) {}
        fn push_clip_rect(&mut self, _rect: Rect) {}
        fn pop_clip_rect(&mut self) {}
        fn push_clip_path(&mut self, _path: &[PathCmd]) {}
        fn pop_clip_path(&mut self) {}
        fn push_opacity(&mut self, _alpha: f32) {}
        fn pop_opacity(&mut self) {}
        fn set_transform(&mut self, _matrix: [f32; 6]) {}
        fn reset_transform(&mut self) {}
        fn measure_text(&mut self, text: &str, style: &TextStyle, _max_width: f32) -> Size {
            Size::new(
                text.chars().count() as f32 * style.size * 0.55,
                style.size * 1.2,
            )
        }
        fn draw_text(&mut self, _text: &str, _style: &TextStyle, _rect: Rect, _color: Rgba) {
            self.texts += 1;
        }
        fn end_frame(&mut self) {}
    }

    fn plugin_id() -> PluginId {
        PluginId::parse("weather-demo").expect("valid id")
    }

    fn body() -> Rect {
        Rect::new(40.0, 40.0, 400.0, 260.0)
    }

    fn view<'a>(id: &'a PluginId, response: Option<&'a PluginResponse>) -> PluginSlideView<'a> {
        PluginSlideView {
            id,
            title: "Weather",
            icon: Some(IconKind::Sparkle),
            response,
            last_error: None,
            consecutive_failures: 0,
        }
    }

    fn pill_response() -> PluginResponse {
        PluginResponse {
            pill: Some(PluginPill {
                icon: Some("sparkle".to_string()),
                title: "Weather".to_string(),
                subtitle: Some("Istanbul".to_string()),
                badge: Some("21\u{00B0}".to_string()),
                accent: None,
            }),
            ..PluginResponse::default()
        }
    }

    fn panel_response(panel: Vec<WidgetNode>) -> PluginResponse {
        PluginResponse {
            status: Some(PluginStatus::Ok),
            panel,
            ..PluginResponse::default()
        }
    }

    fn every_widget() -> Vec<WidgetNode> {
        vec![
            WidgetNode::Heading {
                text: "System pulse".to_string(),
            },
            WidgetNode::Text {
                text: "Load is steady across every core and the root disk is quiet.".to_string(),
                muted: true,
            },
            WidgetNode::Row {
                gap: Some(10.0),
                children: vec![
                    WidgetNode::Metric {
                        label: "Load 1m".to_string(),
                        value: "0.42".to_string(),
                        unit: None,
                    },
                    WidgetNode::Metric {
                        label: "Disk /".to_string(),
                        value: "73".to_string(),
                        unit: Some("%".to_string()),
                    },
                ],
            },
            WidgetNode::Progress {
                label: "Root disk".to_string(),
                fraction: 0.73,
            },
            WidgetNode::Column {
                gap: Some(4.0),
                children: vec![
                    WidgetNode::Badge {
                        text: "Healthy".to_string(),
                        tone: BadgeTone::Success,
                    },
                    WidgetNode::Divider,
                    WidgetNode::Button {
                        id: "refresh".to_string(),
                        label: "Refresh".to_string(),
                        icon: Some("refresh".to_string()),
                        style: ButtonStyle::Accent,
                    },
                ],
            },
            WidgetNode::ListItem {
                title: "Istanbul".to_string(),
                subtitle: Some("Partly cloudy".to_string()),
                trailing: Some("21\u{00B0}".to_string()),
                action_id: Some("open-istanbul".to_string()),
            },
            WidgetNode::ListItem {
                title: "Ankara".to_string(),
                subtitle: None,
                trailing: None,
                action_id: None,
            },
        ]
    }

    #[test]
    fn pill_paints_icon_title_subtitle_and_badge() {
        let cfg = AppConfig::default();
        let id = plugin_id();
        let response = pill_response();
        let view = view(&id, Some(&response));
        let mut painter = Painter::new();
        let mut r = CountingRenderer::default();

        painter.paint_plugin_pill(&mut r, &cfg, Rect::new(0.0, 0.0, 300.0, 34.0), 1.0, &view);

        // Title, subtitle and the badge chip all have to be laid out.
        assert_eq!(r.texts, 3, "title + subtitle + badge");
        assert!(r.draws > 0, "the icon and the chip have to be painted");
    }

    #[test]
    fn pill_swaps_the_badge_for_a_monochrome_error_chip() {
        let cfg = AppConfig::default();
        let id = plugin_id();
        let response = pill_response();
        let base = view(&id, Some(&response));
        let failed = PluginSlideView {
            last_error: Some("timed out"),
            ..base
        };
        let mut painter = Painter::new();
        let mut r = CountingRenderer::default();

        painter.paint_plugin_pill(&mut r, &cfg, Rect::new(0.0, 0.0, 300.0, 34.0), 1.0, &failed);

        assert_eq!(r.texts, 3, "title + subtitle + error chip");
        assert!(r.draws > 0);
    }

    #[test]
    fn pod_paints_icon_label_and_progress() {
        let cfg = AppConfig::default();
        let pod = PluginPod {
            icon: Some("stats".to_string()),
            label: "0.42 load".to_string(),
            progress: Some(0.73),
            active: true,
        };
        let mut painter = Painter::new();
        let mut r = CountingRenderer::default();

        painter.paint_plugin_pod(&mut r, &cfg, Rect::new(0.0, 0.0, 160.0, 30.0), 1.0, &pod);

        assert_eq!(r.texts, 1, "one label");
        assert!(r.draws >= 3, "icon, track and fill");

        let idle = PluginPod {
            progress: None,
            active: false,
            ..pod.clone()
        };
        let mut quiet = CountingRenderer::default();
        painter.paint_plugin_pod(
            &mut quiet,
            &cfg,
            Rect::new(0.0, 0.0, 160.0, 30.0),
            1.0,
            &idle,
        );
        assert!(
            quiet.draws < r.draws,
            "the progress bars should not paint without a fraction"
        );
    }

    #[test]
    fn panel_paints_every_widget_variant() {
        let cfg = AppConfig::default();
        let id = plugin_id();
        let response = panel_response(every_widget());
        let view = view(&id, Some(&response));
        let mut painter = Painter::new();
        let mut r = CountingRenderer::default();

        painter.paint_plugin_panel(&mut r, &cfg, body(), 1.0, &view, None);

        // Heading, text, two metrics (label + value + unit), progress
        // (label + percentage), badge, button, two list rows, plus the header
        // title and its chip.
        assert!(r.texts >= 14, "painted only {} text runs", r.texts);
        assert!(r.draws >= 10, "painted only {} shapes", r.draws);
    }

    #[test]
    fn error_card_lays_out_retry_and_disable() {
        let cfg = AppConfig::default();
        let id = plugin_id();
        let response = panel_response(every_widget());
        let base = view(&id, Some(&response));
        let failed = PluginSlideView {
            last_error: Some("plugin wrote invalid JSON"),
            consecutive_failures: 3,
            ..base
        };

        let actions = layout_plugin_actions(body(), &failed);
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[0].1, RETRY_ACTION);
        assert_eq!(actions[1].1, DISABLE_ACTION);
        for (rect, _) in &actions {
            assert!(rect.left >= body().left && rect.left < rect.right);
            assert!(rect.top >= body().top && rect.bottom <= body().bottom);
        }
        assert!(
            actions[0].0.right <= actions[1].0.left,
            "Retry and Disable must not overlap"
        );

        let mut painter = Painter::new();
        let mut r = CountingRenderer::default();
        painter.paint_plugin_panel(&mut r, &cfg, body(), 1.0, &failed, Some(0));
        assert!(r.texts >= 5, "chip, count, message, two buttons");
        assert!(r.draws > 4, "card, chip and both button faces");
    }

    #[test]
    fn a_response_error_is_enough_to_show_the_card() {
        let id = plugin_id();
        let response = PluginResponse {
            status: Some(PluginStatus::error("rate limited")),
            panel: every_widget(),
            ..PluginResponse::default()
        };
        let view = view(&id, Some(&response));

        let actions = layout_plugin_actions(body(), &view);
        assert_eq!(
            actions
                .iter()
                .map(|(_, id)| id.as_str())
                .collect::<Vec<_>>(),
            [RETRY_ACTION, DISABLE_ACTION]
        );
    }

    #[test]
    fn layout_actions_follow_document_order_inside_the_body() {
        let id = plugin_id();
        let response = panel_response(vec![WidgetNode::Column {
            gap: Some(6.0),
            children: vec![
                WidgetNode::Button {
                    id: "refresh".to_string(),
                    label: "Refresh".to_string(),
                    icon: None,
                    style: ButtonStyle::Default,
                },
                WidgetNode::ListItem {
                    title: "Istanbul".to_string(),
                    subtitle: Some("Partly cloudy".to_string()),
                    trailing: None,
                    action_id: Some("open-istanbul".to_string()),
                },
                WidgetNode::ListItem {
                    title: "Ankara".to_string(),
                    subtitle: None,
                    trailing: None,
                    action_id: None,
                },
                WidgetNode::Row {
                    gap: Some(8.0),
                    children: vec![
                        WidgetNode::Button {
                            id: "left".to_string(),
                            label: "Left".to_string(),
                            icon: None,
                            style: ButtonStyle::Default,
                        },
                        WidgetNode::Button {
                            id: "right".to_string(),
                            label: "Right".to_string(),
                            icon: None,
                            style: ButtonStyle::Danger,
                        },
                    ],
                },
            ],
        }]);
        let view = view(&id, Some(&response));

        let actions = layout_plugin_actions(body(), &view);
        let ids: Vec<&str> = actions.iter().map(|(_, id)| id.as_str()).collect();
        assert_eq!(ids, ["refresh", "open-istanbul", "left", "right"]);

        for (rect, _) in &actions {
            assert!(rect.left >= body().left, "action starts left of the body");
            assert!(rect.right <= body().right, "action runs past the body");
            assert!(rect.top >= body().top, "action starts above the body");
            assert!(rect.bottom <= body().bottom, "action runs past the body");
        }

        assert!((actions[0].0.height() - BUTTON_H).abs() < 0.01);
        assert!((actions[1].0.height() - LIST_ITEM_TALL_H).abs() < 0.01);
        assert!(actions[0].0.bottom <= actions[1].0.top);

        let (left, right) = (actions[2].0, actions[3].0);
        assert!((left.top - right.top).abs() < 0.01, "a row shares a top");
        assert!(left.right <= right.left, "row columns must not overlap");
    }

    #[test]
    fn hover_lights_up_the_matching_button_only() {
        let cfg = AppConfig::default();
        let id = plugin_id();
        let response = panel_response(vec![WidgetNode::Column {
            gap: Some(6.0),
            children: vec![
                WidgetNode::Button {
                    id: "go".to_string(),
                    label: "Go".to_string(),
                    icon: None,
                    style: ButtonStyle::Accent,
                },
                WidgetNode::Button {
                    id: "stop".to_string(),
                    label: "Stop".to_string(),
                    icon: None,
                    style: ButtonStyle::Default,
                },
            ],
        }]);
        let view = view(&id, Some(&response));
        let mut painter = Painter::new();

        let mut plain = CountingRenderer::default();
        painter.paint_plugin_panel(&mut plain, &cfg, body(), 1.0, &view, None);

        let mut lit = CountingRenderer::default();
        painter.paint_plugin_panel(&mut lit, &cfg, body(), 1.0, &view, Some(0));
        assert!(
            lit.draws > plain.draws,
            "the accent button adds a highlight"
        );

        let mut unrelated = CountingRenderer::default();
        painter.paint_plugin_panel(&mut unrelated, &cfg, body(), 1.0, &view, Some(9));
        assert_eq!(
            unrelated.draws, plain.draws,
            "an index no widget owns changes nothing"
        );
    }

    #[test]
    fn an_unanswered_plugin_paints_the_waiting_placeholder() {
        let cfg = AppConfig::default();
        let id = plugin_id();
        let view = view(&id, None);
        let mut painter = Painter::new();
        let mut r = CountingRenderer::default();

        painter.paint_plugin_panel(&mut r, &cfg, body(), 1.0, &view, None);

        assert_eq!(r.texts, 2, "header title and the placeholder");
        assert!(layout_plugin_actions(body(), &view).is_empty());
    }

    #[test]
    fn every_badge_tone_paints() {
        let cfg = AppConfig::default();
        let id = plugin_id();
        let tones = [
            BadgeTone::Neutral,
            BadgeTone::Accent,
            BadgeTone::Success,
            BadgeTone::Warning,
            BadgeTone::Danger,
        ];
        let panel = tones
            .iter()
            .map(|tone| WidgetNode::Badge {
                text: "Chip".to_string(),
                tone: *tone,
            })
            .collect();
        let response = panel_response(panel);
        let view = view(&id, Some(&response));
        let mut painter = Painter::new();
        let mut r = CountingRenderer::default();

        painter.paint_plugin_panel(&mut r, &cfg, body(), 1.0, &view, None);

        assert!(r.texts >= 6, "header title plus five chips");
        assert!(r.draws >= 5, "five chip faces");
    }
}
