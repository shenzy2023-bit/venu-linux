//! Platform-independent geometric vector icons for the notch UI.
//!
//! Replaces Windows-only Segoe Fluent Icons / Segoe MDL2 Assets PUA glyphs
//! (`\u{E...}` / `\u{F...}`) with crisp vector primitives drawn through
//! [`Renderer2D`] at any scale/DPI.

use std::f32::consts::PI;

use crate::notch::layout::Rect;
use crate::notch::theme::Rgba;
use crate::platform::{Brush, PathCmd, Point, Renderer2D, StrokeStyle};

/// Semantic icon kinds used across the notch, panels, and context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconKind {
    MicOn,
    MicOff,
    SoundOn,
    SoundOff,
    Moon,
    KeepAwake,
    Settings,
    Pin,
    Unpin,
    Pointer,
    ChevronLeft,
    ChevronRight,
    Close,
    Power,
    OpenExternal,
    Copy,
    Link,
    Folder,
    File,
    Trash,
    Add,
    Clipboard,
    PrevTrack,
    NextTrack,
    Play,
    Pause,
    MusicNote,
    Refresh,
    Bell,
    Clock,
    Calendar,
    Timer,
    Stats,
    Sparkle,
    Check,
}

impl IconKind {
    /// The canonical name of this icon: lowercase kebab-case, the spelling a
    /// plugin manifest or widget node uses to ask for it.
    pub const fn name(self) -> &'static str {
        match self {
            Self::MicOn => "mic-on",
            Self::MicOff => "mic-off",
            Self::SoundOn => "sound-on",
            Self::SoundOff => "sound-off",
            Self::Moon => "moon",
            Self::KeepAwake => "keep-awake",
            Self::Settings => "settings",
            Self::Pin => "pin",
            Self::Unpin => "unpin",
            Self::Pointer => "pointer",
            Self::ChevronLeft => "chevron-left",
            Self::ChevronRight => "chevron-right",
            Self::Close => "close",
            Self::Power => "power",
            Self::OpenExternal => "open-external",
            Self::Copy => "copy",
            Self::Link => "link",
            Self::Folder => "folder",
            Self::File => "file",
            Self::Trash => "trash",
            Self::Add => "add",
            Self::Clipboard => "clipboard",
            Self::PrevTrack => "prev-track",
            Self::NextTrack => "next-track",
            Self::Play => "play",
            Self::Pause => "pause",
            Self::MusicNote => "music-note",
            Self::Refresh => "refresh",
            Self::Bell => "bell",
            Self::Clock => "clock",
            Self::Calendar => "calendar",
            Self::Timer => "timer",
            Self::Stats => "stats",
            Self::Sparkle => "sparkle",
            Self::Check => "check",
        }
    }

    /// Map a name — lowercase kebab-case (`"mic-on"`), snake_case
    /// (`"mic_on"`) or any casing of either — to its semantic [`IconKind`].
    /// Surrounding whitespace is ignored. Unknown names yield `None`, so a
    /// plugin can ask for an icon this build does not draw and get nothing
    /// rather than an error.
    pub fn from_name(name: &str) -> Option<Self> {
        let normalised = name.trim().to_ascii_lowercase().replace('_', "-");
        Some(match normalised.as_str() {
            "mic-on" => Self::MicOn,
            "mic-off" => Self::MicOff,
            "sound-on" => Self::SoundOn,
            "sound-off" => Self::SoundOff,
            "moon" => Self::Moon,
            "keep-awake" => Self::KeepAwake,
            "settings" => Self::Settings,
            "pin" => Self::Pin,
            "unpin" => Self::Unpin,
            "pointer" => Self::Pointer,
            "chevron-left" => Self::ChevronLeft,
            "chevron-right" => Self::ChevronRight,
            "close" => Self::Close,
            "power" => Self::Power,
            "open-external" => Self::OpenExternal,
            "copy" => Self::Copy,
            "link" => Self::Link,
            "folder" => Self::Folder,
            "file" => Self::File,
            "trash" => Self::Trash,
            "add" => Self::Add,
            "clipboard" => Self::Clipboard,
            "prev-track" => Self::PrevTrack,
            "next-track" => Self::NextTrack,
            "play" => Self::Play,
            "pause" => Self::Pause,
            "music-note" => Self::MusicNote,
            "refresh" => Self::Refresh,
            "bell" => Self::Bell,
            "clock" => Self::Clock,
            "calendar" => Self::Calendar,
            "timer" => Self::Timer,
            "stats" => Self::Stats,
            "sparkle" => Self::Sparkle,
            "check" => Self::Check,
            _ => return None,
        })
    }

    /// Map a Segoe Fluent Icons / Segoe MDL2 Assets PUA glyph string to its
    /// semantic [`IconKind`], if known.
    pub fn from_pua(glyph: &str) -> Option<Self> {
        match glyph {
            "\u{E720}" => Some(Self::MicOn),
            "\u{EC54}" => Some(Self::MicOff),
            "\u{E767}" => Some(Self::SoundOn),
            "\u{E74F}" => Some(Self::SoundOff),
            "\u{E708}" => Some(Self::Moon),
            "\u{E890}" => Some(Self::KeepAwake),
            "\u{E713}" => Some(Self::Settings),
            "\u{E718}" => Some(Self::Pin),
            "\u{E77A}" => Some(Self::Unpin),
            "\u{E7C9}" => Some(Self::Pointer),
            "\u{E76B}" => Some(Self::ChevronLeft),
            "\u{E76C}" => Some(Self::ChevronRight),
            "\u{E8BB}" => Some(Self::Close),
            "\u{E7E8}" => Some(Self::Power),
            "\u{E8A7}" => Some(Self::OpenExternal),
            "\u{E8C8}" => Some(Self::Copy),
            "\u{E71B}" => Some(Self::Link),
            "\u{E838}" => Some(Self::Folder),
            "\u{E8A5}" => Some(Self::File),
            "\u{E74D}" => Some(Self::Trash),
            "\u{E710}" => Some(Self::Add),
            "\u{E77F}" => Some(Self::Clipboard),
            "\u{E892}" => Some(Self::PrevTrack),
            "\u{E893}" => Some(Self::NextTrack),
            "\u{E768}" => Some(Self::Play),
            "\u{E769}" => Some(Self::Pause),
            "\u{E8D6}" => Some(Self::MusicNote),
            "\u{E72C}" => Some(Self::Refresh),
            "\u{EA8F}" => Some(Self::Bell),
            "\u{E823}" => Some(Self::Clock),
            "\u{E787}" => Some(Self::Calendar),
            "\u{E916}" => Some(Self::Timer),
            "\u{E73E}" => Some(Self::Check),
            _ => None,
        }
    }
}

/// Draw a PUA glyph string as a vector icon if it is a known icon codepoint.
/// Returns `true` if drawn, `false` if the caller should fall back to text.
pub fn draw_pua(r: &mut dyn Renderer2D, glyph: &str, rect: Rect, color: Rgba) -> bool {
    let Some(kind) = IconKind::from_pua(glyph) else {
        return false;
    };
    draw_icon(r, kind, rect, color);
    true
}

/// Draw `kind` centered inside `rect` using `color`.
pub fn draw_icon(r: &mut dyn Renderer2D, kind: IconKind, rect: Rect, color: Rgba) {
    let cx = (rect.left + rect.right) * 0.5;
    let cy = (rect.top + rect.bottom) * 0.5;
    let size = (rect.right - rect.left)
        .min(rect.bottom - rect.top)
        .max(1.0);
    let u = size * 0.5;
    let sw = (size * 0.105).clamp(1.15, 2.2);
    let ctx = IconCtx {
        cx,
        cy,
        u,
        sw,
        stroke: StrokeStyle::rounded(sw),
        brush: Brush::Solid(color),
    };

    match kind {
        IconKind::MicOn => draw_mic(r, &ctx, false),
        IconKind::MicOff => draw_mic(r, &ctx, true),
        IconKind::SoundOn => draw_sound(r, &ctx, true),
        IconKind::SoundOff => draw_sound(r, &ctx, false),
        IconKind::Moon => draw_moon(r, &ctx),
        IconKind::KeepAwake => draw_sun(r, &ctx),
        IconKind::Settings => draw_settings(r, &ctx),
        IconKind::Pin => draw_pin(r, &ctx, false),
        IconKind::Unpin => draw_pin(r, &ctx, true),
        IconKind::Pointer => draw_pointer(r, &ctx),
        IconKind::ChevronLeft => draw_chevron(r, &ctx, -1.0),
        IconKind::ChevronRight => draw_chevron(r, &ctx, 1.0),
        IconKind::Close => draw_close(r, &ctx),
        IconKind::Power => draw_power(r, &ctx),
        IconKind::OpenExternal => draw_open_external(r, &ctx),
        IconKind::Copy => draw_copy(r, &ctx),
        IconKind::Link => draw_link(r, &ctx),
        IconKind::Folder => draw_folder(r, &ctx),
        IconKind::File => draw_file(r, &ctx),
        IconKind::Trash => draw_trash(r, &ctx),
        IconKind::Add => draw_add(r, &ctx),
        IconKind::Clipboard => draw_clipboard(r, &ctx),
        IconKind::PrevTrack => draw_track_skip(r, &ctx, -1.0),
        IconKind::NextTrack => draw_track_skip(r, &ctx, 1.0),
        IconKind::Play => draw_play(r, &ctx),
        IconKind::Pause => draw_pause(r, &ctx),
        IconKind::MusicNote => draw_music_note(r, &ctx),
        IconKind::Refresh => draw_refresh(r, &ctx),
        IconKind::Bell => draw_bell(r, &ctx),
        IconKind::Clock => draw_clock(r, &ctx),
        IconKind::Calendar => draw_calendar(r, &ctx),
        IconKind::Timer => draw_timer(r, &ctx),
        IconKind::Stats => draw_stats(r, &ctx),
        IconKind::Sparkle => draw_sparkle(r, &ctx),
        IconKind::Check => draw_check(r, &ctx),
    }
}

struct IconCtx {
    cx: f32,
    cy: f32,
    u: f32,
    sw: f32,
    stroke: StrokeStyle,
    brush: Brush,
}

impl IconCtx {
    fn pt(&self, dx: f32, dy: f32) -> Point {
        Point::new(self.cx + dx * self.u, self.cy + dy * self.u)
    }

    fn rect(&self, left: f32, top: f32, right: f32, bottom: f32) -> Rect {
        Rect::new(
            self.cx + left * self.u,
            self.cy + top * self.u,
            self.cx + right * self.u,
            self.cy + bottom * self.u,
        )
    }

    fn line(&self, r: &mut dyn Renderer2D, x1: f32, y1: f32, x2: f32, y2: f32) {
        r.draw_line(self.pt(x1, y1), self.pt(x2, y2), self.stroke, &self.brush);
    }

    fn arc_cmds(
        &self,
        cmds: &mut Vec<PathCmd>,
        center: (f32, f32),
        radii: (f32, f32),
        angles: (f32, f32),
        steps: usize,
        move_first: bool,
    ) {
        let (acx, acy) = center;
        let (rx, ry) = radii;
        let (start_rad, end_rad) = angles;
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let a = start_rad + (end_rad - start_rad) * t;
            let p = self.pt(acx + rx * a.cos(), acy + ry * a.sin());
            if i == 0 && move_first {
                cmds.push(PathCmd::MoveTo(p.x, p.y));
            } else {
                cmds.push(PathCmd::LineTo(p.x, p.y));
            }
        }
    }
}

fn draw_mic(r: &mut dyn Renderer2D, c: &IconCtx, muted: bool) {
    // Capsule body.
    r.stroke_rounded_rect(
        c.rect(-0.22, -0.74, 0.22, 0.14),
        0.22 * c.u,
        c.stroke,
        &c.brush,
    );
    // Cradle U-arc.
    let mut cmds = Vec::with_capacity(14);
    c.arc_cmds(&mut cmds, (0.0, -0.06), (0.44, 0.42), (0.0, PI), 10, true);
    r.stroke_path(&cmds, c.stroke, &c.brush);
    // Stand & base.
    c.line(r, 0.0, 0.36, 0.0, 0.70);
    c.line(r, -0.26, 0.70, 0.26, 0.70);
    if muted {
        c.line(r, -0.68, -0.68, 0.68, 0.68);
    }
}

fn draw_sound(r: &mut dyn Renderer2D, c: &IconCtx, on: bool) {
    let p0 = c.pt(-0.70, -0.22);
    let p1 = c.pt(-0.36, -0.22);
    let p2 = c.pt(0.06, -0.58);
    let p3 = c.pt(0.06, 0.58);
    let p4 = c.pt(-0.36, 0.22);
    let p5 = c.pt(-0.70, 0.22);
    r.stroke_path(
        &[
            PathCmd::MoveTo(p0.x, p0.y),
            PathCmd::LineTo(p1.x, p1.y),
            PathCmd::LineTo(p2.x, p2.y),
            PathCmd::LineTo(p3.x, p3.y),
            PathCmd::LineTo(p4.x, p4.y),
            PathCmd::LineTo(p5.x, p5.y),
            PathCmd::Close,
        ],
        c.stroke,
        &c.brush,
    );
    if on {
        let mut inner = Vec::with_capacity(8);
        c.arc_cmds(
            &mut inner,
            (0.12, 0.0),
            (0.28, 0.34),
            (-0.95, 0.95),
            6,
            true,
        );
        r.stroke_path(&inner, c.stroke, &c.brush);
        let mut outer = Vec::with_capacity(10);
        c.arc_cmds(
            &mut outer,
            (0.12, 0.0),
            (0.54, 0.60),
            (-0.95, 0.95),
            8,
            true,
        );
        r.stroke_path(&outer, c.stroke, &c.brush);
    } else {
        c.line(r, 0.32, -0.24, 0.72, 0.24);
        c.line(r, 0.72, -0.24, 0.32, 0.24);
    }
}

fn draw_moon(r: &mut dyn Renderer2D, c: &IconCtx) {
    let mut cmds = Vec::with_capacity(28);
    // Outer crescent arc: top-right, around the left, to bottom-right.
    c.arc_cmds(
        &mut cmds,
        (0.04, 0.0),
        (0.64, 0.64),
        (-PI * 0.38, -PI * 1.62),
        14,
        true,
    );
    // Inner concave arc: bottom-right, curving left (through angle PI), to top-right.
    c.arc_cmds(
        &mut cmds,
        (0.48, 0.0),
        (0.62, 0.62),
        (PI * 0.60, PI * 1.40),
        12,
        false,
    );
    cmds.push(PathCmd::Close);
    r.stroke_path(&cmds, c.stroke, &c.brush);
}

fn draw_sun(r: &mut dyn Renderer2D, c: &IconCtx) {
    r.stroke_ellipse(c.cx, c.cy, 0.34 * c.u, 0.34 * c.u, c.stroke, &c.brush);
    for i in 0..8 {
        let a = i as f32 * PI * 0.25;
        let (ca, sa) = (a.cos(), a.sin());
        c.line(r, ca * 0.54, sa * 0.54, ca * 0.76, sa * 0.76);
    }
}

fn draw_settings(r: &mut dyn Renderer2D, c: &IconCtx) {
    r.stroke_ellipse(c.cx, c.cy, 0.22 * c.u, 0.22 * c.u, c.stroke, &c.brush);
    r.stroke_ellipse(c.cx, c.cy, 0.48 * c.u, 0.48 * c.u, c.stroke, &c.brush);
    for i in 0..8 {
        let a = i as f32 * PI * 0.25;
        let (ca, sa) = (a.cos(), a.sin());
        c.line(r, ca * 0.52, sa * 0.52, ca * 0.74, sa * 0.74);
    }
}

fn draw_pin(r: &mut dyn Renderer2D, c: &IconCtx, unpin: bool) {
    c.line(r, -0.34, -0.68, 0.34, -0.68);
    let p0 = c.pt(-0.22, -0.68);
    let p1 = c.pt(-0.22, -0.18);
    let p2 = c.pt(-0.42, 0.16);
    let p3 = c.pt(0.42, 0.16);
    let p4 = c.pt(0.22, -0.18);
    let p5 = c.pt(0.22, -0.68);
    r.stroke_path(
        &[
            PathCmd::MoveTo(p0.x, p0.y),
            PathCmd::LineTo(p1.x, p1.y),
            PathCmd::LineTo(p2.x, p2.y),
            PathCmd::LineTo(p3.x, p3.y),
            PathCmd::LineTo(p4.x, p4.y),
            PathCmd::LineTo(p5.x, p5.y),
        ],
        c.stroke,
        &c.brush,
    );
    c.line(r, 0.0, 0.16, 0.0, 0.74);
    if unpin {
        c.line(r, -0.68, -0.68, 0.68, 0.68);
    }
}

fn draw_pointer(r: &mut dyn Renderer2D, c: &IconCtx) {
    let pts = [
        c.pt(-0.36, -0.70),
        c.pt(-0.36, 0.48),
        c.pt(-0.08, 0.22),
        c.pt(0.14, 0.70),
        c.pt(0.30, 0.62),
        c.pt(0.08, 0.14),
        c.pt(0.46, 0.14),
    ];
    r.stroke_path(
        &[
            PathCmd::MoveTo(pts[0].x, pts[0].y),
            PathCmd::LineTo(pts[1].x, pts[1].y),
            PathCmd::LineTo(pts[2].x, pts[2].y),
            PathCmd::LineTo(pts[3].x, pts[3].y),
            PathCmd::LineTo(pts[4].x, pts[4].y),
            PathCmd::LineTo(pts[5].x, pts[5].y),
            PathCmd::LineTo(pts[6].x, pts[6].y),
            PathCmd::Close,
        ],
        c.stroke,
        &c.brush,
    );
}

fn draw_chevron(r: &mut dyn Renderer2D, c: &IconCtx, dir: f32) {
    let p0 = c.pt(-0.22 * dir, -0.48);
    let p1 = c.pt(0.26 * dir, 0.0);
    let p2 = c.pt(-0.22 * dir, 0.48);
    r.stroke_path(
        &[
            PathCmd::MoveTo(p0.x, p0.y),
            PathCmd::LineTo(p1.x, p1.y),
            PathCmd::LineTo(p2.x, p2.y),
        ],
        c.stroke,
        &c.brush,
    );
}

fn draw_close(r: &mut dyn Renderer2D, c: &IconCtx) {
    c.line(r, -0.48, -0.48, 0.48, 0.48);
    c.line(r, 0.48, -0.48, -0.48, 0.48);
}

fn draw_power(r: &mut dyn Renderer2D, c: &IconCtx) {
    let mut cmds = Vec::with_capacity(18);
    c.arc_cmds(
        &mut cmds,
        (0.0, 0.06),
        (0.58, 0.58),
        (-PI * 0.30, PI * 1.30),
        16,
        true,
    );
    r.stroke_path(&cmds, c.stroke, &c.brush);
    c.line(r, 0.0, -0.72, 0.0, -0.10);
}

fn draw_open_external(r: &mut dyn Renderer2D, c: &IconCtx) {
    let p0 = c.pt(-0.08, -0.58);
    let p1 = c.pt(-0.62, -0.58);
    let p2 = c.pt(-0.62, 0.62);
    let p3 = c.pt(0.58, 0.62);
    let p4 = c.pt(0.58, 0.08);
    r.stroke_path(
        &[
            PathCmd::MoveTo(p0.x, p0.y),
            PathCmd::LineTo(p1.x, p1.y),
            PathCmd::LineTo(p2.x, p2.y),
            PathCmd::LineTo(p3.x, p3.y),
            PathCmd::LineTo(p4.x, p4.y),
        ],
        c.stroke,
        &c.brush,
    );
    c.line(r, -0.02, 0.02, 0.64, -0.64);
    let a0 = c.pt(0.18, -0.64);
    let a1 = c.pt(0.64, -0.64);
    let a2 = c.pt(0.64, -0.18);
    r.stroke_path(
        &[
            PathCmd::MoveTo(a0.x, a0.y),
            PathCmd::LineTo(a1.x, a1.y),
            PathCmd::LineTo(a2.x, a2.y),
        ],
        c.stroke,
        &c.brush,
    );
}

fn draw_copy(r: &mut dyn Renderer2D, c: &IconCtx) {
    r.stroke_rounded_rect(
        c.rect(-0.58, -0.34, 0.24, 0.64),
        0.14 * c.u,
        c.stroke,
        &c.brush,
    );
    let p0 = c.pt(-0.24, -0.34);
    let p1 = c.pt(-0.24, -0.64);
    let p2 = c.pt(0.58, -0.64);
    let p3 = c.pt(0.58, 0.34);
    let p4 = c.pt(0.24, 0.34);
    r.stroke_path(
        &[
            PathCmd::MoveTo(p0.x, p0.y),
            PathCmd::LineTo(p1.x, p1.y),
            PathCmd::LineTo(p2.x, p2.y),
            PathCmd::LineTo(p3.x, p3.y),
            PathCmd::LineTo(p4.x, p4.y),
        ],
        c.stroke,
        &c.brush,
    );
}

fn draw_link(r: &mut dyn Renderer2D, c: &IconCtx) {
    let mut left = Vec::with_capacity(14);
    c.arc_cmds(
        &mut left,
        (-0.34, 0.0),
        (0.34, 0.32),
        (PI * 0.45, PI * 1.55),
        10,
        true,
    );
    r.stroke_path(&left, c.stroke, &c.brush);
    c.line(r, -0.34, -0.32, 0.02, -0.32);
    c.line(r, -0.34, 0.32, 0.02, 0.32);

    let mut right = Vec::with_capacity(14);
    c.arc_cmds(
        &mut right,
        (0.34, 0.0),
        (0.34, 0.32),
        (-PI * 0.55, PI * 0.55),
        10,
        true,
    );
    r.stroke_path(&right, c.stroke, &c.brush);
    c.line(r, -0.02, -0.32, 0.34, -0.32);
    c.line(r, -0.02, 0.32, 0.34, 0.32);
}

fn draw_folder(r: &mut dyn Renderer2D, c: &IconCtx) {
    let pts = [
        c.pt(-0.70, -0.52),
        c.pt(-0.16, -0.52),
        c.pt(0.02, -0.32),
        c.pt(0.70, -0.32),
        c.pt(0.70, 0.56),
        c.pt(-0.70, 0.56),
    ];
    r.stroke_path(
        &[
            PathCmd::MoveTo(pts[0].x, pts[0].y),
            PathCmd::LineTo(pts[1].x, pts[1].y),
            PathCmd::LineTo(pts[2].x, pts[2].y),
            PathCmd::LineTo(pts[3].x, pts[3].y),
            PathCmd::LineTo(pts[4].x, pts[4].y),
            PathCmd::LineTo(pts[5].x, pts[5].y),
            PathCmd::Close,
        ],
        c.stroke,
        &c.brush,
    );
}

fn draw_file(r: &mut dyn Renderer2D, c: &IconCtx) {
    let pts = [
        c.pt(-0.50, -0.68),
        c.pt(0.14, -0.68),
        c.pt(0.50, -0.32),
        c.pt(0.50, 0.68),
        c.pt(-0.50, 0.68),
    ];
    r.stroke_path(
        &[
            PathCmd::MoveTo(pts[0].x, pts[0].y),
            PathCmd::LineTo(pts[1].x, pts[1].y),
            PathCmd::LineTo(pts[2].x, pts[2].y),
            PathCmd::LineTo(pts[3].x, pts[3].y),
            PathCmd::LineTo(pts[4].x, pts[4].y),
            PathCmd::Close,
        ],
        c.stroke,
        &c.brush,
    );
    let f0 = c.pt(0.14, -0.68);
    let f1 = c.pt(0.14, -0.32);
    let f2 = c.pt(0.50, -0.32);
    r.stroke_path(
        &[
            PathCmd::MoveTo(f0.x, f0.y),
            PathCmd::LineTo(f1.x, f1.y),
            PathCmd::LineTo(f2.x, f2.y),
        ],
        c.stroke,
        &c.brush,
    );
}

fn draw_trash(r: &mut dyn Renderer2D, c: &IconCtx) {
    // Lid + handle.
    c.line(r, -0.58, -0.44, 0.58, -0.44);
    c.line(r, -0.20, -0.68, 0.20, -0.68);
    c.line(r, -0.20, -0.68, -0.24, -0.44);
    c.line(r, 0.20, -0.68, 0.24, -0.44);
    // Bin body.
    let b0 = c.pt(-0.46, -0.44);
    let b1 = c.pt(-0.38, 0.66);
    let b2 = c.pt(0.38, 0.66);
    let b3 = c.pt(0.46, -0.44);
    r.stroke_path(
        &[
            PathCmd::MoveTo(b0.x, b0.y),
            PathCmd::LineTo(b1.x, b1.y),
            PathCmd::LineTo(b2.x, b2.y),
            PathCmd::LineTo(b3.x, b3.y),
        ],
        c.stroke,
        &c.brush,
    );
    c.line(r, -0.14, -0.18, -0.12, 0.42);
    c.line(r, 0.14, -0.18, 0.12, 0.42);
}

fn draw_add(r: &mut dyn Renderer2D, c: &IconCtx) {
    c.line(r, -0.52, 0.0, 0.52, 0.0);
    c.line(r, 0.0, -0.52, 0.0, 0.52);
}

fn draw_clipboard(r: &mut dyn Renderer2D, c: &IconCtx) {
    // Board outline.
    let p0 = c.pt(-0.24, -0.54);
    let p1 = c.pt(-0.54, -0.54);
    let p2 = c.pt(-0.54, 0.70);
    let p3 = c.pt(0.54, 0.70);
    let p4 = c.pt(0.54, -0.54);
    let p5 = c.pt(0.24, -0.54);
    r.stroke_path(
        &[
            PathCmd::MoveTo(p0.x, p0.y),
            PathCmd::LineTo(p1.x, p1.y),
            PathCmd::LineTo(p2.x, p2.y),
            PathCmd::LineTo(p3.x, p3.y),
            PathCmd::LineTo(p4.x, p4.y),
            PathCmd::LineTo(p5.x, p5.y),
        ],
        c.stroke,
        &c.brush,
    );
    // Top clip.
    r.stroke_rounded_rect(
        c.rect(-0.24, -0.72, 0.24, -0.40),
        0.10 * c.u,
        c.stroke,
        &c.brush,
    );
    // Content lines.
    c.line(r, -0.26, -0.04, 0.26, -0.04);
    c.line(r, -0.26, 0.28, 0.16, 0.28);
}

fn draw_track_skip(r: &mut dyn Renderer2D, c: &IconCtx, dir: f32) {
    let p0 = c.pt(-0.46 * dir, -0.46);
    let p1 = c.pt(0.32 * dir, 0.0);
    let p2 = c.pt(-0.46 * dir, 0.46);
    r.fill_path(
        &[
            PathCmd::MoveTo(p0.x, p0.y),
            PathCmd::LineTo(p1.x, p1.y),
            PathCmd::LineTo(p2.x, p2.y),
            PathCmd::Close,
        ],
        &c.brush,
    );
    c.line(r, 0.48 * dir, -0.44, 0.48 * dir, 0.44);
}

fn draw_play(r: &mut dyn Renderer2D, c: &IconCtx) {
    let p0 = c.pt(-0.34, -0.52);
    let p1 = c.pt(0.52, 0.0);
    let p2 = c.pt(-0.34, 0.52);
    r.fill_path(
        &[
            PathCmd::MoveTo(p0.x, p0.y),
            PathCmd::LineTo(p1.x, p1.y),
            PathCmd::LineTo(p2.x, p2.y),
            PathCmd::Close,
        ],
        &c.brush,
    );
}

fn draw_pause(r: &mut dyn Renderer2D, c: &IconCtx) {
    let rad = (c.sw * 0.35).max(0.8);
    r.fill_rounded_rect(c.rect(-0.40, -0.48, -0.12, 0.48), rad, &c.brush);
    r.fill_rounded_rect(c.rect(0.12, -0.48, 0.40, 0.48), rad, &c.brush);
}

fn draw_music_note(r: &mut dyn Renderer2D, c: &IconCtx) {
    r.fill_ellipse(
        c.cx - 0.34 * c.u,
        c.cy + 0.44 * c.u,
        0.20 * c.u,
        0.16 * c.u,
        &c.brush,
    );
    r.fill_ellipse(
        c.cx + 0.30 * c.u,
        c.cy + 0.32 * c.u,
        0.20 * c.u,
        0.16 * c.u,
        &c.brush,
    );
    let p0 = c.pt(-0.16, 0.42);
    let p1 = c.pt(-0.16, -0.54);
    let p2 = c.pt(0.48, -0.68);
    let p3 = c.pt(0.48, 0.30);
    r.stroke_path(
        &[
            PathCmd::MoveTo(p0.x, p0.y),
            PathCmd::LineTo(p1.x, p1.y),
            PathCmd::LineTo(p2.x, p2.y),
            PathCmd::LineTo(p3.x, p3.y),
        ],
        c.stroke,
        &c.brush,
    );
}

fn draw_refresh(r: &mut dyn Renderer2D, c: &IconCtx) {
    let mut cmds = Vec::with_capacity(18);
    c.arc_cmds(
        &mut cmds,
        (0.0, 0.0),
        (0.56, 0.56),
        (-PI * 0.15, PI * 1.45),
        15,
        true,
    );
    r.stroke_path(&cmds, c.stroke, &c.brush);
    // Arrowhead at top-right.
    let tip = c.pt(0.48, -0.26);
    let a0 = c.pt(0.14, -0.28);
    let a1 = c.pt(0.54, -0.60);
    r.stroke_path(
        &[
            PathCmd::MoveTo(a0.x, a0.y),
            PathCmd::LineTo(tip.x, tip.y),
            PathCmd::LineTo(a1.x, a1.y),
        ],
        c.stroke,
        &c.brush,
    );
}

fn draw_bell(r: &mut dyn Renderer2D, c: &IconCtx) {
    let mut cmds = Vec::with_capacity(14);
    c.arc_cmds(
        &mut cmds,
        (0.0, -0.14),
        (0.42, 0.44),
        (PI, 2.0 * PI),
        10,
        true,
    );
    let p_r = c.pt(0.56, 0.38);
    let p_l = c.pt(-0.56, 0.38);
    cmds.push(PathCmd::LineTo(p_r.x, p_r.y));
    cmds.push(PathCmd::LineTo(p_l.x, p_l.y));
    cmds.push(PathCmd::Close);
    r.stroke_path(&cmds, c.stroke, &c.brush);
    let mut clapper = Vec::with_capacity(8);
    c.arc_cmds(&mut clapper, (0.0, 0.42), (0.18, 0.18), (0.0, PI), 6, true);
    r.stroke_path(&clapper, c.stroke, &c.brush);
}

fn draw_clock(r: &mut dyn Renderer2D, c: &IconCtx) {
    r.stroke_ellipse(c.cx, c.cy, 0.64 * c.u, 0.64 * c.u, c.stroke, &c.brush);
    c.line(r, 0.0, -0.36, 0.0, 0.02);
    c.line(r, 0.0, 0.02, 0.28, 0.18);
}

fn draw_calendar(r: &mut dyn Renderer2D, c: &IconCtx) {
    r.stroke_rounded_rect(
        c.rect(-0.62, -0.50, 0.62, 0.64),
        0.16 * c.u,
        c.stroke,
        &c.brush,
    );
    c.line(r, -0.62, -0.16, 0.62, -0.16);
    c.line(r, -0.30, -0.70, -0.30, -0.40);
    c.line(r, 0.30, -0.70, 0.30, -0.40);
}

fn draw_timer(r: &mut dyn Renderer2D, c: &IconCtx) {
    r.stroke_ellipse(
        c.cx,
        c.cy + 0.08 * c.u,
        0.56 * c.u,
        0.56 * c.u,
        c.stroke,
        &c.brush,
    );
    c.line(r, -0.22, -0.72, 0.22, -0.72);
    c.line(r, 0.0, -0.72, 0.0, -0.48);
    c.line(r, 0.0, 0.08, 0.26, -0.16);
}

fn draw_stats(r: &mut dyn Renderer2D, c: &IconCtx) {
    c.line(r, -0.46, 0.58, -0.46, 0.08);
    c.line(r, 0.0, 0.58, 0.0, -0.52);
    c.line(r, 0.46, 0.58, 0.46, -0.18);
}

fn draw_sparkle(r: &mut dyn Renderer2D, c: &IconCtx) {
    let pts = [
        c.pt(0.0, -0.74),
        c.pt(0.18, -0.18),
        c.pt(0.74, 0.0),
        c.pt(0.18, 0.18),
        c.pt(0.0, 0.74),
        c.pt(-0.18, 0.18),
        c.pt(-0.74, 0.0),
        c.pt(-0.18, -0.18),
    ];
    r.fill_path(
        &[
            PathCmd::MoveTo(pts[0].x, pts[0].y),
            PathCmd::LineTo(pts[1].x, pts[1].y),
            PathCmd::LineTo(pts[2].x, pts[2].y),
            PathCmd::LineTo(pts[3].x, pts[3].y),
            PathCmd::LineTo(pts[4].x, pts[4].y),
            PathCmd::LineTo(pts[5].x, pts[5].y),
            PathCmd::LineTo(pts[6].x, pts[6].y),
            PathCmd::LineTo(pts[7].x, pts[7].y),
            PathCmd::Close,
        ],
        &c.brush,
    );
}

fn draw_check(r: &mut dyn Renderer2D, c: &IconCtx) {
    let p0 = c.pt(-0.54, 0.04);
    let p1 = c.pt(-0.14, 0.44);
    let p2 = c.pt(0.58, -0.40);
    r.stroke_path(
        &[
            PathCmd::MoveTo(p0.x, p0.y),
            PathCmd::LineTo(p1.x, p1.y),
            PathCmd::LineTo(p2.x, p2.y),
        ],
        c.stroke,
        &c.brush,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notch::menu::glyph as menu_glyph;
    use crate::notch::paint::Toggle;
    use crate::platform::{ImageData, ImageId, Size, TextStyle};

    #[derive(Default)]
    struct CountingRenderer {
        draws: usize,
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
        fn measure_text(&mut self, _text: &str, _style: &TextStyle, _max_width: f32) -> Size {
            Size::default()
        }
        fn draw_text(&mut self, _text: &str, _style: &TextStyle, _rect: Rect, _color: Rgba) {}
        fn end_frame(&mut self) {}
    }

    #[test]
    fn all_menu_toggle_and_panel_pua_codepoints_are_mapped() {
        let codes = [
            menu_glyph::SETTINGS,
            menu_glyph::PIN,
            menu_glyph::UNPIN,
            menu_glyph::PAUSE,
            menu_glyph::POINTER,
            menu_glyph::NEXT,
            menu_glyph::PREVIOUS,
            menu_glyph::CLOSE,
            menu_glyph::POWER,
            menu_glyph::OPEN,
            menu_glyph::COPY,
            menu_glyph::LINK,
            menu_glyph::FOLDER,
            menu_glyph::CLEAR,
            menu_glyph::ADD,
            Toggle::Mic.glyph(true),
            Toggle::Mic.glyph(false),
            Toggle::Sound.glyph(true),
            Toggle::Sound.glyph(false),
            Toggle::DarkMode.glyph(true),
            Toggle::KeepAwake.glyph(true),
            "\u{E892}", // PrevTrack
            "\u{E893}", // NextTrack
            "\u{E768}", // Play
            "\u{E769}", // Pause
            "\u{E77F}", // Clipboard / Paste
            "\u{E8D6}", // MusicNote
            "\u{E72C}", // Refresh
            "\u{E8A5}", // File
        ];
        for code in codes {
            assert!(
                IconKind::from_pua(code).is_some(),
                "unmapped PUA glyph: {:?}",
                code
            );
        }
    }

    /// Every variant, in declaration order. Kept in one place so a new icon
    /// has to be added once and is then covered by both tests below.
    const ALL_ICONS: [IconKind; 35] = [
        IconKind::MicOn,
        IconKind::MicOff,
        IconKind::SoundOn,
        IconKind::SoundOff,
        IconKind::Moon,
        IconKind::KeepAwake,
        IconKind::Settings,
        IconKind::Pin,
        IconKind::Unpin,
        IconKind::Pointer,
        IconKind::ChevronLeft,
        IconKind::ChevronRight,
        IconKind::Close,
        IconKind::Power,
        IconKind::OpenExternal,
        IconKind::Copy,
        IconKind::Link,
        IconKind::Folder,
        IconKind::File,
        IconKind::Trash,
        IconKind::Add,
        IconKind::Clipboard,
        IconKind::PrevTrack,
        IconKind::NextTrack,
        IconKind::Play,
        IconKind::Pause,
        IconKind::MusicNote,
        IconKind::Refresh,
        IconKind::Bell,
        IconKind::Clock,
        IconKind::Calendar,
        IconKind::Timer,
        IconKind::Stats,
        IconKind::Sparkle,
        IconKind::Check,
    ];

    #[test]
    fn every_icon_kind_has_a_unique_name_and_round_trips_through_from_name() {
        for kind in ALL_ICONS {
            let name = kind.name();
            assert_eq!(IconKind::from_name(name), Some(kind), "name: {name}");
            // Snake case, shouting case and stray whitespace all resolve to
            // the same icon: plugins spell names however their language does.
            assert_eq!(
                IconKind::from_name(&name.replace('-', "_")),
                Some(kind),
                "snake case for {name}"
            );
            assert_eq!(
                IconKind::from_name(&name.to_ascii_uppercase()),
                Some(kind),
                "upper case for {name}"
            );
            assert_eq!(
                IconKind::from_name(&format!("  {name}\t")),
                Some(kind),
                "padded {name}"
            );
            assert!(
                name.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                "{name} is not lowercase kebab-case"
            );
        }

        let mut names: Vec<&str> = ALL_ICONS.iter().map(|kind| kind.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), ALL_ICONS.len(), "icon names must be unique");

        for unknown in ["", "  ", "mic", "mic--on", "not-an-icon", "music_note_2"] {
            assert_eq!(IconKind::from_name(unknown), None, "{unknown:?}");
        }
    }

    #[test]
    fn every_icon_kind_emits_vector_primitives() {
        let rect = Rect::new(10.0, 10.0, 27.0, 27.0);
        let color = [1.0, 1.0, 1.0, 1.0];
        for kind in ALL_ICONS {
            let mut r = CountingRenderer::default();
            draw_icon(&mut r, kind, rect, color);
            assert!(r.draws > 0, "{kind:?} drew nothing");
        }
    }
}
