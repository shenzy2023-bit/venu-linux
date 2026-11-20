//! Core layout geometry and continuous scroll math for the screen-border
//! Edge Overlay marquee strips.

use crate::config::{AppConfig, EdgeSelection, PaddingConfig};

/// Which screen border an edge marquee strip occupies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Edge {
    Top,
    Right,
    Bottom,
    Left,
}

impl Edge {
    /// All four screen edges in clockwise order.
    pub const ALL: [Edge; 4] = [Edge::Top, Edge::Right, Edge::Bottom, Edge::Left];

    /// Whether this strip runs vertically along the left or right screen edge.
    pub const fn is_vertical(self) -> bool {
        matches!(self, Edge::Left | Edge::Right)
    }

    /// Whether this strip runs horizontally along the top or bottom screen edge.
    pub const fn is_horizontal(self) -> bool {
        !self.is_vertical()
    }
}

/// Logical screen rectangle for one edge marquee strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EdgeStripRect {
    pub edge: Edge,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Subset of [`AppConfig`] that determines which edge strips exist and how
/// their Wayland layer-shell surfaces are configured.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeLayoutKey {
    pub enabled: bool,
    pub edges: EdgeSelection,
    pub padding: PaddingConfig,
    pub thickness: u32,
    pub always_on_top: bool,
    pub click_through: bool,
}

impl EdgeLayoutKey {
    pub fn of(config: &AppConfig) -> Self {
        Self {
            enabled: config.overlay_enabled,
            edges: config.edges,
            padding: config.padding,
            thickness: config.thickness,
            always_on_top: config.always_on_top,
            click_through: config.click_through,
        }
    }
}

/// Compute the clamped logical rectangle for a single `edge` on a screen of
/// size `screen_w x screen_h`.
pub fn compute_strip_rect(
    edge: Edge,
    screen_w: u32,
    screen_h: u32,
    padding: PaddingConfig,
    thickness: u32,
) -> EdgeStripRect {
    let sw = screen_w.max(1);
    let sh = screen_h.max(1);

    let (x, y, width, height) = match edge {
        Edge::Top => {
            let thick = thickness.clamp(1, sh);
            let x = (padding.left as i32).clamp(0, sw as i32 - 1);
            let y = (padding.top as i32).clamp(0, sh as i32 - thick as i32);
            let w = (sw as i32 - padding.left as i32 - padding.right as i32).max(1) as u32;
            (x, y, w, thick)
        }
        Edge::Bottom => {
            let thick = thickness.clamp(1, sh);
            let x = (padding.left as i32).clamp(0, sw as i32 - 1);
            let y = (sh as i32 - padding.bottom as i32 - thick as i32).max(0);
            let w = (sw as i32 - padding.left as i32 - padding.right as i32).max(1) as u32;
            (x, y, w, thick)
        }
        Edge::Left => {
            let thick = thickness.clamp(1, sw);
            let x = (padding.left as i32).clamp(0, sw as i32 - thick as i32);
            let y = (padding.top as i32).clamp(0, sh as i32 - 1);
            let h = (sh as i32 - padding.top as i32 - padding.bottom as i32).max(1) as u32;
            (x, y, thick, h)
        }
        Edge::Right => {
            let thick = thickness.clamp(1, sw);
            let x = (sw as i32 - padding.right as i32 - thick as i32).max(0);
            let y = (padding.top as i32).clamp(0, sh as i32 - 1);
            let h = (sh as i32 - padding.top as i32 - padding.bottom as i32).max(1) as u32;
            (x, y, thick, h)
        }
    };

    EdgeStripRect {
        edge,
        x,
        y,
        width,
        height,
    }
}

/// Compute all active strip rectangles for `config` on a screen of size
/// `screen_w x screen_h`. Returns an empty list when `overlay_enabled` is
/// false, no edges are selected, or the screen size is zero.
pub fn compute_strip_rects(config: &AppConfig, screen_w: u32, screen_h: u32) -> Vec<EdgeStripRect> {
    if !config.overlay_enabled || screen_w == 0 || screen_h == 0 {
        return Vec::new();
    }

    let mut rects = Vec::new();
    for edge in Edge::ALL {
        let active = match edge {
            Edge::Top => config.edges.top,
            Edge::Right => config.edges.right,
            Edge::Bottom => config.edges.bottom,
            Edge::Left => config.edges.left,
        };
        if active {
            rects.push(compute_strip_rect(
                edge,
                screen_w,
                screen_h,
                config.padding,
                config.thickness,
            ));
        }
    }
    rects
}

/// Wrap `offset` into `[0, cycle_width)` so continuous scrolling never drifts or
/// overflows floating-point precision.
pub fn wrap_scroll_offset(offset: f32, cycle_width: f32) -> f32 {
    if !offset.is_finite() {
        return 0.0;
    }
    let period = if cycle_width > 0.0 && cycle_width.is_finite() {
        cycle_width
    } else {
        100_000.0
    };
    let wrapped = offset.rem_euclid(period);
    if wrapped >= period {
        0.0
    } else {
        wrapped
    }
}

/// Advance the continuous marquee scroll offset by `dt` seconds.
pub fn advance_scroll_offset(
    offset: f32,
    speed: f32,
    reverse: bool,
    dt: f32,
    cycle_width: f32,
) -> f32 {
    let signed_speed = if reverse { -speed } else { speed };
    let next = offset + signed_speed * dt.max(0.0);
    wrap_scroll_offset(next, cycle_width)
}

/// Build the single phrase + trailing spaces unit used for marquee measurement.
pub fn phrase_unit(text: &str, phrase_spacing: u32) -> String {
    let spacing = " ".repeat(phrase_spacing as usize);
    format!("{text}{spacing}")
}

/// Repeat `phrase_unit` enough times to cover `extent` plus extra buffer for
/// seamless wrapping.
pub fn repeated_phrase(text: &str, phrase_spacing: u32, single_width: f32, extent: f32) -> String {
    let unit = phrase_unit(text, phrase_spacing);
    let repeat_count = if single_width > 1.0 && single_width.is_finite() {
        ((extent.max(0.0) / single_width).ceil() as usize + 2).max(2)
    } else {
        2
    };
    unit.repeat(repeat_count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_rects_cover_all_four_edges_with_padding_and_thickness() {
        let cfg = AppConfig {
            overlay_enabled: true,
            edges: EdgeSelection {
                top: true,
                right: true,
                bottom: true,
                left: true,
            },
            padding: PaddingConfig {
                top: 10,
                right: 20,
                bottom: 30,
                left: 40,
            },
            thickness: 36,
            ..Default::default()
        };

        let rects = compute_strip_rects(&cfg, 1920, 1080);
        assert_eq!(rects.len(), 4);

        assert_eq!(
            rects[0],
            EdgeStripRect {
                edge: Edge::Top,
                x: 40,
                y: 10,
                width: 1920 - 40 - 20,
                height: 36,
            }
        );
        assert_eq!(
            rects[1],
            EdgeStripRect {
                edge: Edge::Right,
                x: 1920 - 20 - 36,
                y: 10,
                width: 36,
                height: 1080 - 10 - 30,
            }
        );
        assert_eq!(
            rects[2],
            EdgeStripRect {
                edge: Edge::Bottom,
                x: 40,
                y: 1080 - 30 - 36,
                width: 1920 - 40 - 20,
                height: 36,
            }
        );
        assert_eq!(
            rects[3],
            EdgeStripRect {
                edge: Edge::Left,
                x: 40,
                y: 10,
                width: 36,
                height: 1080 - 10 - 30,
            }
        );
    }

    #[test]
    fn padding_and_thickness_are_clamped_safely() {
        let rect_zero = compute_strip_rect(
            Edge::Top,
            800,
            600,
            PaddingConfig {
                top: 2000,
                right: 2000,
                bottom: 2000,
                left: 2000,
            },
            0,
        );
        assert_eq!(rect_zero.width, 1);
        assert_eq!(rect_zero.height, 1);
        assert!(rect_zero.x >= 0 && rect_zero.x < 800);
        assert!(rect_zero.y >= 0 && rect_zero.y < 600);

        let rect_huge_thick =
            compute_strip_rect(Edge::Right, 800, 600, PaddingConfig::default(), 5000);
        assert_eq!(rect_huge_thick.width, 800);
        assert_eq!(rect_huge_thick.height, 600);
        assert_eq!(rect_huge_thick.x, 0);
    }

    #[test]
    fn disabled_overlay_returns_empty_list() {
        let mut cfg = AppConfig {
            overlay_enabled: false,
            edges: EdgeSelection {
                top: true,
                right: true,
                bottom: true,
                left: true,
            },
            ..Default::default()
        };
        assert!(compute_strip_rects(&cfg, 1920, 1080).is_empty());

        cfg.overlay_enabled = true;
        cfg.edges = EdgeSelection::default();
        assert!(compute_strip_rects(&cfg, 1920, 1080).is_empty());
    }

    #[test]
    fn scroll_offset_wraps_forward_and_reverse() {
        let cycle = 250.0;
        let forward = advance_scroll_offset(240.0, 100.0, false, 0.25, cycle);
        assert!((forward - 15.0).abs() < 1e-4, "got {forward}");

        let reverse = advance_scroll_offset(10.0, 100.0, true, 0.25, cycle);
        assert!((reverse - 235.0).abs() < 1e-4, "got {reverse}");

        // Zero cycle_width falls back safely without NaN.
        let fallback = advance_scroll_offset(10.0, 50.0, true, 1.0, 0.0);
        assert!(fallback.is_finite() && fallback >= 0.0);
    }
}
