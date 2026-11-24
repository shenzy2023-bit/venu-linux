//! Everything the notch draws, expressed over [`Renderer2D`].
//!
//! Layout is computed from the *animated* shape rather than the resting one,
//! so content is always composed against the box it will actually occupy this
//! frame. Content and shape are on separate timings: the slab opens first and
//! the contents rise into it a beat later, which is what stops the panel from
//! looking like a texture being stretched.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::config::{AppConfig, NotificationGlowStyle, SlideKind};
use crate::font_families::GEIST_MONO;
use crate::i18n::{Language, NotchStrings, ToggleKind};
use crate::notch::anim::{lerp, smoothstep};
use crate::notch::calendar;
use crate::notch::effects::{self, Extend, Mode};
use crate::notch::geom::NotchShape;
use crate::notch::layout::{self, PodKind, Rect};
use crate::notch::menu::MenuView;
use crate::notch::notify;
use crate::notch::retract::RetractView;
use crate::notch::shelf::Icon;
use crate::notch::state::{Badge, NotchState};
use crate::notch::theme::{self, Rgba};
use crate::notch::timer::{self, Phase};
use crate::platform::{
    Brush, FontWeight, ImageData, ImageId, MediaSnapshot, PathCmd, Point, Renderer2D, Size,
    StatsSnapshot, StrokeStyle, TextAlign, TextStyle, TextVAlign,
};
use crate::stats_math::format_bytes;

use super::paint_panels as panels;
pub use panels::{shelf_entry_at, WAVE_BARS};

const WALLPAPER_IMAGE_ID: ImageId = ImageId(1);
const MEDIA_ART_IMAGE_ID: ImageId = ImageId(2);
const FIRST_ICON_IMAGE_ID: u64 = 0x1000_0000;

/// The colour of a break, and of a meeting that is happening now.
const BREAK_GREEN: Rgba = [0.30, 0.86, 0.55, 1.0];

/// The pill is wide enough for music controls from here; side segments are
/// narrower and leave them out.
pub const PILL_CONTROLS_MIN_W: f32 = 250.0;

/// From here on a frame is fully folded: the content alpha is already zero from
/// 0.78 (see `retract::FRAME_FADE`), so skipping the body loses nothing visible
/// while keeping pods, a toast or the menu off the buffer entirely.
const FOLD_FRAME_INVISIBLE: f32 = 0.995;

/// Quick-toggle switch identifiers for the Controls slide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toggle {
    Mic,
    Sound,
    DarkMode,
    KeepAwake,
}

impl Toggle {
    pub const ALL: [Toggle; 4] = [
        Toggle::Mic,
        Toggle::Sound,
        Toggle::DarkMode,
        Toggle::KeepAwake,
    ];

    pub fn label(self) -> &'static str {
        self.label_for(Language::En)
    }

    /// Returns the localized label for this quick-toggle switch.
    pub const fn label_for(self, lang: Language) -> &'static str {
        let kind = match self {
            Toggle::Mic => ToggleKind::Mic,
            Toggle::Sound => ToggleKind::Sound,
            Toggle::DarkMode => ToggleKind::DarkMode,
            Toggle::KeepAwake => ToggleKind::KeepAwake,
        };
        NotchStrings::for_lang(lang).toggle_label(kind)
    }

    /// A Segoe MDL2 Assets / Fluent Icons glyph for the tile, on and off.
    pub fn glyph(self, on: bool) -> &'static str {
        match (self, on) {
            (Toggle::Mic, true) => "\u{E720}",
            (Toggle::Mic, false) => "\u{EC54}",
            (Toggle::Sound, true) => "\u{E767}",
            (Toggle::Sound, false) => "\u{E74F}",
            (Toggle::DarkMode, _) => "\u{E708}",
            (Toggle::KeepAwake, _) => "\u{E890}",
        }
    }
}

/// Whether each quick-toggle switch is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ToggleStates {
    pub mic: Option<bool>,
    pub sound: Option<bool>,
    pub dark: Option<bool>,
    pub awake: bool,
}

impl ToggleStates {
    pub fn get(&self, toggle: Toggle) -> Option<bool> {
        match toggle {
            Toggle::Mic => self.mic,
            Toggle::Sound => self.sound,
            Toggle::DarkMode => self.dark,
            Toggle::KeepAwake => Some(self.awake),
        }
    }
}

/// System stats formatted for the Stats slide.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StatsView {
    pub cpu_pct: Option<f32>,
    pub ram_pct: Option<f32>,
    pub gpu_pct: Option<f32>,
    pub ram_used: u64,
    pub ram_total: u64,
    pub power_value: String,
}

impl From<&StatsSnapshot> for StatsView {
    fn from(s: &StatsSnapshot) -> Self {
        let ram_pct = if s.ram_total_gb > 0.0 {
            Some((s.ram_used_gb / s.ram_total_gb * 100.0).clamp(0.0, 100.0))
        } else {
            None
        };
        let gb = 1024.0 * 1024.0 * 1024.0;
        Self {
            cpu_pct: Some(s.cpu_percent),
            ram_pct,
            gpu_pct: s.gpu_percent,
            ram_used: (s.ram_used_gb.max(0.0) as f64 * gb) as u64,
            ram_total: (s.ram_total_gb.max(0.0) as f64 * gb) as u64,
            power_value: String::new(),
        }
    }
}

/// Platform-supplied live inputs for painting a single frame.
#[derive(Debug, Clone, Default)]
pub struct PaintInputs<'a> {
    pub media: Option<&'a MediaSnapshot>,
    pub media_art: Option<(u64, &'a ImageData)>,
    pub wallpaper: Option<(&'a str, &'a ImageData)>,
    pub stats: Option<&'a StatsView>,
    pub toggles: ToggleStates,
    pub clipboard_latest: Option<&'a str>,
    pub clipboard_history: &'a [String],
    pub menu: Option<&'a MenuView>,
    pub clock_override: Option<Clock>,
}

/// Uploaded wallpaper metadata.
struct CachedImage {
    path: String,
    width: u32,
    height: u32,
}

/// Uploaded Now Playing album art metadata.
pub(super) struct CachedArt {
    key: u64,
    pub(super) width: u32,
    pub(super) height: u32,
}

/// How much of the last painted frame was moving on its own.
///
/// The notch is an always-on overlay, so the only frames worth paying for are
/// the ones that differ from the one before. Almost everything that moves (the
/// open spring, the carousel, the marquee, the text) is visible in the notch's
/// own state and can be compared directly. What cannot is the motion
/// the painter drives from the free-running clock: the breathing accent dot,
/// the glow that sweeps a notification's border, and the desktop showing
/// through a glass theme. Those are reported from inside the paint instead,
/// so the frame gate never has to guess at what a slide happens to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Motion {
    /// Nothing is moving by itself. Repaint only when the state changes.
    #[default]
    Still,
    /// Slow, low-amplitude motion — a pulse fading in and out, a blurred
    /// backdrop. A handful of frames a second is indistinguishable from sixty
    /// and costs a fraction as much.
    Ambient,
    /// Motion that has to be smooth: keep the full frame rate.
    Continuous,
}

/// One side segment of the split pill: which face, where, how visible.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SegmentDraw {
    pub kind: SlideKind,
    pub left: f32,
    pub right: f32,
    pub alpha: f32,
}

/// One satellite pod: what it shows, its own silhouette, how visible.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PodDraw {
    pub kind: PodKind,
    pub shape: NotchShape,
    pub alpha: f32,
}

/// Everything drawn besides the main slab and its slide. Built by the window
/// from the notch state each tick, and part of its frame key, so the frame
/// gate covers it like everything else. Empty — and free — unless the split
/// pill or pods are switched on and showing something.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Scene {
    /// `[left, right]` side segments of the split pill.
    pub segments: [Option<SegmentDraw>; 2],
    /// `[right, left]` satellite pods.
    pub pods: [Option<PodDraw>; 2],
}

impl Scene {
    pub fn has_pods(&self) -> bool {
        self.pods.iter().any(Option::is_some)
    }
}

/// Shelf icons uploaded to the [`Renderer2D`] backend, keyed by path.
pub struct IconCache {
    next_id: u64,
    entries: HashMap<String, (Arc<Icon>, ImageId)>,
}

impl Default for IconCache {
    fn default() -> Self {
        Self {
            next_id: FIRST_ICON_IMAGE_ID,
            entries: HashMap::new(),
        }
    }
}

impl IconCache {
    /// Return the uploaded [`ImageId`] for `path`, uploading or replacing it
    /// in `r` when the `Arc<Icon>` pointer changes.
    pub fn get_or_upload(
        &mut self,
        r: &mut dyn Renderer2D,
        path: &str,
        icon: &Arc<Icon>,
    ) -> ImageId {
        if let Some((cached_icon, id)) = self.entries.get(path) {
            if Arc::ptr_eq(cached_icon, icon) {
                return *id;
            }
            let id = *id;
            let data = icon_to_rgba(icon);
            r.upload_image(id, &data);
            self.entries
                .insert(path.to_string(), (Arc::clone(icon), id));
            return id;
        }
        let id = ImageId(self.next_id);
        self.next_id += 1;
        let data = icon_to_rgba(icon);
        r.upload_image(id, &data);
        self.entries
            .insert(path.to_string(), (Arc::clone(icon), id));
        id
    }
}

/// Convert a premultiplied BGRA [`Icon`] into straight-alpha RGBA8 [`ImageData`].
fn icon_to_rgba(icon: &Icon) -> ImageData {
    let mut rgba = Vec::with_capacity(icon.bgra.len());
    for px in icon.bgra.as_chunks::<4>().0 {
        let (b, g, r, a) = (px[0], px[1], px[2], px[3]);
        if a == 0 || a == 255 {
            rgba.extend_from_slice(&[r, g, b, a]);
        } else {
            let af = a as f32 / 255.0;
            let ur = (r as f32 / af).round().clamp(0.0, 255.0) as u8;
            let ug = (g as f32 / af).round().clamp(0.0, 255.0) as u8;
            let ub = (b as f32 / af).round().clamp(0.0, 255.0) as u8;
            rgba.extend_from_slice(&[ur, ug, ub, a]);
        }
    }
    ImageData {
        width: icon.width,
        height: icon.height,
        rgba,
    }
}

/// Local time, read once per frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    pub hour24: u32,
    pub minute: u32,
    pub second: u32,
    pub day: u32,
    pub month: u32,
    pub weekday: u32,
}

impl Clock {
    pub fn now() -> Self {
        let utc_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        Self::from_local_secs(utc_secs + calendar::utc_offset_minutes() * 60)
    }

    pub fn from_local_secs(local_secs: i64) -> Self {
        let second = local_secs.rem_euclid(60) as u32;
        let local_mins = local_secs.div_euclid(60);
        let minute = local_mins.rem_euclid(60) as u32;
        let hour24 = local_mins.div_euclid(60).rem_euclid(24) as u32;
        let days = local_mins.div_euclid(1440);
        let (_year, month, day) = calendar::civil_from_days(days);
        let weekday = calendar::weekday(days) as u32;
        Self {
            hour24,
            minute,
            second,
            day: day as u32,
            month: month as u32,
            weekday,
        }
    }

    pub fn time_string(&self, twenty_four: bool) -> String {
        if twenty_four {
            format!("{:02}:{:02}", self.hour24, self.minute)
        } else {
            let h = match self.hour24 % 12 {
                0 => 12,
                h => h,
            };
            format!("{}:{:02}", h, self.minute)
        }
    }

    pub fn meridiem(&self) -> &'static str {
        if self.hour24 < 12 {
            "AM"
        } else {
            "PM"
        }
    }

    /// How far through the day we are, 0..1. Drives the ember progress bar.
    pub fn day_fraction(&self) -> f32 {
        let secs = self.hour24 * 3600 + self.minute * 60 + self.second;
        secs as f32 / 86_400.0
    }
}

/// Everything the slides read off the clock, packed into one word so a frame
/// can be compared against the one before it.
///
/// A second is the finest granularity anything here uses: the clock face shows
/// minutes, but the day-progress bar beneath it moves with the seconds.
pub fn clock_key() -> u64 {
    let c = Clock::now();
    (c.second as u64)
        | (c.minute as u64) << 8
        | (c.hour24 as u64) << 16
        | (c.day as u64) << 24
        | (c.month as u64) << 32
        | (c.weekday as u64) << 40
}

// -- parameter bundles ------------------------------------------------------
//
// Drawing needs a lot of coordinates: a point, a size, a colour and the text
// itself. Passing them one by one makes call sites unreadable and signatures
// long, so the helpers below take small named structs instead. They are plain
// data with no behaviour, built inline at the call site.

/// One run of text placed at a point and clipped to `max_w`.
pub(super) struct TextBlock<'a> {
    pub family: &'a str,
    pub text: &'a str,
    pub size: f32,
    pub weight: FontWeight,
    /// Extra advance per glyph, in px. `theme::TRACK_LABEL` on the uppercase
    /// captions the Windows build tracks; `0.0` everywhere else.
    pub tracking: f32,
    pub max_w: f32,
    pub x: f32,
    pub y: f32,
    pub color: Rgba,
}

/// One run of text centred horizontally inside `area`.
pub(super) struct CentredText<'a> {
    pub family: &'a str,
    pub text: &'a str,
    pub size: f32,
    pub weight: FontWeight,
    /// Extra advance per glyph, in px; see [`TextBlock::tracking`].
    pub tracking: f32,
    pub area: Rect,
    pub y: f32,
    pub color: Rgba,
}

/// One slide face drawn into `shape` at `alpha`.
#[derive(Clone, Copy)]
pub(super) struct FaceSlot {
    pub slide: SlideKind,
    pub shape: NotchShape,
    pub alpha: f32,
}

/// A batch of carousel slides drawn into `shape`.
pub(super) struct CarouselSpec<'a> {
    pub slides: &'a [SlideKind],
    pub shape: NotchShape,
    pub alpha: f32,
}

/// A marquee strip: its box, font size and the colour the edges fade to.
pub(super) struct StripSpec {
    pub rect: Rect,
    pub size: f32,
    pub alpha: f32,
    pub fade_to: Rgba,
}

/// A circular progress indicator.
#[derive(Clone, Copy)]
pub(super) struct RingSpec {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub progress: f32,
    pub tone: Rgba,
    pub alpha: f32,
}

/// One frame's geometry and the borrowed state it is painted from.
pub struct PaintArgs<'a> {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub cfg: &'a AppConfig,
    pub state: &'a NotchState,
    pub shape: NotchShape,
    pub scene: &'a Scene,
    pub inputs: &'a PaintInputs<'a>,
}

/// An audio-wave row centred on `(cx, cy)`.
pub(super) struct WaveSpec<'a> {
    pub cx: f32,
    pub cy: f32,
    pub max_h: f32,
    pub bar_w: f32,
    pub levels: &'a [f32; WAVE_BARS],
    pub color: Rgba,
}

/// The placement of one context-menu switch.
pub(super) struct SwitchSpec {
    pub right: f32,
    pub cy: f32,
    pub on: bool,
    pub alpha: f32,
}

/// The placement of one media timeline bar.
pub(super) struct TimelineSpec {
    pub left: f32,
    pub right: f32,
    pub cy: f32,
    pub alpha: f32,
}

pub struct Painter {
    /// Resolved once per frame from the configured theme, so no drawing code
    /// ever has to branch on which theme is active.
    pub(super) pal: theme::Palette,
    image: Option<CachedImage>,
    wallpaper_evict_pending: bool,
    pub(super) media_art: Option<CachedArt>,
    /// Width of the moving text in the pill font, keyed on what it was
    /// measured for, so a layout is only measured when the text, font or size
    /// actually changes.
    text_measure: Option<(String, String, u32, f32)>,
    /// Raised by the drawing code while a frame is being painted. A `Cell`
    /// because the slides that report it are split between `&self` and
    /// `&mut self` methods and threading a flag back out of every one of them
    /// would be noise.
    motion: Cell<Motion>,
    /// Shelf icons uploaded to the renderer, by path.
    pub(super) icons: IconCache,
    /// Icon font family name.
    pub(super) icon_family: &'static str,
}

impl Default for Painter {
    fn default() -> Self {
        Self::new()
    }
}

impl Painter {
    pub fn new() -> Self {
        Self {
            pal: theme::Palette::for_theme(crate::config::NotchTheme::Dark),
            image: None,
            wallpaper_evict_pending: false,
            media_art: None,
            text_measure: None,
            motion: Cell::new(Motion::Still),
            icons: IconCache::default(),
            icon_family: "Segoe Fluent Icons",
        }
    }

    pub fn set_icon_family(&mut self, family: &'static str) {
        self.icon_family = family;
    }

    /// Width of the moving text on one line in the pill's font, for sizing
    /// its split segment. Cached: only a change of text, font or size
    /// measures again.
    pub fn marquee_text_width(&mut self, r: &mut dyn Renderer2D, cfg: &AppConfig) -> f32 {
        let text = cfg.text.trim();
        let family = &cfg.notch.font_family;
        let size = cfg.marquee.pill_font(theme::SIZE_PILL);
        if let Some((t, f, s, w)) = &self.text_measure {
            if t == text && f == family && *s == size.to_bits() {
                return *w;
            }
        }
        let style = TextStyle {
            family: Some(family.clone()),
            size,
            weight: FontWeight::SemiBold,
            ..Default::default()
        };
        let width = r.measure_text(text, &style, 100_000.0).width;
        self.text_measure = Some((text.to_string(), family.clone(), size.to_bits(), width));
        width
    }

    /// What the frame just painted needs from the next one. Reading it clears
    /// it, so each report covers exactly one frame.
    pub fn take_motion(&self) -> Motion {
        self.motion.replace(Motion::Still)
    }

    /// Note that this frame contains motion of its own, and how smooth it has
    /// to be. The strongest report in a frame wins.
    pub(super) fn report(&self, motion: Motion) {
        self.motion.set(self.motion.get().max(motion));
    }

    /// The ambient breathing applied to live indicator dots.
    ///
    /// Goes through the painter rather than straight to the state so that
    /// asking for the pulse is what keeps the frames coming: any slide that
    /// draws one stays animated without having to be listed anywhere else.
    fn pulse(&self, state: &NotchState) -> f32 {
        self.report(Motion::Ambient);
        state.pulse()
    }

    /// Called when the wallpaper path changes so the next frame re-uploads.
    pub fn invalidate_image(&mut self) {
        if self.image.take().is_some() {
            self.wallpaper_evict_pending = true;
        }
    }

    // -- brush / shape helpers ---------------------------------------------

    pub(super) fn fill_rrect(&self, r: &mut dyn Renderer2D, rect: Rect, radius: f32, color: Rgba) {
        if color[3] <= 0.002 {
            return;
        }
        r.fill_rounded_rect(rect, radius, &Brush::Solid(color));
    }

    pub(super) fn stroke_rrect(
        &self,
        r: &mut dyn Renderer2D,
        rect: Rect,
        radius: f32,
        width: f32,
        color: Rgba,
    ) {
        if color[3] <= 0.002 {
            return;
        }
        r.stroke_rounded_rect(rect, radius, StrokeStyle::new(width), &Brush::Solid(color));
    }

    pub(super) fn line(
        &self,
        r: &mut dyn Renderer2D,
        from: (f32, f32),
        to: (f32, f32),
        width: f32,
        color: Rgba,
    ) {
        if color[3] <= 0.002 {
            return;
        }
        r.draw_line(
            Point::new(from.0, from.1),
            Point::new(to.0, to.1),
            StrokeStyle::new(width),
            &Brush::Solid(color),
        );
    }

    /// Vertical gradient approximated with banded strips.
    fn vgradient(&self, r: &mut dyn Renderer2D, rect: Rect, top: Rgba, bottom: Rgba) {
        let height = rect.bottom - rect.top;
        if height <= 0.0 {
            return;
        }
        let steps = ((height / 2.0).ceil() as u32).clamp(2, 64);
        let step_h = height / steps as f32;

        for i in 0..steps {
            let f = (i as f32 + 0.5) / steps as f32;
            let color = [
                lerp(top[0], bottom[0], f),
                lerp(top[1], bottom[1], f),
                lerp(top[2], bottom[2], f),
                lerp(top[3], bottom[3], f),
            ];
            if color[3] <= 0.002 {
                continue;
            }
            let strip = Rect {
                left: rect.left,
                top: rect.top + i as f32 * step_h,
                right: rect.right,
                bottom: rect.top + (i as f32 + 1.0) * step_h + 0.5,
            };
            r.fill_rect(strip, &Brush::Solid(color));
        }
    }

    /// Horizontal companion to [`Painter::vgradient`], used for marquee edge fades.
    fn hgradient(&self, r: &mut dyn Renderer2D, rect: Rect, left: Rgba, right: Rgba) {
        let width = rect.right - rect.left;
        if width <= 0.0 {
            return;
        }
        let steps = ((width / 2.0).ceil() as u32).clamp(2, 64);
        let step_w = width / steps as f32;

        for i in 0..steps {
            let f = (i as f32 + 0.5) / steps as f32;
            let color = [
                lerp(left[0], right[0], f),
                lerp(left[1], right[1], f),
                lerp(left[2], right[2], f),
                lerp(left[3], right[3], f),
            ];
            if color[3] <= 0.002 {
                continue;
            }
            let strip = Rect {
                left: rect.left + i as f32 * step_w,
                top: rect.top,
                right: rect.left + (i as f32 + 1.0) * step_w + 0.5,
                bottom: rect.bottom,
            };
            r.fill_rect(strip, &Brush::Solid(color));
        }
    }

    pub(super) fn dot(&self, r: &mut dyn Renderer2D, x: f32, y: f32, radius: f32, color: Rgba) {
        if color[3] <= 0.002 {
            return;
        }
        r.fill_ellipse(x, y, radius, radius, &Brush::Solid(color));
    }

    pub(super) fn ring(
        &self,
        r: &mut dyn Renderer2D,
        x: f32,
        y: f32,
        radius: f32,
        width: f32,
        color: Rgba,
    ) {
        if color[3] <= 0.002 {
            return;
        }
        r.stroke_ellipse(
            x,
            y,
            radius,
            radius,
            StrokeStyle::new(width),
            &Brush::Solid(color),
        );
    }

    pub(super) fn draw_text_styled(
        &self,
        r: &mut dyn Renderer2D,
        text: &str,
        style: &TextStyle,
        rect: Rect,
        color: Rgba,
    ) {
        if color[3] <= 0.004 || text.is_empty() {
            return;
        }
        r.draw_text(text, style, rect, color);
    }

    /// One-shot "lay this string out and draw it" for the common case.
    pub(super) fn label(&self, r: &mut dyn Renderer2D, block: TextBlock<'_>) -> f32 {
        let TextBlock {
            family,
            text,
            size,
            weight,
            tracking,
            max_w,
            x,
            y,
            color,
        } = block;
        let style = TextStyle {
            family: Some(family.to_string()),
            size,
            weight,
            ellipsis: true,
            tracking,
            ..Default::default()
        };
        let measured = r.measure_text(text, &style, max_w.max(1.0));
        let rect = Rect::new(x, y, x + max_w.max(1.0), y + size * 2.4);
        self.draw_text_styled(r, text, &style, rect, color);
        measured.height
    }

    /// Draw one icon glyph centred on `(cx, cy)`.
    pub(super) fn glyph(
        &self,
        r: &mut dyn Renderer2D,
        glyph: &str,
        size: f32,
        cx: f32,
        cy: f32,
        color: Rgba,
    ) {
        let half = size * 0.5;
        let icon_rect = Rect::new(cx - half, cy - half, cx + half, cy + half);
        if crate::notch::icons::draw_pua(r, glyph, icon_rect, color) {
            return;
        }
        let style = TextStyle {
            family: Some(self.icon_family.to_string()),
            size,
            weight: FontWeight::Medium,
            align: TextAlign::Center,
            valign: TextVAlign::Center,
            ..Default::default()
        };
        let rect = Rect::new(cx - size, cy - size, cx + size, cy + size);
        self.draw_text_styled(r, glyph, &style, rect, color);
    }

    /// Lay `text` out and report its size, for callers that position it by
    /// its measured width.
    pub(super) fn measure_text(
        &self,
        r: &mut dyn Renderer2D,
        family: &str,
        text: &str,
        size: f32,
        weight: FontWeight,
    ) -> (TextStyle, Size) {
        let style = TextStyle {
            family: Some(family.to_string()),
            size,
            weight,
            ..Default::default()
        };
        let sz = r.measure_text(text, &style, 2000.0);
        (style, sz)
    }

    /// Wrapped body text, for messages that may run past one line.
    fn paragraph(&self, r: &mut dyn Renderer2D, block: TextBlock<'_>) {
        let TextBlock {
            family,
            text,
            size,
            weight,
            tracking,
            max_w,
            x,
            y,
            color,
        } = block;
        let style = TextStyle {
            family: Some(family.to_string()),
            size,
            weight,
            wrap: true,
            tracking,
            ..Default::default()
        };
        let rect = Rect::new(x, y, x + max_w.max(1.0), y + size * 6.0);
        self.draw_text_styled(r, text, &style, rect, color);
    }

    // -- frame --------------------------------------------------------------

    /// Paint one frame into `r`. `shape` is in window-local coordinates.
    pub fn paint(&mut self, r: &mut dyn Renderer2D, args: PaintArgs<'_>) {
        let PaintArgs {
            width: win_w,
            height: win_h,
            scale,
            cfg,
            state,
            shape,
            scene,
            inputs,
        } = args;
        if win_w == 0 || win_h == 0 {
            return;
        }

        // The fold is computed once, up front, from the springs: everything
        // below draws the notch as if it were fully open, and the fold is
        // applied to the finished frame at the very end. That is what keeps
        // the silhouette and the content one image instead of two layers
        // fading at different speeds.
        let retract = crate::notch::retract::view(cfg, state, &shape);

        if self.wallpaper_evict_pending {
            r.evict_image(WALLPAPER_IMAGE_ID);
            self.wallpaper_evict_pending = false;
        }

        self.pal = theme::Palette::for_theme(cfg.notch.theme);
        // The user's finish strengths scale the theme's own values, so every
        // theme keeps its character and "1.0" is exactly the theme as shipped.
        let finish = &cfg.notch.shape;
        self.pal.edge[3] *= finish.outline_strength();
        self.pal.sheen[3] *= finish.sheen_strength();
        self.pal.shadow_strength *= finish.shadow_strength();
        // Each frame reports its own motion from scratch.
        self.motion.set(Motion::Still);

        r.begin_frame(win_w, win_h, scale);
        r.clear([0.0, 0.0, 0.0, 0.0]);

        // Fully folded the frame is invisible: compositing it would cost a buffer
        // copy per frame for nothing, and anything it painted would sit outside
        // the tab's damage rect (the ghost-pixel bug). Draw the tab and stop.
        if retract.amount >= FOLD_FRAME_INVISIBLE {
            r.clear([0.0, 0.0, 0.0, 0.0]);
            if retract.handle_alpha > 0.004 {
                self.paint_retract_handle(r, cfg, state, inputs, &retract);
            }
            r.end_frame();
            return;
        }

        let expand = state.expand.value.clamp(0.0, 1.0);

        let slab_cmds = shape.to_path_cmds();
        let pod_cmds: [Option<Vec<PathCmd>>; 2] =
            std::array::from_fn(|i| scene.pods[i].as_ref().map(|pod| pod.shape.to_path_cmds()));

        self.paint_shadow(r, &shape, scene, expand, (win_w, win_h));

        if self.pal.blur_backdrop {
            // Backdrop capture is platform-specific; note ambient motion when active.
            self.report(Motion::Ambient);
        }

        // Pods before the slab: while they bud out they are tucked under it.
        for (pod, cmds) in scene.pods.iter().zip(&pod_cmds) {
            if let (Some(pod), Some(cmds)) = (pod, cmds) {
                self.paint_glass(r, &pod.shape, cmds, cfg.notch.surface, pod.alpha);
            }
        }

        // The slab itself.
        self.paint_glass(r, &shape, &slab_cmds, cfg.notch.surface, 1.0);

        // The periodic border effect, if one is mid-run. Above the glass,
        // under the content, and never over a notification glow.
        if let Some(progress) = state.effect_progress(cfg) {
            let fx = &cfg.notch.border_effect;
            let shown = fx.scope.visibility(state.expand.value);
            if state.toast_progress.value <= 0.01 && shown > 0.004 {
                self.paint_border_effect(r, fx, &shape, &slab_cmds, progress, shown);
            }
        }

        // 3-Sided Glowing Border Alert Drain Timer / Glow Animation (painted unclipped for bloom)
        self.paint_notification_glow(r, cfg, state, &shape);

        // Content lives inside the slab with a small safety inset so nothing
        // can graze the antialiased edge.
        let content = Rect {
            left: shape.left + 1.0,
            top: shape.top + 1.0,
            right: shape.right - 1.0,
            bottom: shape.bottom - 1.0,
        };
        r.push_clip_rect(content);

        let slides = cfg.notch.effective_slides();
        let collapsed_alpha = 1.0 - smoothstep(0.02, 0.30, expand);
        let expanded_alpha = smoothstep(0.42, 0.96, expand);

        if collapsed_alpha > 0.004 {
            let idx = state.active.min(slides.len().saturating_sub(1));
            let toast_up = notify::global_store().read().active_toast.is_some();
            if toast_up || scene.segments.iter().all(Option::is_none) {
                self.paint_collapsed(
                    r,
                    cfg,
                    state,
                    inputs,
                    FaceSlot {
                        slide: slides[idx],
                        shape,
                        alpha: collapsed_alpha,
                    },
                );
            } else {
                self.paint_split(
                    r,
                    cfg,
                    state,
                    inputs,
                    FaceSlot {
                        slide: slides[idx],
                        shape,
                        alpha: collapsed_alpha,
                    },
                    scene,
                );
            }
        }

        if expanded_alpha > 0.004 {
            self.paint_carousel(
                r,
                cfg,
                state,
                inputs,
                CarouselSpec {
                    slides,
                    shape,
                    alpha: expanded_alpha,
                },
            );
        }

        // Hover highlight and click ripple over whatever is under them: the
        // open panel's targets, or the music controls on the pill.
        let feedback_alpha = expanded_alpha.max(collapsed_alpha);
        if feedback_alpha > 0.004 {
            self.paint_feedback(r, cfg, state, feedback_alpha);
        }

        self.paint_click_through(r, cfg, state, shape);

        r.pop_clip_rect();

        // Pod faces, each clipped to its own little slab.
        for pod in scene.pods.iter().flatten() {
            self.paint_pod_face(r, cfg, state, inputs, pod);
        }

        // The right-click menu floats over everything.
        if let Some(menu) = inputs.menu {
            self.paint_menu(r, cfg, menu);
        }

        // The fold closes over the frame last, so the menu, the badge and the
        // pods are swallowed with the slab rather than staying behind. The tab
        // is drawn *after* the squash on purpose: a 6 px strip that had been
        // through a bilinear resample would read as a smudge, not an edge.
        if retract.amount > 0.0 {
            r.compose_squash(
                (retract.scale_x, retract.scale_y),
                retract.anchor,
                retract.frame_alpha,
            );
        }
        if retract.bloom > 0.004 {
            self.paint_retract_bloom(r, cfg, &retract);
        }
        if retract.handle_alpha > 0.004 {
            self.paint_retract_handle(r, cfg, state, inputs, &retract);
        }

        r.end_frame();
    }

    /// The one-shot halo as the notch comes back: a soft accent ring where the
    /// tab sits, so the panel reads as having opened *out of* the tab instead
    /// of fading in over it.
    fn paint_retract_bloom(&self, r: &mut dyn Renderer2D, cfg: &AppConfig, view: &RetractView) {
        let alpha = 0.30 * view.bloom.clamp(0.0, 1.0);
        if alpha <= 0.004 {
            return;
        }
        let radius = view.handle.height() * 0.5 + 8.0;
        let accent = theme::fade(cfg.notch.accent, alpha);
        let clear = [accent[0], accent[1], accent[2], 0.0];
        // A transparent core and edge with the accent in the middle of the
        // ramp: a halo. Filling the disc would paint a coloured blob on top of
        // the panel that is trying to emerge from it.
        r.fill_ellipse(
            view.anchor.x,
            view.anchor.y,
            radius,
            radius,
            &Brush::RadialGradient {
                center: view.anchor,
                radius,
                stops: vec![(0.0, clear), (0.6, accent), (1.0, clear)],
            },
        );
    }

    /// The tab the notch folds into, left on the screen edge.
    ///
    /// It is the only thing on screen while folded, so it is drawn untexted
    /// and un-iconed: a shape, one pixel of accent, and nothing to blur.
    fn paint_retract_handle(
        &self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        _state: &NotchState,
        _inputs: &PaintInputs<'_>,
        view: &RetractView,
    ) {
        let handle = view.handle;
        let alpha = view.handle_alpha.clamp(0.0, 1.0);
        let height = handle.height();
        if alpha <= 0.004 || height <= 0.0 || handle.width() <= 0.0 {
            return;
        }

        // Tucked under the screen edge only the bottom is rounded, because the
        // top is the bezel itself; a notch floating below the edge keeps its
        // capsule top so it still reads as a pill.
        let radius_top = if cfg.notch.offset_y <= 0 {
            0.0
        } else {
            height * 0.5
        };
        let tab = NotchShape {
            left: handle.left,
            top: handle.top,
            right: handle.right,
            bottom: handle.bottom,
            radius_top,
            radius_bottom: height * 0.5,
            flare: 0.0,
        };
        let cmds = tab.to_path_cmds();
        r.fill_path(
            &cmds,
            &Brush::Solid(theme::fade(cfg.notch.surface, alpha * 0.92)),
        );

        // The seam is what says "there is something here" without adding a
        // border: one pixel of the theme accent along the bottom edge.
        let seam = view.seam.clamp(0.0, 1.0) * alpha;
        let inset = tab.radius_bottom.min(tab.width() * 0.5);
        // A soft bloom under the seam and a shadow under the tab: on a dark
        // title bar a 1 px line alone reads as an artefact of the wallpaper,
        // and on a light one the tab would otherwise melt into the edge.
        for step in 0..3 {
            let spread = 0.6 + step as f32 * 0.9;
            self.line(
                r,
                (handle.left + inset, handle.bottom + spread),
                (handle.right - inset, handle.bottom + spread),
                1.0,
                theme::fade(cfg.notch.accent, seam * 0.10),
            );
        }
        r.fill_rounded_rect(
            Rect::new(
                handle.left + inset * 0.5,
                handle.bottom,
                handle.right - inset * 0.5,
                handle.bottom + 3.0,
            ),
            1.5,
            &Brush::Solid(theme::fade([0.0, 0.0, 0.0, 1.0], alpha * 0.28)),
        );
        self.line(
            r,
            (handle.left + inset, handle.bottom - 0.5),
            (handle.right - inset, handle.bottom - 0.5),
            1.0,
            theme::fade(cfg.notch.accent, seam),
        );

        // Mail that arrived while folded has no other way of announcing itself:
        // without the dot the tab is indistinguishable from an idle one.
        let unread = notify::global_store().read().unread_count() > 0;
        if unread {
            self.dot(
                r,
                handle.right - 10.0,
                handle.top + height * 0.5,
                1.5,
                theme::fade(cfg.notch.accent, alpha * 0.8),
            );
        }
    }

    fn paint_border_effect(
        &self,
        r: &mut dyn Renderer2D,
        fx: &crate::config::BorderEffectConfig,
        shape: &NotchShape,
        slab_cmds: &[PathCmd],
        progress: f32,
        shown: f32,
    ) {
        let Some((raw_stops, extend)) = effects::stops(fx) else {
            return;
        };
        let Some(draw) = effects::frame(fx, shape, progress) else {
            return;
        };
        let opacity = (draw.opacity * shown).clamp(0.0, 1.0);
        if opacity <= 0.004 {
            return;
        }

        let (start_pt, end_pt) = draw.axis;
        let stops: Vec<(f32, Rgba)> = raw_stops.iter().map(|s| (s.position, s.rgba)).collect();

        let brush = match extend {
            Extend::Clamp => Brush::LinearGradient {
                start: Point::new(start_pt.0, start_pt.1),
                end: Point::new(end_pt.0, end_pt.1),
                stops,
            },
            Extend::Wrap => {
                // Tile the wrapping ramp across the slab's horizontal span so
                // backends that clamp LinearGradient still render seamlessly.
                let period = (end_pt.0 - start_pt.0).abs().max(1.0);
                let min_x = shape.left - shape.flare - period;
                let max_x = shape.right + shape.flare + period;
                let k_start = ((min_x - start_pt.0) / period).floor() as i32;
                let k_end = ((max_x - start_pt.0) / period).ceil() as i32;
                let span_start = start_pt.0 + k_start as f32 * period;
                let span_end = start_pt.0 + k_end as f32 * period;
                let total = (span_end - span_start).max(1.0);
                let mut tiled = Vec::new();
                for k in k_start..k_end {
                    let base = start_pt.0 + k as f32 * period;
                    for (pos, rgba) in &stops {
                        let t = ((base + pos * period - span_start) / total).clamp(0.0, 1.0);
                        tiled.push((t, *rgba));
                    }
                }
                Brush::LinearGradient {
                    start: Point::new(span_start, start_pt.1),
                    end: Point::new(span_end, end_pt.1),
                    stops: tiled,
                }
            }
        };

        match draw.mode {
            Mode::Stroke(passes) => {
                let rim_cmds = shape.to_edge_path_cmds();
                for (width, pass_alpha) in passes {
                    let alpha = (opacity * pass_alpha).clamp(0.0, 1.0);
                    if alpha <= 0.004 {
                        continue;
                    }
                    r.push_opacity(alpha);
                    r.stroke_path(&rim_cmds, StrokeStyle::rounded(width), &brush);
                    r.pop_opacity();
                }
            }
            Mode::Fill => {
                r.push_opacity(opacity);
                r.fill_path(slab_cmds, &brush);
                r.pop_opacity();
            }
        }
    }

    /// 3-Sided glowing border around notch with time-based countdown unwrap/drain and glow modes.
    fn paint_notification_glow(
        &self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        state: &NotchState,
        shape: &NotchShape,
    ) {
        let notif_store = notify::global_store();
        let store = notif_store.read();
        let Some(toast) = &store.active_toast else {
            return;
        };

        let glow_alpha = state.toast_progress.value.clamp(0.0, 1.0);
        if glow_alpha <= 0.01 {
            return;
        }

        // The sweep, the hue cycle and the drain all run off `state.elapsed`,
        // which the frame gate cannot see. Hold the full frame rate for as
        // long as the glow is on screen.
        self.report(Motion::Continuous);

        let app_color = cfg
            .notch
            .notifications
            .get_app_color(&toast.notification.app);

        let drain = (toast.remaining / toast.duration).clamp(0.0, 1.0);

        match cfg.notch.notifications.glow_style {
            NotificationGlowStyle::CountdownDrain => {
                if drain > 0.005 {
                    let (cmds, (hx, hy)) = build_3sided_border_path(shape, drain);
                    r.stroke_path(
                        &cmds,
                        StrokeStyle::rounded(8.0),
                        &Brush::Solid(theme::fade(app_color, glow_alpha * 0.22)),
                    );
                    r.stroke_path(
                        &cmds,
                        StrokeStyle::rounded(4.0),
                        &Brush::Solid(theme::fade(app_color, glow_alpha * 0.58)),
                    );
                    r.stroke_path(
                        &cmds,
                        StrokeStyle::rounded(2.0),
                        &Brush::Solid(theme::fade(app_color, glow_alpha * 0.98)),
                    );

                    // Glowing spark point on active draining head
                    self.dot(r, hx, hy, 4.0, theme::fade(app_color, glow_alpha * 0.9));
                    self.dot(
                        r,
                        hx,
                        hy,
                        2.0,
                        theme::fade([1.0, 1.0, 1.0, 1.0], glow_alpha),
                    );
                }
            }

            NotificationGlowStyle::RgbBorderMoving => {
                let path_points = shape.rim_points();
                let len = path_points.len();
                if len >= 2 {
                    for i in 0..len - 1 {
                        let (x1, y1) = path_points[i];
                        let (x2, y2) = path_points[i + 1];
                        let u = i as f32 / len as f32;
                        let hue = (u * 1.6 - state.elapsed * 1.4).rem_euclid(1.0);
                        let seg_color = hsl_to_rgb(hue, 0.95, 0.58);

                        self.line(
                            r,
                            (x1, y1),
                            (x2, y2),
                            7.0,
                            theme::fade(seg_color, glow_alpha * 0.25),
                        );
                        self.line(
                            r,
                            (x1, y1),
                            (x2, y2),
                            3.6,
                            theme::fade(seg_color, glow_alpha * 0.6),
                        );
                        self.line(
                            r,
                            (x1, y1),
                            (x2, y2),
                            1.8,
                            theme::fade(seg_color, glow_alpha * 0.98),
                        );
                    }
                }
            }

            NotificationGlowStyle::WavyRgbMoving => {
                let path_points = shape.rim_points();
                let len = path_points.len();
                if len >= 2 {
                    for i in 0..len - 1 {
                        let (x1, y1) = path_points[i];
                        let (x2, y2) = path_points[i + 1];
                        let u = i as f32 / len as f32;
                        let wave = (u * 14.0 - state.elapsed * 5.5).sin() * 0.5 + 0.5;
                        let hue = (u + state.elapsed * 0.75).rem_euclid(1.0);
                        let seg_color = hsl_to_rgb(hue, 0.95, 0.55);
                        let stroke_w = 1.4 + wave * 2.8;

                        self.line(
                            r,
                            (x1, y1),
                            (x2, y2),
                            stroke_w * 2.2,
                            theme::fade(seg_color, glow_alpha * 0.28),
                        );
                        self.line(
                            r,
                            (x1, y1),
                            (x2, y2),
                            stroke_w,
                            theme::fade(seg_color, glow_alpha * 0.95),
                        );
                    }
                }
            }

            NotificationGlowStyle::NeonGlow => {
                let pulse = 0.82 + 0.18 * (state.elapsed * 3.5).sin();
                let (cmds, _) = build_3sided_border_path(shape, 1.0);
                r.stroke_path(
                    &cmds,
                    StrokeStyle::rounded(10.0),
                    &Brush::Solid(theme::fade(app_color, glow_alpha * 0.20 * pulse)),
                );
                r.stroke_path(
                    &cmds,
                    StrokeStyle::rounded(5.0),
                    &Brush::Solid(theme::fade(app_color, glow_alpha * 0.55 * pulse)),
                );
                r.stroke_path(
                    &cmds,
                    StrokeStyle::rounded(2.0),
                    &Brush::Solid(theme::fade(app_color, glow_alpha * 0.98)),
                );
            }
        }
    }

    /// A short banner confirming what just changed — click-through switched,
    /// hover paused, something copied — since none of those shows by itself.
    fn paint_click_through(
        &self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        state: &NotchState,
        shape: NotchShape,
    ) {
        let flash = state.badge_time;
        if flash <= 0.0 {
            return;
        }

        // Full opacity for most of the dwell, then a fade out, so it reads as
        // a deliberate confirmation rather than a flicker.
        let alpha = (flash / 0.45).min(1.0);
        let s = NotchStrings::for_lang(cfg.language);
        let text = match state.badge {
            Badge::ClickThrough if cfg.notch.click_through => s.badge_click_through_on,
            Badge::ClickThrough => s.badge_click_through_off,
            Badge::HoverPaused(true) => s.badge_hover_paused,
            Badge::HoverPaused(false) => s.badge_hover_resumed,
            Badge::Copied => s.badge_copied,
            Badge::AddedToShelf => s.badge_added_to_shelf,
        };

        let size = theme::SIZE_LABEL;
        let cx = (shape.left + shape.right) * 0.5;
        let cy = (shape.top + shape.bottom) * 0.5;

        let style = TextStyle {
            family: Some(cfg.notch.font_family.clone()),
            size,
            weight: FontWeight::SemiBold,
            tracking: theme::TRACK_LABEL,
            ..Default::default()
        };
        let measured = r.measure_text(text, &style, shape.width().max(1.0));
        let (tw, th) = (measured.width, measured.height);

        // A scrim behind it, because the badge lands over whatever slide
        // happens to be showing — including a photo.
        let pad_x = 11.0;
        let pad_y = 5.0;
        let plate = Rect {
            left: cx - tw * 0.5 - pad_x,
            top: cy - th * 0.5 - pad_y,
            right: cx + tw * 0.5 + pad_x,
            bottom: cy + th * 0.5 + pad_y,
        };
        self.fill_rrect(
            r,
            plate,
            (th * 0.5 + pad_y).min(14.0),
            theme::fade(self.pal.scrim, alpha),
        );
        self.draw_text_styled(
            r,
            text,
            &style,
            Rect::new(
                cx - tw * 0.5,
                cy - th * 0.5,
                cx + tw * 0.5 + 4.0,
                cy + th * 0.5 + 4.0,
            ),
            theme::fade(self.pal.text_hi, alpha),
        );
    }

    /// The glass of one slab: tint, hairline edge and the specular lip, all
    /// at `alpha`. Shared by the notch and its pods so they are one material.
    fn paint_glass(
        &self,
        r: &mut dyn Renderer2D,
        shape: &NotchShape,
        slab_cmds: &[PathCmd],
        surface: Rgba,
        alpha: f32,
    ) {
        let fill = theme::fade(surface, alpha);
        if fill[3] > 0.002 {
            r.fill_path(slab_cmds, &Brush::Solid(fill));
        }
        // Hairline edge, then a brighter specular lip across the top third.
        // Neither runs along a fused top: that edge is the screen's.
        let edge_color = theme::fade(self.pal.edge, alpha);
        if edge_color[3] > 0.002 {
            let outline_cmds = shape.to_edge_path_cmds();
            r.stroke_path(
                &outline_cmds,
                StrokeStyle::new(1.0),
                &Brush::Solid(edge_color),
            );
        }
        let sheen_color = theme::fade(self.pal.sheen, alpha);
        if sheen_color[3] > 0.002 {
            let inner_cmds = shape.inset(0.9).to_edge_path_cmds();
            r.push_clip_rect(Rect {
                left: shape.left - shape.flare,
                top: shape.top,
                right: shape.right + shape.flare,
                bottom: shape.top + shape.height() * 0.42,
            });
            r.stroke_path(
                &inner_cmds,
                StrokeStyle::new(1.4),
                &Brush::Solid(sheen_color),
            );
            r.pop_clip_rect();
        }
    }

    /// Stacked rings of decreasing alpha standing in for a real blur. Cheap,
    /// and at this radius indistinguishable from a Gaussian shadow.
    fn paint_shadow(
        &self,
        r: &mut dyn Renderer2D,
        shape: &NotchShape,
        scene: &Scene,
        expand: f32,
        (win_w, win_h): (u32, u32),
    ) {
        // Build a winding-rule exclusion mask: clockwise outer viewport rect
        // plus counter-clockwise slab and pod silhouettes so shadow never
        // bleeds through translucent glass.
        let w = win_w as f32;
        let h = win_h as f32;
        let mut mask_cmds = Vec::with_capacity(32);
        mask_cmds.push(PathCmd::MoveTo(0.0, 0.0));
        mask_cmds.push(PathCmd::LineTo(w, 0.0));
        mask_cmds.push(PathCmd::LineTo(w, h));
        mask_cmds.push(PathCmd::LineTo(0.0, h));
        mask_cmds.push(PathCmd::Close);
        mask_cmds.extend(shape.to_path_cmds());
        for pod in scene.pods.iter().flatten() {
            mask_cmds.extend(pod.shape.to_path_cmds());
        }

        r.push_clip_path(&mask_cmds);
        self.paint_shadow_rings(r, shape, expand, 1.0);
        for pod in scene.pods.iter().flatten() {
            self.paint_shadow_rings(r, &pod.shape, 0.0, pod.alpha);
        }
        r.pop_clip_path();
    }

    fn paint_shadow_rings(
        &self,
        r: &mut dyn Renderer2D,
        shape: &NotchShape,
        expand: f32,
        opacity: f32,
    ) {
        const RINGS: u32 = 14;
        let spread = theme::shadow_spread(expand);
        let strength = lerp(0.16, 0.34, expand) * self.pal.shadow_strength * opacity;

        for i in (0..RINGS).rev() {
            let f = (i as f32 + 1.0) / RINGS as f32;
            let grow = spread * f;
            let alpha = strength * (1.0 - f).powi(2) / RINGS as f32 * 6.0;
            if alpha <= 0.002 {
                continue;
            }
            let top = if shape.fused() {
                shape.top + shape.flare
            } else {
                shape.top - grow * 0.35
            };
            let rect = Rect {
                left: shape.left - grow,
                top,
                right: shape.right + grow,
                bottom: shape.bottom + grow * 1.25,
            };
            self.fill_rrect(r, rect, shape.radius_bottom + grow, [0.0, 0.0, 0.0, alpha]);
        }
    }

    // -- collapsed ----------------------------------------------------------

    fn paint_collapsed(
        &mut self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        state: &NotchState,
        inputs: &PaintInputs<'_>,
        face: FaceSlot,
    ) {
        let FaceSlot {
            slide,
            shape,
            alpha,
        } = face;
        let family = &cfg.notch.font_family;
        let cy = (shape.top + shape.bottom) * 0.5;

        let notif_store = notify::global_store();
        let store_read = notif_store.read();

        if let Some(toast) = &store_read.active_toast {
            let app_name = &toast.notification.app;
            let title = &toast.notification.title;
            let body = &toast.notification.body;

            let app_color = cfg
                .notch
                .notifications
                .get_app_color(&toast.notification.app);

            // App badge pill on left
            let pill_w = 78.0;
            let pill_h = 20.0;
            let pill_rect = Rect {
                left: shape.left + 12.0,
                top: cy - pill_h * 0.5,
                right: shape.left + 12.0 + pill_w,
                bottom: cy + pill_h * 0.5,
            };
            self.fill_rrect(r, pill_rect, 4.0, theme::fade(app_color, alpha * 0.22));
            self.stroke_rrect(r, pill_rect, 4.0, 1.0, theme::fade(app_color, alpha * 0.6));

            self.label(
                r,
                TextBlock {
                    family,
                    text: &app_name.to_uppercase(),
                    size: theme::SIZE_LABEL - 2.0,
                    weight: FontWeight::Bold,
                    tracking: 0.5,
                    max_w: pill_w - 4.0,
                    x: pill_rect.left + 6.0,
                    y: pill_rect.top + 2.0,
                    color: theme::fade(app_color, alpha),
                },
            );

            // Title + Body text preview
            let text_x = pill_rect.right + 10.0;
            let avail = (shape.right - text_x - 14.0).max(20.0);
            let display_text = if body.trim().is_empty() {
                title.clone()
            } else {
                format!("{} \u{2014} {}", title, body)
            };

            let style = TextStyle {
                family: Some(family.clone()),
                size: theme::SIZE_PILL,
                weight: FontWeight::SemiBold,
                ellipsis: true,
                ..Default::default()
            };
            let th = r.measure_text(&display_text, &style, avail).height;
            self.draw_text_styled(
                r,
                &display_text,
                &style,
                Rect::new(text_x, cy - th * 0.5, text_x + avail, cy + th * 0.5 + 4.0),
                theme::fade(self.pal.text_hi, alpha),
            );
            return;
        }
        // Released before the face is drawn: the Notifications face takes
        // its own read of the same store.
        drop(store_read);

        self.paint_face(
            r,
            cfg,
            state,
            inputs,
            FaceSlot {
                slide,
                shape,
                alpha,
            },
        );
    }

    /// One slide's compact face, laid out inside `shape`: the whole pill, or
    /// one segment of a split pill. Every face sizes itself from the shape it
    /// is given, which is what lets the split pill reuse them unchanged.
    fn paint_face(
        &mut self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        state: &NotchState,
        inputs: &PaintInputs<'_>,
        face: FaceSlot,
    ) {
        let FaceSlot {
            slide,
            shape,
            alpha,
        } = face;
        let s = NotchStrings::for_lang(cfg.language);
        let family = &cfg.notch.font_family;
        let pad = theme::PILL_GUTTER;
        let cx = (shape.left + shape.right) * 0.5;
        let cy = (shape.top + shape.bottom) * 0.5;
        let inner_w = (shape.width() - pad * 2.0).max(10.0);

        match slide {
            SlideKind::Clock => {
                let clock = inputs.clock_override.unwrap_or_else(Clock::now);
                let time = clock.time_string(cfg.notch.clock_24h);

                let style = TextStyle {
                    family: Some(GEIST_MONO.to_string()),
                    size: theme::SIZE_PILL + 1.0,
                    weight: FontWeight::Bold,
                    ..Default::default()
                };
                let measured = r.measure_text(&time, &style, inner_w);
                let (tw, th) = (measured.width, measured.height);

                let suffix = if cfg.notch.clock_24h {
                    String::new()
                } else {
                    s.meridiem(clock.hour24 < 12).to_string()
                };
                let mut suffix_w = 0.0;
                let mut suffix_style = None;
                let mut suffix_h = 0.0;
                if !suffix.is_empty() {
                    let sstyle = TextStyle {
                        family: Some(family.clone()),
                        size: theme::SIZE_LABEL - 0.5,
                        weight: FontWeight::ExtraBold,
                        tracking: 0.8,
                        ..Default::default()
                    };
                    let sm = r.measure_text(&suffix, &sstyle, 60.0);
                    suffix_w = sm.width + 5.0;
                    suffix_h = sm.height;
                    suffix_style = Some(sstyle);
                }

                let total = tw + suffix_w;
                let x = cx - total * 0.5;
                self.draw_text_styled(
                    r,
                    &time,
                    &style,
                    Rect::new(x, cy - th * 0.5, x + tw + 4.0, cy + th * 0.5 + 4.0),
                    theme::fade(self.pal.text_hi, alpha),
                );
                if let Some(sstyle) = suffix_style {
                    let sy = cy - th * 0.5 + (th - suffix_h) * 0.72;
                    self.draw_text_styled(
                        r,
                        &suffix,
                        &sstyle,
                        Rect::new(x + tw + 5.0, sy, x + total + 4.0, sy + suffix_h + 4.0),
                        theme::fade(self.pal.text_lo, alpha),
                    );
                }
            }

            SlideKind::Status => {
                let dot_r = 3.0;
                let dot_x = shape.left + pad + dot_r;
                self.dot(
                    r,
                    dot_x,
                    cy,
                    dot_r,
                    theme::fade(cfg.notch.accent, alpha * self.pulse(state)),
                );

                let text_x = dot_x + dot_r + 9.0;
                let avail = (shape.right - pad - text_x).max(10.0);
                let focus = state.display_focus(cfg);
                let style = TextStyle {
                    family: Some(family.clone()),
                    size: theme::SIZE_PILL,
                    weight: FontWeight::SemiBold,
                    ellipsis: true,
                    ..Default::default()
                };
                let th = r.measure_text(&focus, &style, avail).height;
                self.draw_text_styled(
                    r,
                    &focus,
                    &style,
                    Rect::new(text_x, cy - th * 0.5, text_x + avail, cy + th * 0.5 + 4.0),
                    theme::fade(self.pal.text_hi, alpha),
                );
            }

            SlideKind::Marquee => {
                self.paint_marquee_strip(
                    r,
                    cfg,
                    state,
                    StripSpec {
                        rect: Rect {
                            left: shape.left + 2.0,
                            top: shape.top,
                            right: shape.right - 2.0,
                            bottom: shape.bottom,
                        },
                        size: cfg.marquee.pill_font(theme::SIZE_PILL),
                        alpha,
                        fade_to: cfg.notch.surface,
                    },
                );
            }

            SlideKind::Wallpaper => {
                let art = Rect {
                    left: shape.left + 3.0,
                    top: shape.top + 2.0,
                    right: shape.right - 3.0,
                    bottom: shape.bottom - 3.0,
                };
                let radius = (shape.radius_bottom - 3.0).max(4.0);
                let drawn = self.fill_with_image(r, cfg, inputs, art, radius, alpha);

                let caption = cfg.wallpaper.caption.trim().to_string();

                if drawn {
                    if !caption.is_empty() {
                        self.fill_rrect(r, art, radius, theme::fade(self.pal.scrim, alpha * 0.46));
                        let avail = (art.right - art.left - 16.0).max(10.0);
                        let style = TextStyle {
                            family: Some(family.clone()),
                            size: theme::SIZE_PILL,
                            weight: FontWeight::SemiBold,
                            ellipsis: true,
                            ..Default::default()
                        };
                        let measured = r.measure_text(&caption, &style, avail);
                        let (tw, th) = (measured.width, measured.height);
                        self.draw_text_styled(
                            r,
                            &caption,
                            &style,
                            Rect::new(
                                cx - tw * 0.5,
                                cy - th * 0.5,
                                cx + tw * 0.5 + 4.0,
                                cy + th * 0.5 + 4.0,
                            ),
                            theme::fade([1.0, 1.0, 1.0, 1.0], alpha),
                        );
                    }
                } else {
                    let label = if caption.is_empty() {
                        s.wallpaper_pill_fallback.to_string()
                    } else {
                        caption
                    };
                    let thumb = shape.height() - 12.0;
                    let thumb_rect = Rect {
                        left: shape.left + pad,
                        top: cy - thumb * 0.5,
                        right: shape.left + pad + thumb,
                        bottom: cy + thumb * 0.5,
                    };
                    self.fill_rrect(
                        r,
                        thumb_rect,
                        5.0,
                        theme::fade(cfg.notch.accent, alpha * 0.5),
                    );

                    let text_x = thumb_rect.right + 9.0;
                    let avail = (shape.right - pad - text_x).max(10.0);
                    self.label(
                        r,
                        TextBlock {
                            family,
                            text: &label,
                            size: theme::SIZE_PILL,
                            weight: FontWeight::SemiBold,
                            tracking: 0.0,
                            max_w: avail,
                            x: text_x,
                            y: cy - theme::SIZE_PILL * 0.72,
                            color: theme::fade(self.pal.text_hi, alpha),
                        },
                    );
                }
            }

            SlideKind::Media => {
                let default_media = MediaSnapshot::default();
                let now = inputs.media.unwrap_or(&default_media);
                let wave_w = 15.0;
                let levels = self.wave_levels(state, now.is_playing);
                self.wave(
                    r,
                    WaveSpec {
                        cx: shape.left + pad + wave_w * 0.5,
                        cy,
                        max_h: shape.height() * 0.42,
                        bar_w: 3.0,
                        levels: &levels,
                        color: theme::fade(
                            cfg.notch.accent,
                            alpha * if now.is_playing { 1.0 } else { 0.6 },
                        ),
                    },
                );

                let text_x = shape.left + pad + wave_w + 9.0;
                let controls = now.has_session && shape.width() >= PILL_CONTROLS_MIN_W;
                let right_edge = if controls {
                    let buttons = crate::notch::geom::pill_media_buttons(shape);
                    let glyphs = [
                        "\u{E892}",
                        if now.is_playing {
                            "\u{E769}"
                        } else {
                            "\u{E768}"
                        },
                        "\u{E893}",
                    ];
                    for ((x, y, _), glyph) in buttons.into_iter().zip(glyphs) {
                        self.glyph(r, glyph, 10.5, x, y, theme::fade(self.pal.text_hi, alpha));
                    }
                    buttons[0].0 - 14.0
                } else {
                    shape.right - pad
                };
                let avail = (right_edge - text_x).max(10.0);
                let text = if !now.has_session {
                    s.media_pill_empty.to_string()
                } else if now.artist.trim().is_empty() {
                    now.title.trim().to_string()
                } else {
                    format!("{} \u{2014} {}", now.title.trim(), now.artist.trim())
                };

                let style = TextStyle {
                    family: Some(family.clone()),
                    size: theme::SIZE_PILL,
                    weight: FontWeight::SemiBold,
                    ellipsis: true,
                    ..Default::default()
                };
                let th = r.measure_text(&text, &style, avail).height;
                self.draw_text_styled(
                    r,
                    &text,
                    &style,
                    Rect::new(text_x, cy - th * 0.5, text_x + avail, cy + th * 0.5 + 4.0),
                    theme::fade(self.pal.text_hi, alpha),
                );
            }

            SlideKind::Notifications => {
                let notif_store = notify::global_store();
                let store = notif_store.read();
                let unread = store.unread_count();
                let dot_r = 3.5;
                let dot_x = shape.left + pad + dot_r;
                let has_unread = unread > 0;
                self.dot(
                    r,
                    dot_x,
                    cy,
                    dot_r,
                    theme::fade(
                        if has_unread {
                            [0.22, 0.74, 0.97, 1.0]
                        } else {
                            self.pal.text_lo
                        },
                        alpha * if has_unread { self.pulse(state) } else { 0.7 },
                    ),
                );

                let text_x = dot_x + dot_r + 9.0;
                let avail = (shape.right - pad - text_x).max(10.0);
                let text = if let Some(latest) = store.items.first() {
                    format!("{}: {}", latest.app, latest.title)
                } else {
                    s.notif_pill_empty.to_string()
                };

                let style = TextStyle {
                    family: Some(family.clone()),
                    size: theme::SIZE_PILL,
                    weight: FontWeight::SemiBold,
                    ellipsis: true,
                    ..Default::default()
                };
                let th = r.measure_text(&text, &style, avail).height;
                self.draw_text_styled(
                    r,
                    &text,
                    &style,
                    Rect::new(text_x, cy - th * 0.5, text_x + avail, cy + th * 0.5 + 4.0),
                    theme::fade(self.pal.text_hi, alpha),
                );
            }

            SlideKind::Usage => {
                let store = notify::provider_usage_store().read().clone();
                let providers = notify::visible_providers(&store, &cfg.notch.usage.providers);
                let is_stale = !providers.is_empty()
                    && (providers.iter().any(|p| p.stale) || !store.last_poll_ok);
                let picked = providers.iter().max_by(|a, b| {
                    let pa = usage_provider_peak_pct(a).unwrap_or(-1.0);
                    let pb = usage_provider_peak_pct(b).unwrap_or(-1.0);
                    pa.total_cmp(&pb)
                });
                let dot_r = 3.0;
                let dot_x = shape.left + pad + dot_r;
                let dot_color = if is_stale {
                    theme::fade([0.96, 0.62, 0.04, 1.0], alpha * 0.9)
                } else if let Some(top) = picked {
                    theme::fade(usage_provider_color(&top.id, cfg.notch.accent), alpha * 0.9)
                } else {
                    theme::fade(cfg.notch.accent, alpha * 0.8)
                };
                self.dot(r, dot_x, cy, dot_r, dot_color);

                let text_x = dot_x + dot_r + 9.0;
                let avail = (shape.right - pad - text_x).max(10.0);
                let text = match picked {
                    Some(top) => match usage_provider_peak_pct(top) {
                        Some(pct) => format!("{} {:.0}%", top.label, pct.clamp(0.0, 100.0)),
                        None => match top.cost_usd {
                            Some(cost) => format!("{} ${:.2}", top.label, cost),
                            None => top.label.clone(),
                        },
                    },
                    None => s.usage_pill_fallback.to_string(),
                };

                let style = TextStyle {
                    family: Some(family.clone()),
                    size: theme::SIZE_PILL,
                    weight: FontWeight::SemiBold,
                    ellipsis: true,
                    ..Default::default()
                };
                let th = r.measure_text(&text, &style, avail).height;
                self.draw_text_styled(
                    r,
                    &text,
                    &style,
                    Rect::new(text_x, cy - th * 0.5, text_x + avail, cy + th * 0.5 + 4.0),
                    theme::fade(self.pal.text_hi, alpha),
                );
            }

            SlideKind::Stats => {
                let default_stats = StatsView::default();
                let stats = inputs.stats.unwrap_or(&default_stats);
                let metrics = [
                    ("CPU", stats.cpu_pct),
                    ("RAM", stats.ram_pct),
                    ("GPU", stats.gpu_pct),
                ];
                let content_left = shape.left + pad;
                let content_right = shape.right - pad;

                struct Column {
                    label_text: &'static str,
                    label_style: TextStyle,
                    label_w: f32,
                    value_text: String,
                    value_style: TextStyle,
                    value_size: Size,
                }
                impl Column {
                    fn width(&self) -> f32 {
                        self.label_w.max(self.value_size.width)
                    }
                }
                let columns: Vec<Column> = metrics
                    .into_iter()
                    .map(|(name, value)| {
                        let value_text = value
                            .map(|pct| format!("{pct:.0}%"))
                            .unwrap_or_else(|| "\u{2014}".to_string());
                        let (label_style, label_sz) =
                            self.measure_text(r, family, name, 8.0, FontWeight::Bold);
                        let (value_style, value_size) =
                            self.measure_text(r, GEIST_MONO, &value_text, 14.5, FontWeight::Medium);
                        Column {
                            label_text: name,
                            label_style,
                            label_w: label_sz.width,
                            value_text,
                            value_style,
                            value_size,
                        }
                    })
                    .collect();
                let (w0, w1, w2) = (columns[0].width(), columns[1].width(), columns[2].width());
                let centres = [
                    content_left + w0 * 0.5,
                    (content_left + w0 + content_right - w2) * 0.5,
                    content_right - w2 * 0.5,
                ];
                let edges = [
                    (centres[0] + w0 * 0.5, centres[1] - w1 * 0.5),
                    (centres[1] + w1 * 0.5, centres[2] - w2 * 0.5),
                ];

                for (column, centre) in columns.iter().zip(centres) {
                    let lx = centre - column.label_w * 0.5;
                    self.draw_text_styled(
                        r,
                        column.label_text,
                        &column.label_style,
                        Rect::new(lx, cy - 14.0, lx + column.label_w + 4.0, cy),
                        theme::fade(self.pal.text_lo, alpha),
                    );
                    let vx = centre - column.value_size.width * 0.5;
                    let vy = cy + 4.5 - column.value_size.height * 0.5;
                    self.draw_text_styled(
                        r,
                        &column.value_text,
                        &column.value_style,
                        Rect::new(
                            vx,
                            vy,
                            vx + column.value_size.width + 4.0,
                            vy + column.value_size.height + 4.0,
                        ),
                        theme::fade(self.pal.text_hi, alpha),
                    );
                }
                for (left, right) in edges {
                    let x = ((left + right) * 0.5).round();
                    self.fill_rrect(
                        r,
                        Rect {
                            left: x,
                            top: cy - 10.0,
                            right: x + 1.0,
                            bottom: cy + 11.0,
                        },
                        0.5,
                        theme::fade(self.pal.rule, alpha),
                    );
                }
            }

            SlideKind::Timer => {
                let view = timer::view(&cfg.notch.timer);
                let tone = if view.phase == Phase::Focus {
                    cfg.notch.accent
                } else {
                    BREAK_GREEN
                };
                let left = shape.left + pad;
                self.dot(r, left + 4.0, cy, 3.5, theme::fade(tone, alpha));
                let word = if !view.running && view.progress() > 0.0 {
                    s.timer_paused_pill
                } else if view.phase == Phase::Focus {
                    s.timer_focus
                } else {
                    s.timer_break_pill
                };
                self.label(
                    r,
                    TextBlock {
                        family,
                        text: word,
                        size: theme::SIZE_LABEL - 1.0,
                        weight: FontWeight::ExtraBold,
                        tracking: theme::TRACK_LABEL,
                        max_w: inner_w * 0.5,
                        x: left + 14.0,
                        y: cy - 7.0,
                        color: theme::fade(self.pal.text_lo, alpha),
                    },
                );
                let clock_str = view.clock();
                let (style, sz) =
                    self.measure_text(r, GEIST_MONO, &clock_str, 14.5, FontWeight::Medium);
                let x = shape.right - pad - sz.width;
                let y = cy - sz.height * 0.5;
                self.draw_text_styled(
                    r,
                    &clock_str,
                    &style,
                    Rect::new(x, y, x + sz.width + 4.0, y + sz.height + 4.0),
                    theme::fade(self.pal.text_hi, alpha),
                );
            }

            SlideKind::Calendar => {
                let now = calendar::now_local();
                let soon = calendar::upcoming(now, 5);
                let next = soon.iter().find(|e| !e.all_day).or(soon.first()).cloned();
                let (lead, title, tone) = match &next {
                    Some(ev) if ev.all_day => (
                        s.cal_today_pill.to_owned(),
                        ev.title.clone(),
                        cfg.notch.accent,
                    ),
                    Some(ev) if ev.start <= now => {
                        (s.cal_now.to_owned(), ev.title.clone(), BREAK_GREEN)
                    }
                    Some(ev) => (
                        s.span_short(ev.start - now).to_uppercase(),
                        ev.title.clone(),
                        cfg.notch.accent,
                    ),
                    None => (
                        s.cal_cal_short.to_owned(),
                        s.cal_no_events.to_owned(),
                        self.pal.text_lo,
                    ),
                };
                let left = shape.left + pad;
                let (_, lead_sz) =
                    self.measure_text(r, family, &lead, theme::SIZE_LABEL, FontWeight::ExtraBold);
                let lead_w = lead_sz.width.max(1.0);
                self.label(
                    r,
                    TextBlock {
                        family,
                        text: &lead,
                        size: theme::SIZE_LABEL,
                        weight: FontWeight::ExtraBold,
                        tracking: 0.0,
                        max_w: inner_w,
                        x: left,
                        y: cy - 7.0,
                        color: theme::fade(tone, alpha),
                    },
                );
                self.label(
                    r,
                    TextBlock {
                        family,
                        text: &title,
                        size: theme::SIZE_PILL - 1.0,
                        weight: FontWeight::SemiBold,
                        tracking: 0.0,
                        max_w: (inner_w - lead_w - 10.0).max(10.0),
                        x: left + lead_w + 10.0,
                        y: cy - 8.5,
                        color: theme::fade(self.pal.text_hi, alpha),
                    },
                );
            }

            SlideKind::Controls => {
                let states = inputs.toggles;
                let step = inner_w / Toggle::ALL.len() as f32;
                for (i, toggle) in Toggle::ALL.into_iter().enumerate() {
                    let on = states.get(toggle).unwrap_or(false);
                    let x = shape.left + pad + step * (i as f32 + 0.5);
                    let color = if on {
                        theme::fade(cfg.notch.accent, alpha)
                    } else {
                        theme::fade(self.pal.text_lo, alpha)
                    };
                    self.glyph(r, toggle.glyph(on), 13.0, x, cy, color);
                }
            }

            SlideKind::Shelf => {
                let count = crate::notch::shelf::snapshot().pinned.len();
                self.glyph(
                    r,
                    "\u{E718}",
                    11.0,
                    shape.left + pad + 6.0,
                    cy,
                    theme::fade(cfg.notch.accent, alpha),
                );
                let text = s.shelf_pinned(count);
                self.label(
                    r,
                    TextBlock {
                        family,
                        text: &text,
                        size: theme::SIZE_PILL,
                        weight: FontWeight::SemiBold,
                        tracking: 0.0,
                        max_w: (inner_w - 20.0).max(10.0),
                        x: shape.left + pad + 20.0,
                        y: cy - theme::SIZE_PILL * 0.72,
                        color: theme::fade(self.pal.text_hi, alpha),
                    },
                );
            }

            SlideKind::Clipboard => {
                self.glyph(
                    r,
                    "\u{E77F}",
                    11.0,
                    shape.left + pad + 6.0,
                    cy,
                    theme::fade(cfg.notch.accent, alpha),
                );
                let text = if !cfg.notch.clipboard.enabled {
                    s.clip_pill_off.to_owned()
                } else {
                    inputs
                        .clipboard_latest
                        .map(one_line_clipboard)
                        .unwrap_or_else(|| s.clip_pill_empty.to_owned())
                };
                self.label(
                    r,
                    TextBlock {
                        family,
                        text: &text,
                        size: theme::SIZE_PILL,
                        weight: FontWeight::SemiBold,
                        tracking: 0.0,
                        max_w: (inner_w - 20.0).max(10.0),
                        x: shape.left + pad + 20.0,
                        y: cy - theme::SIZE_PILL * 0.72,
                        color: theme::fade(self.pal.text_hi, alpha),
                    },
                );
            }
        }
    }

    // -- split pill and pods ------------------------------------------------

    fn paint_split(
        &mut self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        state: &NotchState,
        inputs: &PaintInputs<'_>,
        face: FaceSlot,
        scene: &Scene,
    ) {
        let FaceSlot {
            slide: center,
            shape,
            alpha,
        } = face;
        let [left, right] = scene.segments;
        let middle = NotchShape {
            left: left.map(|s| s.right).unwrap_or(shape.left),
            right: right.map(|s| s.left).unwrap_or(shape.right),
            ..shape
        };
        self.paint_clipped_face(
            r,
            cfg,
            state,
            inputs,
            FaceSlot {
                slide: center,
                shape: middle,
                alpha,
            },
        );

        let cy = (shape.top + shape.bottom) * 0.5;
        let rule_half = shape.height() * 0.22;
        for (segment, inner_edge) in [
            (left, left.map(|s| s.right)),
            (right, right.map(|s| s.left)),
        ] {
            let (Some(segment), Some(edge)) = (segment, inner_edge) else {
                continue;
            };
            let part = NotchShape {
                left: segment.left,
                right: segment.right,
                ..shape
            };
            let shown = alpha * segment.alpha;
            self.paint_clipped_face(
                r,
                cfg,
                state,
                inputs,
                FaceSlot {
                    slide: segment.kind,
                    shape: part,
                    alpha: shown,
                },
            );
            self.fill_rrect(
                r,
                Rect {
                    left: edge - 0.5,
                    top: cy - rule_half,
                    right: edge + 0.5,
                    bottom: cy + rule_half,
                },
                0.5,
                theme::fade(self.pal.rule, shown),
            );
        }
    }

    fn paint_clipped_face(
        &mut self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        state: &NotchState,
        inputs: &PaintInputs<'_>,
        face: FaceSlot,
    ) {
        let FaceSlot {
            slide,
            shape,
            alpha,
        } = face;
        if alpha <= 0.004 || shape.width() < 8.0 {
            return;
        }
        let shape = match slide {
            SlideKind::Marquee | SlideKind::Wallpaper => {
                let inset =
                    (layout::SEGMENT_PADDING - 2.5).min((shape.width() - 8.0).max(0.0) * 0.5);
                NotchShape {
                    left: shape.left + inset,
                    right: shape.right - inset,
                    ..shape
                }
            }
            _ => shape,
        };
        r.push_clip_rect(Rect {
            left: shape.left,
            top: shape.top,
            right: shape.right,
            bottom: shape.bottom,
        });
        self.paint_face(
            r,
            cfg,
            state,
            inputs,
            FaceSlot {
                slide,
                shape,
                alpha,
            },
        );
        r.pop_clip_rect();
    }

    fn paint_pod_face(
        &mut self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        state: &NotchState,
        inputs: &PaintInputs<'_>,
        pod: &PodDraw,
    ) {
        let alpha = pod.alpha;
        if alpha <= 0.004 {
            return;
        }
        let shape = &pod.shape;
        let cy = (shape.top + shape.bottom) * 0.5;
        let glyph_x = shape.left + 15.0;
        let text_right = shape.right - 11.0;

        r.push_clip_rect(Rect {
            left: shape.left,
            top: shape.top,
            right: shape.right,
            bottom: shape.bottom,
        });

        let readout = match pod.kind {
            PodKind::Timer => {
                let view = timer::view(&cfg.notch.timer);
                let tone = if view.phase == Phase::Focus {
                    cfg.notch.accent
                } else {
                    BREAK_GREEN
                };
                self.progress_ring(
                    r,
                    RingSpec {
                        x: glyph_x,
                        y: cy,
                        radius: 6.0,
                        progress: view.progress(),
                        tone,
                        alpha,
                    },
                );
                Some(view.clock())
            }
            PodKind::Agent => {
                let activity = notify::current_activity();
                let tone = activity
                    .as_ref()
                    .map(|a| cfg.notch.notifications.get_app_color(&a.app))
                    .unwrap_or(cfg.notch.accent);
                self.ring(r, glyph_x, cy, 6.0, 1.6, theme::fade(tone, alpha * 0.45));
                self.dot(r, glyph_x, cy, 3.2, theme::fade(tone, alpha));
                activity.map(|a| elapsed_text(a.elapsed_secs()))
            }
            PodKind::Calendar => {
                let s = NotchStrings::for_lang(cfg.language);
                let now = calendar::now_local();
                let next = calendar::upcoming(now, 3).into_iter().find(|e| !e.all_day);
                let (word, tone) = match &next {
                    Some(ev) if ev.start <= now => (s.cal_now.to_owned(), BREAK_GREEN),
                    Some(ev) => (s.span_short(ev.start - now), cfg.notch.accent),
                    None => ("--".to_owned(), self.pal.text_lo),
                };
                self.dot(r, glyph_x, cy, 3.5, theme::fade(tone, alpha));
                Some(word)
            }
            PodKind::Media => {
                let default_media = MediaSnapshot::default();
                let now = inputs.media.unwrap_or(&default_media);
                let side = (shape.height() - 10.0).max(8.0);
                let art = Rect {
                    left: shape.left + 9.0,
                    top: cy - side * 0.5,
                    right: shape.left + 9.0 + side,
                    bottom: cy + side * 0.5,
                };
                if !self.fill_media_art(r, inputs, art, 5.0, alpha) {
                    self.fill_rrect(r, art, 5.0, theme::fade(self.pal.well, alpha * 2.2));
                    self.glyph(
                        r,
                        "\u{E8D6}",
                        side * 0.55,
                        (art.left + art.right) * 0.5,
                        cy,
                        theme::fade(self.pal.text_mid, alpha),
                    );
                }
                let wave_w = 15.0;
                let levels = self.wave_levels(state, now.is_playing);
                self.wave(
                    r,
                    WaveSpec {
                        cx: shape.right - 11.0 - wave_w * 0.5,
                        cy,
                        max_h: shape.height() * 0.42,
                        bar_w: 3.0,
                        levels: &levels,
                        color: theme::fade(
                            cfg.notch.accent,
                            alpha * if now.is_playing { 1.0 } else { 0.6 },
                        ),
                    },
                );
                None
            }
        };

        if let Some(text) = readout {
            let (style, sz) = self.measure_text(r, GEIST_MONO, &text, 12.0, FontWeight::Medium);
            let x = text_right - sz.width;
            let y = cy - sz.height * 0.5;
            self.draw_text_styled(
                r,
                &text,
                &style,
                Rect::new(x, y, x + sz.width + 4.0, y + sz.height + 4.0),
                theme::fade(self.pal.text_hi, alpha),
            );
        }
        r.pop_clip_rect();
    }

    fn progress_ring(&self, r: &mut dyn Renderer2D, ring: RingSpec) {
        let RingSpec {
            x,
            y,
            radius,
            progress,
            tone,
            alpha,
        } = ring;
        self.ring(r, x, y, radius, 1.8, theme::fade(self.pal.rule, alpha));
        let sweep = progress.clamp(0.0, 1.0) * std::f32::consts::TAU;
        if sweep <= 0.01 {
            return;
        }
        let steps = ((sweep / std::f32::consts::TAU) * 32.0).ceil().max(1.0) as usize;
        let at = |a: f32| {
            let a = a - std::f32::consts::FRAC_PI_2;
            (x + radius * a.cos(), y + radius * a.sin())
        };
        let mut from = at(0.0);
        for i in 1..=steps {
            let to = at(sweep * i as f32 / steps as f32);
            self.line(r, from, to, 1.8, theme::fade(tone, alpha));
            from = to;
        }
    }

    // -- expanded carousel --------------------------------------------------

    fn paint_carousel(
        &mut self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        state: &NotchState,
        inputs: &PaintInputs<'_>,
        spec: CarouselSpec<'_>,
    ) {
        let CarouselSpec {
            slides,
            shape,
            alpha,
        } = spec;
        let pos = state.carousel.value;
        let width = shape.width();

        for (i, slide) in slides.iter().enumerate() {
            let delta = i as f32 - pos;
            if delta.abs() > 1.05 {
                continue; // off-stage
            }

            let travel = delta * width * 0.62;
            let slide_alpha = alpha * (1.0 - delta.abs()).clamp(0.0, 1.0).powf(1.4);
            if slide_alpha <= 0.006 {
                continue;
            }

            let panel = NotchShape {
                left: shape.left + travel,
                top: shape.top,
                right: shape.right + travel,
                bottom: shape.bottom,
                ..shape
            };

            self.paint_slide(
                r,
                cfg,
                state,
                inputs,
                FaceSlot {
                    slide: *slide,
                    shape: panel,
                    alpha: slide_alpha,
                },
            );
        }

        if slides.len() > 1 {
            self.paint_pagination(r, cfg, slides.len(), pos, shape, alpha);
        }
    }

    fn paint_slide(
        &mut self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        state: &NotchState,
        inputs: &PaintInputs<'_>,
        face: FaceSlot,
    ) {
        let FaceSlot {
            slide,
            shape: panel,
            alpha,
        } = face;
        let rise = (1.0 - alpha) * 12.0;
        let raw = crate::notch::geom::slide_body(panel);
        let body = Rect {
            top: raw.top + rise,
            bottom: raw.bottom + rise,
            ..raw
        };

        match slide {
            SlideKind::Status => self.paint_status(r, cfg, state, body, alpha),
            SlideKind::Clock => self.paint_clock(r, cfg, inputs, body, alpha),
            SlideKind::Marquee => self.paint_marquee(r, cfg, state, body, alpha),
            SlideKind::Wallpaper => self.paint_wallpaper(r, cfg, inputs, panel, body, alpha),
            SlideKind::Media => self.paint_now_playing(r, cfg, state, inputs, body, alpha),
            SlideKind::Shelf => self.paint_shelf(r, cfg, body, alpha),
            SlideKind::Clipboard => self.paint_clipboard(r, cfg, inputs, body, alpha),
            SlideKind::Notifications => self.paint_notifications(r, cfg, state, body, alpha),
            SlideKind::Usage => self.paint_usage(r, cfg, state, body, alpha),
            SlideKind::Stats => self.paint_stats(r, cfg, inputs, body, alpha),
            SlideKind::Timer => self.paint_timer(r, cfg, body, alpha),
            SlideKind::Calendar => self.paint_calendar(r, cfg, body, alpha),
            SlideKind::Controls => self.paint_controls(r, cfg, inputs, body, alpha),
        }
    }

    fn paint_timer(&mut self, r: &mut dyn Renderer2D, cfg: &AppConfig, body: Rect, alpha: f32) {
        let s = NotchStrings::for_lang(cfg.language);
        let family = &cfg.notch.font_family;
        let view = timer::view(&cfg.notch.timer);
        let tone = if view.phase == Phase::Focus {
            cfg.notch.accent
        } else {
            BREAK_GREEN
        };

        let heading = if view.phase == Phase::Focus {
            s.timer_round(view.round, view.rounds)
        } else {
            s.phase_label(view.phase).to_owned()
        };
        self.label(
            r,
            TextBlock {
                family,
                text: &heading,
                size: theme::SIZE_LABEL,
                weight: FontWeight::ExtraBold,
                tracking: theme::TRACK_LABEL,
                max_w: body.right - body.left,
                x: body.left,
                y: body.top + 2.0,
                color: theme::fade(tone, alpha),
            },
        );

        let cx = (body.left + body.right) * 0.5;
        let buttons = crate::notch::geom::timer_buttons(body);
        let (_, button_y, button_r) = buttons[1];
        let clock_mid = (body.top + 18.0 + button_y - button_r - 22.0) * 0.5;
        let clock_str = view.clock();
        let (style, sz) = self.measure_text(
            r,
            GEIST_MONO,
            &clock_str,
            theme::SIZE_CLOCK,
            FontWeight::ExtraBold,
        );
        let dim = if view.running { 1.0 } else { 0.62 };
        let x = cx - sz.width * 0.5;
        let y = clock_mid - sz.height * 0.5;
        self.draw_text_styled(
            r,
            &clock_str,
            &style,
            Rect::new(x, y, x + sz.width + 4.0, y + sz.height + 4.0),
            theme::fade(self.pal.text_hi, alpha * dim),
        );

        // Progress through the phase.
        let bar_w = ((body.right - body.left) * 0.62).min(320.0);
        let bar_y = clock_mid + theme::SIZE_CLOCK * 0.5 + 6.0;
        let bar = Rect {
            left: cx - bar_w * 0.5,
            top: bar_y,
            right: cx + bar_w * 0.5,
            bottom: bar_y + 4.0,
        };
        self.fill_rrect(r, bar, 2.0, theme::fade(self.pal.text_hi, alpha * 0.32));
        let done = Rect {
            right: bar.left + bar_w * view.progress().clamp(0.0, 1.0),
            ..bar
        };
        self.fill_rrect(r, done, 2.0, theme::fade(tone, alpha));

        // Reset / start-pause / skip.
        let glyphs = [
            "\u{E72C}",
            if view.running { "\u{E769}" } else { "\u{E768}" },
            "\u{E893}",
        ];
        for (i, ((bx, by, rad), g)) in buttons.into_iter().zip(glyphs).enumerate() {
            let main = i == 1;
            let fill = if main {
                theme::fade(tone, alpha)
            } else {
                theme::fade(self.pal.well, alpha * 1.6)
            };
            self.dot(r, bx, by, rad, fill);
            let ink = if main {
                [0.04, 0.04, 0.06, alpha]
            } else {
                theme::fade(self.pal.text_hi, alpha * 0.82)
            };
            self.glyph(r, g, if main { 13.0 } else { 11.0 }, bx, by, ink);
        }
    }

    fn paint_calendar(&mut self, r: &mut dyn Renderer2D, cfg: &AppConfig, body: Rect, alpha: f32) {
        use crate::notch::calendar::Status;
        let s = NotchStrings::for_lang(cfg.language);
        let family = &cfg.notch.font_family;
        let now = calendar::now_local();
        let mut events = calendar::upcoming(now, 5);
        let width = body.right - body.left;
        if let Some(i) = events.iter().position(|e| !e.all_day) {
            let timed = events.remove(i);
            events.insert(0, timed);
        }

        let Some(next) = events.first() else {
            let (head, line) = match calendar::status() {
                Status::Unset => (s.cal_heading, s.cal_unset_body),
                Status::Loading => (s.cal_heading, s.cal_loading_body),
                Status::Failed(_) => (s.cal_heading, s.cal_failed_body),
                Status::Ready => (s.cal_all_clear, s.cal_ready_empty),
            };
            self.label(
                r,
                TextBlock {
                    family,
                    text: head,
                    size: theme::SIZE_LABEL,
                    weight: FontWeight::ExtraBold,
                    tracking: theme::TRACK_LABEL,
                    max_w: width,
                    x: body.left,
                    y: body.top + 2.0,
                    color: theme::fade(self.pal.text_lo, alpha),
                },
            );
            self.paragraph(
                r,
                TextBlock {
                    family,
                    text: line,
                    size: theme::SIZE_BODY + 1.0,
                    weight: FontWeight::SemiBold,
                    tracking: 0.0,
                    max_w: width,
                    x: body.left,
                    y: body.top + 22.0,
                    color: theme::fade(self.pal.text_hi, alpha),
                },
            );
            return;
        };

        let live = next.start <= now;
        let when = if next.all_day {
            s.cal_all_day_upper.to_owned()
        } else if live {
            s.cal_now_left(next.end - now)
        } else {
            s.cal_in(next.start - now)
        };
        let tone = if live { BREAK_GREEN } else { cfg.notch.accent };
        self.label(
            r,
            TextBlock {
                family,
                text: &when,
                size: theme::SIZE_LABEL,
                weight: FontWeight::ExtraBold,
                tracking: theme::TRACK_LABEL,
                max_w: width,
                x: body.left,
                y: body.top + 2.0,
                color: theme::fade(tone, alpha),
            },
        );

        let title_h = self.label(
            r,
            TextBlock {
                family,
                text: &next.title,
                size: theme::SIZE_LEAD + 2.0,
                weight: FontWeight::SemiBold,
                tracking: 0.0,
                max_w: width,
                x: body.left,
                y: body.top + 20.0,
                color: theme::fade(self.pal.text_hi, alpha),
            },
        );
        let mut detail = event_time_range(next, cfg.notch.clock_24h, now, cfg.language);
        if !next.location.is_empty() {
            detail = format!("{detail}  \u{00B7}  {}", next.location);
        }
        let detail_y = body.top + 24.0 + title_h;
        self.label(
            r,
            TextBlock {
                family,
                text: &detail,
                size: theme::SIZE_BODY - 1.0,
                weight: FontWeight::Medium,
                tracking: 0.0,
                max_w: width,
                x: body.left,
                y: detail_y,
                color: theme::fade(self.pal.text_mid, alpha),
            },
        );

        // What comes after it.
        let mut y = detail_y + 28.0;
        if events.len() > 1 && y + 20.0 < body.bottom {
            self.fill_rrect(
                r,
                Rect {
                    left: body.left,
                    top: y,
                    right: body.right,
                    bottom: y + 1.0,
                },
                0.5,
                theme::fade(self.pal.rule, alpha),
            );
            y += 10.0;
        }
        for ev in events.iter().skip(1) {
            if y + 18.0 > body.bottom {
                break;
            }
            let time = if ev.all_day {
                format!(
                    "{} {}",
                    day_word(ev.start, now, cfg.language),
                    s.cal_all_day_lower
                )
            } else {
                format!(
                    "{} {}",
                    day_word(ev.start, now, cfg.language),
                    clock_text(ev.start, cfg.notch.clock_24h, cfg.language)
                )
            };
            let time_w = 118.0;
            self.label(
                r,
                TextBlock {
                    family: GEIST_MONO,
                    text: &time,
                    size: theme::SIZE_BODY - 2.0,
                    weight: FontWeight::Medium,
                    tracking: 0.0,
                    max_w: time_w,
                    x: body.left,
                    y: y + 1.0,
                    color: theme::fade(self.pal.text_lo, alpha),
                },
            );
            self.label(
                r,
                TextBlock {
                    family,
                    text: &ev.title,
                    size: theme::SIZE_BODY - 1.0,
                    weight: FontWeight::SemiBold,
                    tracking: 0.0,
                    max_w: width - time_w,
                    x: body.left + time_w,
                    y,
                    color: theme::fade(self.pal.text_hi, alpha * 0.9),
                },
            );
            y += 22.0;
        }
    }

    fn paint_controls(
        &mut self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        inputs: &PaintInputs<'_>,
        body: Rect,
        alpha: f32,
    ) {
        let s = NotchStrings::for_lang(cfg.language);
        let family = &cfg.notch.font_family;
        let states = inputs.toggles;
        self.label(
            r,
            TextBlock {
                family,
                text: s.toggles_heading,
                size: theme::SIZE_LABEL,
                weight: FontWeight::ExtraBold,
                tracking: theme::TRACK_LABEL,
                max_w: body.right - body.left,
                x: body.left,
                y: body.top + 2.0,
                color: theme::fade(self.pal.text_lo, alpha),
            },
        );

        let tiles = crate::notch::geom::toggle_tiles(body);
        for (toggle, tile) in Toggle::ALL.into_iter().zip(tiles) {
            let state = states.get(toggle);
            let on = state.unwrap_or(false);
            if on {
                self.fill_rrect(r, tile, 14.0, theme::fade(cfg.notch.accent, alpha * 0.92));
            } else {
                self.fill_rrect(r, tile, 14.0, theme::fade(self.pal.text_hi, alpha * 0.26));
                self.stroke_rrect(
                    r,
                    tile,
                    14.0,
                    1.0,
                    theme::fade(self.pal.text_hi, alpha * 0.34),
                );
            }
            let ink = if on {
                [0.04, 0.04, 0.06, alpha]
            } else {
                theme::fade(self.pal.text_hi, alpha)
            };
            let sub = if on {
                [0.04, 0.04, 0.06, alpha * 0.68]
            } else {
                theme::fade(self.pal.text_lo, alpha)
            };
            self.glyph(
                r,
                toggle.glyph(on),
                17.0,
                tile.left + 23.0,
                tile.top + 23.0,
                ink,
            );
            let text_y = tile.bottom - 38.0;
            let text_w = tile.right - tile.left - 20.0;
            self.label(
                r,
                TextBlock {
                    family,
                    text: toggle.label_for(cfg.language),
                    size: theme::SIZE_BODY - 1.0,
                    weight: FontWeight::SemiBold,
                    tracking: 0.0,
                    max_w: text_w,
                    x: tile.left + 12.0,
                    y: text_y,
                    color: ink,
                },
            );
            let word = match (toggle, state) {
                (_, None) => s.toggle_unavailable,
                (Toggle::Mic | Toggle::Sound, Some(false)) => s.toggle_muted,
                (_, Some(true)) => s.toggle_on,
                (_, Some(false)) => s.toggle_off,
            };
            self.label(
                r,
                TextBlock {
                    family,
                    text: word,
                    size: theme::SIZE_LABEL,
                    weight: FontWeight::Medium,
                    tracking: 0.0,
                    max_w: text_w,
                    x: tile.left + 12.0,
                    y: text_y + 17.0,
                    color: sub,
                },
            );
        }
    }

    fn paint_usage(
        &mut self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        state: &NotchState,
        body: Rect,
        alpha: f32,
    ) {
        let s = NotchStrings::for_lang(cfg.language);
        let family = &cfg.notch.font_family;
        let store = notify::provider_usage_store().read().clone();
        let providers = notify::visible_providers(&store, &cfg.notch.usage.providers);
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        let per_page = layout::usage_rows_per_page(body).max(1);
        let total_pages = providers.len().div_ceil(per_page);
        let page = if total_pages > 0 {
            state.usage_page % total_pages
        } else {
            0
        };
        let is_stale =
            !providers.is_empty() && (providers.iter().any(|p| p.stale) || !store.last_poll_ok);

        self.label(
            r,
            TextBlock {
                family,
                text: s.usage_title,
                size: theme::SIZE_LABEL,
                weight: FontWeight::ExtraBold,
                tracking: theme::TRACK_LABEL,
                max_w: (body.right - body.left - 120.0).max(60.0),
                x: body.left,
                y: body.top,
                color: theme::fade(self.pal.text_lo, alpha * 0.9),
            },
        );

        let mut right_cursor = body.right;
        if total_pages > 1 {
            let (prev_r, next_r) = layout::usage_page_rects(body);
            let btn_bg = theme::fade(self.pal.well, alpha * 1.8);
            self.fill_rrect(r, prev_r, 4.0, btn_bg);
            self.fill_rrect(r, next_r, 4.0, btn_bg);

            let glyph_style = TextStyle {
                family: Some(family.clone()),
                size: 11.5,
                weight: FontWeight::SemiBold,
                align: TextAlign::Center,
                valign: TextVAlign::Center,
                ..Default::default()
            };
            self.draw_text_styled(
                r,
                "\u{2039}",
                &glyph_style,
                prev_r,
                theme::fade(self.pal.text_hi, alpha * 0.85),
            );
            self.draw_text_styled(
                r,
                "\u{203A}",
                &glyph_style,
                next_r,
                theme::fade(self.pal.text_hi, alpha * 0.85),
            );

            let count_rect = Rect::new(prev_r.right, prev_r.top, next_r.left, prev_r.bottom);
            let count_style = TextStyle {
                family: Some(GEIST_MONO.to_string()),
                size: 9.5,
                weight: FontWeight::SemiBold,
                align: TextAlign::Center,
                valign: TextVAlign::Center,
                ..Default::default()
            };
            self.draw_text_styled(
                r,
                &format!("{}/{}", page + 1, total_pages),
                &count_style,
                count_rect,
                theme::fade(self.pal.text_mid, alpha * 0.9),
            );
            right_cursor = prev_r.left - 8.0;
        }

        if is_stale {
            let stale_style = TextStyle {
                family: Some(GEIST_MONO.to_string()),
                size: 8.5,
                weight: FontWeight::Bold,
                align: TextAlign::Center,
                valign: TextVAlign::Center,
                ..Default::default()
            };
            let measured = r.measure_text(s.usage_stale, &stale_style, 100.0);
            let badge_w = (measured.width + 12.0).max(40.0);
            let badge_rect = Rect::new(
                right_cursor - badge_w,
                body.top - 1.0,
                right_cursor,
                body.top + 15.0,
            );
            self.fill_rrect(
                r,
                badge_rect,
                4.0,
                theme::fade([0.96, 0.62, 0.04, 1.0], alpha * 0.22),
            );
            self.draw_text_styled(
                r,
                s.usage_stale,
                &stale_style,
                badge_rect,
                theme::fade([0.98, 0.76, 0.24, 1.0], alpha * 0.95),
            );
        }

        if providers.is_empty() {
            self.label(
                r,
                TextBlock {
                    family,
                    text: s.usage_no_data_title,
                    size: theme::SIZE_BODY,
                    weight: FontWeight::SemiBold,
                    tracking: 0.0,
                    max_w: body.right - body.left,
                    x: body.left,
                    y: body.top + 32.0,
                    color: theme::fade(self.pal.text_hi, alpha * 0.88),
                },
            );
            let hint_style = TextStyle {
                family: Some(family.clone()),
                size: theme::SIZE_LABEL,
                weight: FontWeight::Normal,
                wrap: true,
                ..Default::default()
            };
            self.draw_text_styled(
                r,
                s.usage_no_data_hint,
                &hint_style,
                Rect::new(body.left, body.top + 54.0, body.right, body.bottom),
                theme::fade(self.pal.text_mid, alpha * 0.85),
            );
            return;
        }

        let start = page * per_page;
        let end = (start + per_page).min(providers.len());
        let slice = &providers[start..end];
        let top_y = body.top + 24.0;
        let gap = 5.0;
        let avail_h = (body.bottom - top_y).max(38.0);
        let card_h = ((avail_h - gap * (slice.len().saturating_sub(1) as f32))
            / slice.len() as f32)
            .clamp(38.0, 56.0);

        for (idx, provider) in slice.iter().enumerate() {
            let card_top = top_y + idx as f32 * (card_h + gap);
            let card = Rect {
                left: body.left,
                top: card_top,
                right: body.right,
                bottom: card_top + card_h,
            };
            let accent = usage_provider_color(&provider.id, cfg.notch.accent);
            self.fill_rrect(r, card, 8.0, theme::fade(self.pal.well, alpha * 1.4));

            let compact = card_h < 43.0;
            let hdr_y = card.top + if compact { 3.5 } else { 5.0 };
            let dot_y = hdr_y + 6.5;
            let dot_color = if provider.stale {
                [0.96, 0.62, 0.04, 1.0]
            } else {
                accent
            };
            self.dot(
                r,
                card.left + 10.0,
                dot_y,
                3.0,
                theme::fade(dot_color, alpha),
            );

            let name_style = TextStyle {
                family: Some(family.clone()),
                size: 11.0,
                weight: FontWeight::SemiBold,
                ellipsis: true,
                ..Default::default()
            };
            let name_x = card.left + 18.0;
            let name_m = r.measure_text(&provider.label, &name_style, 130.0);
            self.draw_text_styled(
                r,
                &provider.label,
                &name_style,
                Rect::new(name_x, hdr_y, name_x + 130.0, hdr_y + 15.0),
                theme::fade(self.pal.text_hi, alpha),
            );

            let mut cost_w = 0.0f32;
            if let Some(cost) = provider.cost_usd {
                let cost_txt = format!("${:.2}", cost);
                let cost_style = TextStyle {
                    family: Some(GEIST_MONO.to_string()),
                    size: 9.5,
                    weight: FontWeight::SemiBold,
                    align: TextAlign::Right,
                    ..Default::default()
                };
                cost_w = r.measure_text(&cost_txt, &cost_style, 70.0).width + 8.0;
                self.draw_text_styled(
                    r,
                    &cost_txt,
                    &cost_style,
                    Rect::new(
                        card.right - 78.0,
                        hdr_y + 1.0,
                        card.right - 10.0,
                        hdr_y + 15.0,
                    ),
                    theme::fade(self.pal.text_mid, alpha * 0.9),
                );
            }

            if let Some(plan) = provider
                .plan
                .as_deref()
                .map(str::trim)
                .filter(|p| !p.is_empty() && !p.contains('@'))
            {
                let plan_x = name_x + name_m.width.min(120.0) + 7.0;
                let max_plan_w = (card.right - 12.0 - cost_w - plan_x).max(0.0);
                if max_plan_w >= 26.0 {
                    let plan_style = TextStyle {
                        family: Some(GEIST_MONO.to_string()),
                        size: 8.5,
                        weight: FontWeight::SemiBold,
                        align: TextAlign::Center,
                        valign: TextVAlign::Center,
                        ellipsis: true,
                        ..Default::default()
                    };
                    let pm = r.measure_text(plan, &plan_style, max_plan_w - 8.0);
                    let pill_w = (pm.width + 10.0).min(max_plan_w);
                    let pill_rect = Rect::new(plan_x, hdr_y, plan_x + pill_w, hdr_y + 13.0);
                    self.fill_rrect(r, pill_rect, 3.5, theme::fade(self.pal.well, alpha * 2.2));
                    self.draw_text_styled(
                        r,
                        plan,
                        &plan_style,
                        pill_rect,
                        theme::fade(self.pal.text_mid, alpha * 0.9),
                    );
                }
            }

            let inner_w = (card.right - card.left - 20.0).max(40.0);
            let max_windows = if inner_w >= 340.0 { 3 } else { 2 };
            let mut bars: Vec<(String, f32, Option<String>)> = Vec::with_capacity(max_windows);
            for w in provider.windows.iter().take(max_windows) {
                bars.push((
                    crate::notch::usage::localized_window_label(&w.label, cfg.language),
                    w.used_pct,
                    crate::notch::usage::format_window_reset(w, now_secs, cfg.language),
                ));
            }
            if bars.len() < 2 {
                if let Some(ctx) = provider.context_used_pct {
                    bars.push((s.usage_context_short.to_string(), ctx, None));
                }
            }
            if bars.is_empty() {
                continue;
            }

            let bar_bottom = card.bottom - if compact { 4.5 } else { 6.0 };
            let bar_y = bar_bottom - 3.5;
            let metric_top = (bar_y - 12.5).max(hdr_y + 14.0);
            let inner_left = card.left + 10.0;
            let col_gap = 10.0;
            let col_w = if bars.len() > 1 {
                (inner_w - col_gap * (bars.len() - 1) as f32) / bars.len() as f32
            } else {
                inner_w
            };

            for (col_idx, (lbl, raw_pct, reset_opt)) in bars.iter().enumerate() {
                let pct = raw_pct.clamp(0.0, 100.0);
                let col_x = inner_left + col_idx as f32 * (col_w + col_gap);
                let left_txt = format!("{} {:.0}%", lbl, pct);
                let left_style = TextStyle {
                    family: Some(GEIST_MONO.to_string()),
                    size: 8.8,
                    weight: FontWeight::SemiBold,
                    ellipsis: true,
                    tracking: theme::TRACK_LABEL * 0.5,
                    ..Default::default()
                };
                let left_m = r.measure_text(&left_txt, &left_style, col_w);
                let mut left_max = col_w;

                if let Some(reset_txt) = reset_opt.as_deref().filter(|t| !t.is_empty()) {
                    let avail_reset = col_w - left_m.width.min(col_w * 0.65) - 6.0;
                    if avail_reset >= 24.0 {
                        let reset_style = TextStyle {
                            family: Some(GEIST_MONO.to_string()),
                            size: 8.3,
                            weight: FontWeight::Normal,
                            align: TextAlign::Right,
                            ellipsis: true,
                            ..Default::default()
                        };
                        let reset_w = r
                            .measure_text(reset_txt, &reset_style, avail_reset)
                            .width
                            .min(avail_reset);
                        left_max = (col_w - reset_w - 6.0).max(30.0);
                        self.draw_text_styled(
                            r,
                            reset_txt,
                            &reset_style,
                            Rect::new(
                                col_x + col_w - avail_reset,
                                metric_top,
                                col_x + col_w,
                                metric_top + 12.0,
                            ),
                            theme::fade(self.pal.text_mid, alpha * 0.72),
                        );
                    }
                }

                self.draw_text_styled(
                    r,
                    &left_txt,
                    &left_style,
                    Rect::new(col_x, metric_top, col_x + left_max, metric_top + 12.0),
                    theme::fade(self.pal.text_mid, alpha * 0.95),
                );

                let track = Rect::new(col_x, bar_y, col_x + col_w, bar_y + 3.5);
                self.fill_rrect(r, track, 1.75, theme::fade(self.pal.well, alpha * 2.4));

                let fill_color = if provider.stale {
                    [0.85, 0.62, 0.20, 1.0]
                } else if pct >= 90.0 {
                    [0.94, 0.27, 0.27, 1.0]
                } else if pct >= 70.0 {
                    [0.96, 0.62, 0.04, 1.0]
                } else {
                    accent
                };
                let fill_w = col_w * (pct / 100.0);
                if fill_w > 0.5 {
                    let filled = Rect::new(col_x, bar_y, col_x + fill_w, bar_y + 3.5);
                    self.fill_rrect(r, filled, 1.75, theme::fade(fill_color, alpha));
                }
            }
        }
    }

    fn paint_stats(
        &mut self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        inputs: &PaintInputs<'_>,
        body: Rect,
        alpha: f32,
    ) {
        let s = NotchStrings::for_lang(cfg.language);
        let family = &cfg.notch.font_family;
        let default_stats = StatsView::default();
        let stats = inputs.stats.unwrap_or(&default_stats);
        let body_width = (body.right - body.left).max(1.0);
        let body_height = (body.bottom - body.top).max(1.0);
        let compact = body_width < 430.0 || body_height < 138.0;

        self.label(
            r,
            TextBlock {
                family,
                text: s.stats_heading,
                size: theme::SIZE_LABEL - 0.5,
                weight: FontWeight::ExtraBold,
                tracking: theme::TRACK_LABEL,
                max_w: body_width * 0.55,
                x: body.left,
                y: body.top,
                color: theme::fade(self.pal.text_lo, alpha),
            },
        );
        self.label(
            r,
            TextBlock {
                family,
                text: s.stats_subtitle,
                size: if compact { 11.0 } else { 13.0 },
                weight: FontWeight::SemiBold,
                tracking: 0.0,
                max_w: body_width * 0.62,
                x: body.left,
                y: body.top + 14.0,
                color: theme::fade(self.pal.text_hi, alpha),
            },
        );

        let live_x = (body.right - 62.0).max(body.left + body_width * 0.72);
        self.dot(
            r,
            live_x + 2.0,
            body.top + 7.0,
            2.0,
            theme::fade(cfg.notch.accent, alpha * 0.82),
        );
        self.label(
            r,
            TextBlock {
                family,
                text: s.stats_live,
                size: 8.5,
                weight: FontWeight::Bold,
                tracking: 0.0,
                max_w: 52.0,
                x: live_x + 8.0,
                y: body.top + 2.0,
                color: theme::fade(self.pal.text_lo, alpha),
            },
        );

        let metrics = [
            ("CPU", stats.cpu_pct, s.stats_cpu_desc),
            ("RAM", stats.ram_pct, s.stats_ram_desc),
            ("GPU", stats.gpu_pct, s.stats_gpu_desc),
        ];
        let column_width = body_width / 3.0;
        let metrics_top = body.top + if compact { 39.0 } else { 42.0 };
        let footer_height = 23.0;
        let metrics_bottom = (body.bottom - footer_height).max(metrics_top + 34.0);
        let number_size = if compact { 23.0 } else { 31.0 };

        for (index, (name, value, description)) in metrics.into_iter().enumerate() {
            let left = body.left + index as f32 * column_width;
            let inset = if compact { 5.0 } else { 11.0 };
            let content_width = (column_width - inset * 2.0).max(1.0);
            self.label(
                r,
                TextBlock {
                    family,
                    text: name,
                    size: theme::SIZE_LABEL - 1.0,
                    weight: FontWeight::ExtraBold,
                    tracking: theme::TRACK_LABEL * 0.75,
                    max_w: content_width,
                    x: left + inset,
                    y: metrics_top,
                    color: theme::fade(self.pal.text_lo, alpha),
                },
            );

            let value_text = value
                .map(|pct| format!("{:.0}%", pct.clamp(0.0, 100.0)))
                .unwrap_or_else(|| "\u{2014}".to_string());
            let style = TextStyle {
                family: Some(GEIST_MONO.to_string()),
                size: number_size,
                weight: FontWeight::Medium,
                ellipsis: true,
                ..Default::default()
            };
            let height = r.measure_text(&value_text, &style, content_width).height;
            let vy = metrics_top + 13.0 + (number_size * 1.1 - height).max(0.0) * 0.5;
            self.draw_text_styled(
                r,
                &value_text,
                &style,
                Rect::new(
                    left + inset,
                    vy,
                    left + inset + content_width,
                    vy + number_size * 1.5,
                ),
                theme::fade(self.pal.text_hi, alpha),
            );

            self.label(
                r,
                TextBlock {
                    family,
                    text: description,
                    size: if compact { 8.5 } else { 10.0 },
                    weight: FontWeight::Medium,
                    tracking: 0.0,
                    max_w: content_width,
                    x: left + inset,
                    y: metrics_top + if compact { 43.0 } else { 51.0 },
                    color: theme::fade(self.pal.text_mid, alpha),
                },
            );

            if let Some(pct) = value {
                let bar_y = metrics_bottom - 7.0;
                let track = Rect {
                    left: left + inset,
                    top: bar_y,
                    right: left + column_width - inset,
                    bottom: bar_y + 2.0,
                };
                self.fill_rrect(r, track, 1.0, theme::fade(self.pal.rule, alpha));
                self.fill_rrect(
                    r,
                    Rect {
                        right: track.left
                            + (track.right - track.left) * (pct / 100.0).clamp(0.0, 1.0),
                        ..track
                    },
                    1.0,
                    theme::fade(cfg.notch.accent, alpha),
                );
            }

            if index < 2 {
                let x = body.left + (index + 1) as f32 * column_width;
                self.fill_rrect(
                    r,
                    Rect {
                        left: x,
                        top: metrics_top + 2.0,
                        right: x + 1.0,
                        bottom: metrics_bottom - 3.0,
                    },
                    0.5,
                    theme::fade(self.pal.rule, alpha * 0.95),
                );
            }
        }

        let footer_y = body.bottom - 21.0;
        self.fill_rrect(
            r,
            Rect {
                left: body.left,
                top: footer_y - 3.0,
                right: body.right,
                bottom: footer_y - 2.0,
            },
            0.5,
            theme::fade(self.pal.rule, alpha),
        );
        let memory = if stats.ram_total > 0 {
            format!(
                "RAM {} / {}",
                format_bytes(stats.ram_used),
                format_bytes(stats.ram_total)
            )
        } else {
            "RAM \u{2014}".to_string()
        };
        let footer = if stats.power_value.is_empty() {
            memory
        } else {
            format!("{memory}   \u{00B7}   {}", stats.power_value)
        };
        self.label(
            r,
            TextBlock {
                family: GEIST_MONO,
                text: &footer,
                size: if body_width < 390.0 { 8.2 } else { 9.2 },
                weight: FontWeight::Medium,
                tracking: 0.0,
                max_w: body_width,
                x: body.left,
                y: footer_y,
                color: theme::fade(self.pal.text_mid, alpha),
            },
        );
    }

    fn paint_notifications(
        &mut self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        state: &NotchState,
        body: Rect,
        alpha: f32,
    ) {
        let s = NotchStrings::for_lang(cfg.language);
        let family = &cfg.notch.font_family;
        let notif_store = notify::global_store();
        let store = notif_store.read();

        if let Some(sel_id) = state.selected_notification_id {
            if let Some(item) = store.items.iter().find(|i| i.id == sel_id) {
                let back_rect = crate::notch::geom::notification_back_button(body);
                self.fill_rrect(r, back_rect, 4.0, theme::fade(self.pal.well, alpha * 0.9));
                self.stroke_rrect(
                    r,
                    back_rect,
                    4.0,
                    1.0,
                    theme::fade(self.pal.rule, alpha * 0.8),
                );
                self.label(
                    r,
                    TextBlock {
                        family,
                        text: s.notif_back,
                        size: theme::SIZE_LABEL - 0.5,
                        weight: FontWeight::Bold,
                        tracking: 0.0,
                        max_w: 50.0,
                        x: back_rect.left + 8.0,
                        y: back_rect.top + 2.0,
                        color: theme::fade(self.pal.text_hi, alpha),
                    },
                );

                let app_color = cfg.notch.notifications.get_app_color(&item.app);
                let app_pill = Rect {
                    left: back_rect.right + 10.0,
                    top: body.top - 2.0,
                    right: back_rect.right + 94.0,
                    bottom: body.top + 18.0,
                };
                self.fill_rrect(r, app_pill, 4.0, theme::fade(app_color, alpha * 0.22));
                self.stroke_rrect(r, app_pill, 4.0, 1.0, theme::fade(app_color, alpha * 0.6));
                self.label(
                    r,
                    TextBlock {
                        family,
                        text: &item.app.to_uppercase(),
                        size: theme::SIZE_LABEL - 2.0,
                        weight: FontWeight::Bold,
                        tracking: 0.5,
                        max_w: 78.0,
                        x: app_pill.left + 6.0,
                        y: app_pill.top + 1.0,
                        color: theme::fade(app_color, alpha),
                    },
                );

                self.label(
                    r,
                    TextBlock {
                        family,
                        text: &item.time_str,
                        size: theme::SIZE_LABEL - 1.0,
                        weight: FontWeight::Medium,
                        tracking: 0.0,
                        max_w: 80.0,
                        x: app_pill.right + 12.0,
                        y: body.top + 1.0,
                        color: theme::fade(self.pal.text_lo, alpha * 0.8),
                    },
                );

                self.label(
                    r,
                    TextBlock {
                        family,
                        text: &item.title,
                        size: theme::SIZE_LEAD - 1.0,
                        weight: FontWeight::Bold,
                        tracking: 0.0,
                        max_w: body.right - body.left,
                        x: body.left,
                        y: body.top + 28.0,
                        color: theme::fade(self.pal.text_hi, alpha),
                    },
                );

                let content_rect = Rect {
                    left: body.left,
                    top: body.top + 54.0,
                    right: body.right,
                    bottom: body.bottom - 26.0,
                };
                self.fill_rrect(
                    r,
                    content_rect,
                    8.0,
                    theme::fade(self.pal.well, alpha * 0.75),
                );
                self.stroke_rrect(
                    r,
                    content_rect,
                    8.0,
                    1.0,
                    theme::fade(self.pal.rule, alpha * 0.5),
                );

                let style = TextStyle {
                    family: Some(family.clone()),
                    size: theme::SIZE_BODY,
                    weight: FontWeight::Medium,
                    wrap: true,
                    ..Default::default()
                };
                let avail_w = (content_rect.right - content_rect.left - 24.0).max(20.0);
                let avail_h = (content_rect.bottom - content_rect.top - 16.0).max(20.0);
                self.draw_text_styled(
                    r,
                    &item.body,
                    &style,
                    Rect::new(
                        content_rect.left + 12.0,
                        content_rect.top + 10.0,
                        content_rect.left + 12.0 + avail_w,
                        content_rect.top + 10.0 + avail_h,
                    ),
                    theme::fade(self.pal.text_mid, alpha),
                );

                let dismiss_rect = crate::notch::geom::notification_dismiss_button(body);
                self.fill_rrect(r, dismiss_rect, 5.0, theme::fade(app_color, alpha * 0.18));
                self.stroke_rrect(
                    r,
                    dismiss_rect,
                    5.0,
                    1.0,
                    theme::fade(app_color, alpha * 0.5),
                );
                self.label(
                    r,
                    TextBlock {
                        family,
                        text: s.notif_dismiss,
                        size: theme::SIZE_LABEL,
                        weight: FontWeight::Bold,
                        tracking: 0.0,
                        max_w: 60.0,
                        x: dismiss_rect.left + 12.0,
                        y: dismiss_rect.top + 3.0,
                        color: theme::fade(app_color, alpha),
                    },
                );
                return;
            }
        }

        // Header: "NOTIFICATIONS" and "Clear All"
        self.dot(
            r,
            body.left + 3.0,
            body.top + 6.0,
            3.0,
            theme::fade([0.22, 0.74, 0.97, 1.0], alpha * self.pulse(state)),
        );

        let unread = store.unread_count();
        let heading = if unread > 0 {
            s.notif_heading_unread(unread)
        } else {
            s.notif_heading.to_string()
        };

        self.label(
            r,
            TextBlock {
                family,
                text: &heading,
                size: theme::SIZE_LABEL,
                weight: FontWeight::ExtraBold,
                tracking: theme::TRACK_LABEL,
                max_w: body.right - body.left - 100.0,
                x: body.left + 14.0,
                y: body.top + 1.0,
                color: theme::fade([0.22, 0.74, 0.97, 1.0], alpha),
            },
        );

        if !store.items.is_empty() {
            let clr_rect = crate::notch::geom::notification_clear_button(body);
            self.label(
                r,
                TextBlock {
                    family,
                    text: s.notif_clear,
                    size: theme::SIZE_LABEL - 0.5,
                    weight: FontWeight::Bold,
                    tracking: 0.0,
                    max_w: 64.0,
                    x: clr_rect.left,
                    y: clr_rect.top + 2.0,
                    color: theme::fade(self.pal.text_lo, alpha * 0.9),
                },
            );
        }

        let list_top = body.top + 26.0;
        if store.items.is_empty() {
            let center_y = (list_top + body.bottom) * 0.5;
            let cx = (body.left + body.right) * 0.5;

            self.dot(
                r,
                cx,
                center_y - 14.0,
                14.0,
                theme::fade(self.pal.well, alpha),
            );
            self.ring(
                r,
                cx,
                center_y - 14.0,
                14.0,
                1.2,
                theme::fade(self.pal.rule, alpha),
            );
            self.dot(
                r,
                cx,
                center_y - 14.0,
                3.5,
                theme::fade([0.22, 0.74, 0.97, 1.0], alpha),
            );

            self.label(
                r,
                TextBlock {
                    family,
                    text: s.notif_empty_title,
                    size: theme::SIZE_LEAD - 2.0,
                    weight: FontWeight::Bold,
                    tracking: 0.0,
                    max_w: body.right - body.left,
                    x: cx - 45.0,
                    y: center_y + 4.0,
                    color: theme::fade(self.pal.text_hi, alpha),
                },
            );
            self.label(
                r,
                TextBlock {
                    family,
                    text: s.notif_empty_hint,
                    size: theme::SIZE_LABEL,
                    weight: FontWeight::Medium,
                    tracking: 0.0,
                    max_w: body.right - body.left - 40.0,
                    x: body.left + 20.0,
                    y: center_y + 24.0,
                    color: theme::fade(self.pal.text_lo, alpha * 0.8),
                },
            );
        } else {
            let max_items = crate::notch::geom::notification_row_count(body).min(store.items.len());

            for (i, item) in store.items.iter().take(max_items).enumerate() {
                let item_rect = crate::notch::geom::notification_item_rect(body, i);
                let item_h = item_rect.bottom - item_rect.top;

                self.fill_rrect(r, item_rect, 8.0, theme::fade(self.pal.well, alpha * 0.75));
                self.stroke_rrect(
                    r,
                    item_rect,
                    8.0,
                    1.0,
                    theme::fade(self.pal.rule, alpha * 0.6),
                );

                let app_color = cfg.notch.notifications.get_app_color(&item.app);
                let pill_rect = Rect {
                    left: item_rect.left + 8.0,
                    top: item_rect.top + ((item_h - 14.0) * 0.5).max(1.0),
                    right: item_rect.left + 82.0,
                    bottom: item_rect.top + ((item_h - 14.0) * 0.5).max(1.0) + 14.0,
                };
                self.fill_rrect(r, pill_rect, 4.0, theme::fade(app_color, alpha * 0.18));
                self.stroke_rrect(r, pill_rect, 4.0, 1.0, theme::fade(app_color, alpha * 0.5));

                self.label(
                    r,
                    TextBlock {
                        family,
                        text: &item.app.to_uppercase(),
                        size: theme::SIZE_LABEL - 2.0,
                        weight: FontWeight::Bold,
                        tracking: 0.5,
                        max_w: 70.0,
                        x: pill_rect.left + 6.0,
                        y: pill_rect.top + 1.0,
                        color: theme::fade(app_color, alpha),
                    },
                );

                self.label(
                    r,
                    TextBlock {
                        family: GEIST_MONO,
                        text: &item.time_str,
                        size: 9.0,
                        weight: FontWeight::Medium,
                        tracking: 0.0,
                        max_w: 64.0,
                        x: item_rect.right - 64.0,
                        y: item_rect.top + (item_h - 11.0) * 0.5,
                        color: theme::fade(self.pal.text_lo, alpha * 0.7),
                    },
                );

                let text_left = item_rect.left + 90.0;
                let text_width = (item_rect.right - text_left - 70.0).max(20.0);
                self.label(
                    r,
                    TextBlock {
                        family,
                        text: &item.title,
                        size: theme::SIZE_LABEL,
                        weight: FontWeight::Bold,
                        tracking: 0.0,
                        max_w: text_width,
                        x: text_left,
                        y: item_rect.top + 3.5,
                        color: theme::fade(self.pal.text_hi, alpha),
                    },
                );

                self.label(
                    r,
                    TextBlock {
                        family,
                        text: &item.body,
                        size: 9.5,
                        weight: FontWeight::Medium,
                        tracking: 0.0,
                        max_w: text_width,
                        x: text_left,
                        y: item_rect.top + item_h - 12.0,
                        color: theme::fade(self.pal.text_mid, alpha * 0.9),
                    },
                );

                if !item.read {
                    self.dot(
                        r,
                        item_rect.left + 4.0,
                        item_rect.top + 4.0,
                        2.5,
                        theme::fade([0.22, 0.74, 0.97, 1.0], alpha),
                    );
                }
            }
        }
    }

    fn paint_status(
        &mut self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        state: &NotchState,
        body: Rect,
        alpha: f32,
    ) {
        let family = &cfg.notch.font_family;
        let full_w = body.right - body.left;
        let split = body.left + full_w * theme::SPLIT_RATIO;
        let left_w = (split - body.left - 18.0).max(40.0);

        // --- left: what right now is about ---------------------------------
        let s = NotchStrings::for_lang(cfg.language);
        let heading = if cfg.status.heading.trim().is_empty() {
            s.status_today
        } else {
            cfg.status.heading.trim()
        };

        self.dot(
            r,
            body.left + 3.0,
            body.top + 6.0,
            3.0,
            theme::fade(cfg.notch.accent, alpha * self.pulse(state)),
        );
        self.label(
            r,
            TextBlock {
                family,
                text: heading,
                size: theme::SIZE_LABEL,
                weight: FontWeight::ExtraBold,
                tracking: theme::TRACK_LABEL,
                max_w: left_w - 16.0,
                x: body.left + 14.0,
                y: body.top,
                color: theme::fade(self.pal.text_lo, alpha),
            },
        );

        let focus_y = body.top + 26.0;
        let focus_h = (body.bottom - focus_y - 20.0).max(20.0);
        let focus = state.display_focus(cfg);

        let focus_style = TextStyle {
            family: Some(family.clone()),
            size: theme::SIZE_LEAD,
            weight: FontWeight::SemiBold,
            wrap: true,
            ellipsis: true,
            ..Default::default()
        };
        let placeholder = !state.editing && cfg.status.focus.trim().is_empty();
        let color = if placeholder {
            self.pal.text_lo
        } else {
            self.pal.text_hi
        };
        self.draw_text_styled(
            r,
            &focus,
            &focus_style,
            Rect::new(body.left, focus_y, body.left + left_w, focus_y + focus_h),
            theme::fade(color, alpha),
        );

        if state.editing && !state.adding_item() {
            let measured = r.measure_text(&focus, &focus_style, left_w);
            let (tw, th) = (measured.width, measured.height);
            let caret_x = (body.left + tw.min(left_w) + 2.0).min(body.left + left_w);
            let caret_top = focus_y + (th - theme::SIZE_LEAD * 1.15).max(0.0);
            if state.caret_on {
                let caret = Rect {
                    left: caret_x,
                    top: caret_top,
                    right: caret_x + 2.0,
                    bottom: caret_top + theme::SIZE_LEAD * 1.15,
                };
                self.fill_rrect(r, caret, 1.0, theme::fade(cfg.notch.accent, alpha));
            }
            let rule = Rect {
                left: body.left,
                top: focus_y + th + 6.0,
                right: body.left + left_w,
                bottom: focus_y + th + 7.2,
            };
            self.fill_rrect(r, rule, 0.6, theme::fade(cfg.notch.accent, alpha * 0.55));
        }

        let hint_alpha = alpha * smoothstep(0.85, 1.0, alpha);
        if hint_alpha > 0.01 {
            let hint = if state.editing {
                s.status_hint_editing
            } else {
                s.status_hint_click
            };
            self.label(
                r,
                TextBlock {
                    family,
                    text: hint,
                    size: theme::SIZE_LABEL - 1.0,
                    weight: FontWeight::Bold,
                    tracking: theme::TRACK_LABEL,
                    max_w: left_w,
                    x: body.left,
                    y: body.bottom - 11.0,
                    color: theme::fade(self.pal.text_lo, hint_alpha * 0.85),
                },
            );
        }

        // --- divider -------------------------------------------------------
        let rule = Rect {
            left: split - 0.6,
            top: body.top - 2.0,
            right: split + 0.6,
            bottom: body.bottom + 2.0,
        };
        self.fill_rrect(r, rule, 0.6, theme::fade(self.pal.rule, alpha));

        // --- right: the short list -----------------------------------------
        let rx = split + 20.0;
        let rw = (body.right - rx).max(40.0);

        self.label(
            r,
            TextBlock {
                family,
                text: s.status_on_deck,
                size: theme::SIZE_LABEL,
                weight: FontWeight::ExtraBold,
                tracking: theme::TRACK_LABEL,
                max_w: rw - 30.0,
                x: rx,
                y: body.top,
                color: theme::fade(self.pal.text_lo, alpha),
            },
        );
        if cfg.status.items.len() < layout::STATUS_MAX_ITEMS {
            self.chip_button(
                r,
                cfg,
                crate::notch::geom::status_plus_button(body),
                crate::notch::menu::glyph::ADD,
                true,
                alpha,
            );
        }

        let column = crate::notch::geom::status_list_column(body);
        let list = layout::status_list(column, cfg.status.items.len());

        for (row, item) in list.items.iter().zip(cfg.status.items.iter()) {
            let y = row.top;
            let cy = y + layout::STATUS_ROW_H * 0.5 - 3.0;

            if item.done {
                self.dot(
                    r,
                    rx + 4.0,
                    cy,
                    4.0,
                    theme::fade(cfg.notch.accent, alpha * 0.9),
                );
            } else {
                self.dot(
                    r,
                    rx + 4.0,
                    cy,
                    4.0,
                    theme::fade(self.pal.well, alpha * 3.0),
                );
                self.dot(r, rx + 4.0, cy, 2.4, theme::fade(cfg.notch.surface, alpha));
            }

            let color = if item.done {
                theme::fade(self.pal.text_lo, alpha)
            } else {
                theme::fade(self.pal.text_mid, alpha)
            };

            self.label(
                r,
                TextBlock {
                    family,
                    text: &item.text,
                    size: theme::SIZE_BODY,
                    weight: FontWeight::Medium,
                    tracking: 0.0,
                    max_w: rw - 18.0,
                    x: rx + 16.0,
                    y: y + 1.0,
                    color,
                },
            );
        }

        if let Some(row) = list.add {
            let cy = row.top + layout::STATUS_ROW_H * 0.5 - 3.0;
            let adding = state.adding_item();
            let tone = if adding {
                cfg.notch.accent
            } else {
                self.pal.text_lo
            };
            self.label(
                r,
                TextBlock {
                    family,
                    text: "+",
                    size: theme::SIZE_BODY + 2.0,
                    weight: FontWeight::SemiBold,
                    tracking: 0.0,
                    max_w: 12.0,
                    x: rx,
                    y: cy - 9.0,
                    color: theme::fade(tone, alpha),
                },
            );
            let text = if adding {
                state.edit_buffer.as_str()
            } else if list.overflow > 0 {
                ""
            } else {
                s.status_add_to_list
            };
            let text_color = if adding {
                self.pal.text_hi
            } else {
                self.pal.text_lo
            };
            let mut caret_x = rx + 16.0;
            if !text.is_empty() {
                let (style, sz) =
                    self.measure_text(r, family, text, theme::SIZE_BODY, FontWeight::Medium);
                self.draw_text_styled(
                    r,
                    text,
                    &style,
                    Rect::new(
                        rx + 16.0,
                        row.top + 1.0,
                        rx + 16.0 + sz.width + 4.0,
                        row.top + 1.0 + sz.height + 4.0,
                    ),
                    theme::fade(text_color, alpha),
                );
                caret_x += sz.width.min(rw - 24.0) + 2.0;
            }
            if adding && state.caret_on {
                self.fill_rrect(
                    r,
                    Rect {
                        left: caret_x,
                        top: row.top + 2.0,
                        right: caret_x + 2.0,
                        bottom: row.top + 2.0 + theme::SIZE_BODY * 1.2,
                    },
                    1.0,
                    theme::fade(cfg.notch.accent, alpha),
                );
            }
        }

        if list.overflow > 0 && !state.adding_item() {
            let y = list.add.map(|r| r.top + 3.0).unwrap_or(body.bottom - 11.0);
            self.label(
                r,
                TextBlock {
                    family,
                    text: &s.plus_more(list.overflow),
                    size: theme::SIZE_LABEL - 1.0,
                    weight: FontWeight::Bold,
                    tracking: theme::TRACK_LABEL,
                    max_w: rw,
                    x: if list.add.is_some() {
                        rx + 34.0
                    } else {
                        rx + 16.0
                    },
                    y,
                    color: theme::fade(self.pal.text_lo, alpha * 0.85),
                },
            );
        }
    }

    fn paint_clock(
        &mut self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        inputs: &PaintInputs<'_>,
        body: Rect,
        alpha: f32,
    ) {
        let s = NotchStrings::for_lang(cfg.language);
        let family = &cfg.notch.font_family;
        let clock = inputs.clock_override.unwrap_or_else(Clock::now);
        let time = clock.time_string(cfg.notch.clock_24h);

        let style = TextStyle {
            family: Some(GEIST_MONO.to_string()),
            size: theme::SIZE_CLOCK,
            weight: FontWeight::ExtraBold,
            ..Default::default()
        };
        let measured = r.measure_text(&time, &style, body.right - body.left);
        let (time_w, time_h) = (measured.width, measured.height);
        let time_top = body.top + (body.bottom - body.top - time_h) * 0.5 - 8.0;
        self.draw_text_styled(
            r,
            &time,
            &style,
            Rect::new(
                body.left,
                time_top,
                body.left + time_w + 8.0,
                time_top + time_h + 8.0,
            ),
            theme::fade(self.pal.text_hi, alpha),
        );

        if !cfg.notch.clock_24h {
            self.label(
                r,
                TextBlock {
                    family,
                    text: s.meridiem(clock.hour24 < 12),
                    size: theme::SIZE_LABEL + 1.5,
                    weight: FontWeight::ExtraBold,
                    tracking: theme::TRACK_LABEL,
                    max_w: 60.0,
                    x: body.left + time_w + 10.0,
                    y: time_top + time_h * 0.30,
                    color: theme::fade(cfg.notch.accent, alpha),
                },
            );
        }

        // --- right rail: date + how much of the day is gone -----------------
        let rail_x = body.left + (body.right - body.left) * 0.56;
        let rail_w = (body.right - rail_x).max(60.0);

        let weekday = s.weekdays[(clock.weekday as usize).min(6)];
        let month = s.months[((clock.month as usize).max(1) - 1).min(11)];

        self.label(
            r,
            TextBlock {
                family,
                text: weekday,
                size: theme::SIZE_LABEL,
                weight: FontWeight::ExtraBold,
                tracking: theme::TRACK_LABEL,
                max_w: rail_w,
                x: rail_x,
                y: body.top + 2.0,
                color: theme::fade(self.pal.text_lo, alpha),
            },
        );

        self.label(
            r,
            TextBlock {
                family,
                text: &format!("{} {}", month, clock.day),
                size: theme::SIZE_LEAD + 4.0,
                weight: FontWeight::SemiBold,
                tracking: 0.0,
                max_w: rail_w,
                x: rail_x,
                y: body.top + 20.0,
                color: theme::fade(self.pal.text_hi, alpha),
            },
        );

        let frac = clock.day_fraction();
        let bar_y = body.bottom - 26.0;
        let bar = Rect {
            left: rail_x,
            top: bar_y,
            right: rail_x + rail_w,
            bottom: bar_y + 4.0,
        };
        self.fill_rrect(r, bar, 2.0, theme::fade(self.pal.well, alpha * 2.4));

        let filled = Rect {
            left: rail_x,
            top: bar_y,
            right: rail_x + rail_w * frac.clamp(0.0, 1.0),
            bottom: bar_y + 4.0,
        };
        self.fill_rrect(r, filled, 2.0, theme::fade(cfg.notch.accent, alpha));

        self.label(
            r,
            TextBlock {
                family,
                text: &s.day_gone((frac * 100.0).round() as i32),
                size: theme::SIZE_LABEL - 1.0,
                weight: FontWeight::Bold,
                tracking: theme::TRACK_LABEL,
                max_w: rail_w,
                x: rail_x,
                y: bar_y + 10.0,
                color: theme::fade(self.pal.text_lo, alpha * 0.9),
            },
        );
    }

    fn paint_marquee(
        &mut self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        state: &NotchState,
        body: Rect,
        alpha: f32,
    ) {
        let s = NotchStrings::for_lang(cfg.language);
        let family = &cfg.notch.font_family;

        self.label(
            r,
            TextBlock {
                family,
                text: s.marquee_heading,
                size: theme::SIZE_LABEL,
                weight: FontWeight::ExtraBold,
                tracking: theme::TRACK_LABEL,
                max_w: body.right - body.left,
                x: body.left,
                y: body.top,
                color: theme::fade(self.pal.text_lo, alpha),
            },
        );

        let strip = Rect {
            left: body.left - theme::GUTTER * 0.5,
            top: body.top + 30.0,
            right: body.right + theme::GUTTER * 0.5,
            bottom: body.bottom - 6.0,
        };
        self.paint_marquee_strip(
            r,
            cfg,
            state,
            StripSpec {
                rect: strip,
                size: cfg.marquee.panel_font(theme::SIZE_LEAD + 4.0),
                alpha,
                fade_to: cfg.notch.surface,
            },
        );
    }

    fn paint_marquee_strip(
        &mut self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        state: &NotchState,
        spec: StripSpec,
    ) {
        let StripSpec {
            rect: strip,
            size,
            alpha,
            fade_to,
        } = spec;
        let family = &cfg.notch.font_family;
        let width = strip.right - strip.left;
        let height = strip.bottom - strip.top;
        if width <= 4.0 || height <= 2.0 {
            return;
        }

        let spacing = " ".repeat(cfg.phrase_spacing.max(1) as usize);
        let phrase = format!("{}{}", cfg.text, spacing);

        if !cfg.marquee.scroll {
            let style = TextStyle {
                family: Some(family.clone()),
                size,
                weight: FontWeight::SemiBold,
                ellipsis: true,
                ..Default::default()
            };
            let trimmed = cfg.text.trim();
            let measured = r.measure_text(trimmed, &style, width);
            let (tw, th) = (measured.width, measured.height);

            r.push_clip_rect(strip);
            let x = strip.left + (width - tw) * 0.5;
            let y = strip.top + (height - th) * 0.5;
            self.draw_text_styled(
                r,
                trimmed,
                &style,
                Rect::new(x, y, x + tw + 4.0, y + th + 4.0),
                theme::fade(cfg.colors.text_color, alpha),
            );
            r.pop_clip_rect();
            return;
        }

        let style = TextStyle {
            family: Some(family.clone()),
            size,
            weight: FontWeight::SemiBold,
            ..Default::default()
        };
        let phrase_w = r.measure_text(&phrase, &style, 100_000.0).width.max(1.0);
        let repeats = ((width / phrase_w).ceil() as usize + 2).clamp(2, 400);
        let full: String = phrase.repeat(repeats);
        let full_sz = r.measure_text(&full, &style, 100_000.0);

        let scroll = state.marquee_offset.rem_euclid(phrase_w);
        let y = strip.top + (height - full_sz.height) * 0.5;

        r.push_clip_rect(strip);
        self.draw_text_styled(
            r,
            &full,
            &style,
            Rect::new(
                strip.left - scroll,
                y,
                strip.left - scroll + full_sz.width + 8.0,
                y + full_sz.height + 4.0,
            ),
            theme::fade(cfg.colors.text_color, alpha),
        );

        let fade_w = (width * 0.10).clamp(10.0, 48.0);
        let opaque = [fade_to[0], fade_to[1], fade_to[2], fade_to[3] * alpha];
        let clear = [fade_to[0], fade_to[1], fade_to[2], 0.0];
        self.hgradient(
            r,
            Rect {
                left: strip.left,
                top: strip.top,
                right: strip.left + fade_w,
                bottom: strip.bottom,
            },
            opaque,
            clear,
        );
        self.hgradient(
            r,
            Rect {
                left: strip.right - fade_w,
                top: strip.top,
                right: strip.right,
                bottom: strip.bottom,
            },
            clear,
            opaque,
        );
        r.pop_clip_rect();
    }

    fn paint_wallpaper(
        &mut self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        inputs: &PaintInputs<'_>,
        panel: NotchShape,
        _body: Rect,
        alpha: f32,
    ) {
        let family = &cfg.notch.font_family;
        let inset = 10.0;
        let art = Rect {
            left: panel.left + inset,
            top: panel.top + inset,
            right: panel.right - inset,
            bottom: panel.bottom - inset,
        };
        let radius = (panel.radius_bottom - inset * 0.5).max(6.0);

        let drawn = self.fill_with_image(r, cfg, inputs, art, radius, alpha);

        if !drawn {
            let s = NotchStrings::for_lang(cfg.language);
            self.fill_rrect(r, art, radius, theme::fade(self.pal.well, alpha * 2.0));
            self.label(
                r,
                TextBlock {
                    family,
                    text: s.wallpaper_empty_title,
                    size: theme::SIZE_LABEL,
                    weight: FontWeight::ExtraBold,
                    tracking: theme::TRACK_LABEL,
                    max_w: art.right - art.left - 32.0,
                    x: art.left + 18.0,
                    y: art.top + 16.0,
                    color: theme::fade(cfg.notch.accent, alpha),
                },
            );
            self.label(
                r,
                TextBlock {
                    family,
                    text: s.wallpaper_empty_hint,
                    size: theme::SIZE_BODY,
                    weight: FontWeight::Medium,
                    tracking: 0.0,
                    max_w: art.right - art.left - 32.0,
                    x: art.left + 18.0,
                    y: art.top + 34.0,
                    color: theme::fade(self.pal.text_mid, alpha),
                },
            );
        }

        let caption = cfg.wallpaper.caption.trim();
        if !caption.is_empty() {
            let scrim_h = 62.0_f32.min((art.bottom - art.top) * 0.6);
            r.push_clip_rect(art);
            self.vgradient(
                r,
                Rect {
                    left: art.left,
                    top: art.bottom - scrim_h,
                    right: art.right,
                    bottom: art.bottom,
                },
                theme::fade(self.pal.scrim, 0.0),
                theme::fade(self.pal.scrim, 0.80 * alpha),
            );
            r.pop_clip_rect();

            self.label(
                r,
                TextBlock {
                    family,
                    text: caption,
                    size: theme::SIZE_LEAD,
                    weight: FontWeight::SemiBold,
                    tracking: 0.0,
                    max_w: art.right - art.left - 36.0,
                    x: art.left + 18.0,
                    y: art.bottom - 34.0,
                    color: theme::fade(self.pal.text_hi, alpha),
                },
            );
        }
    }

    /// Upload-on-demand, cache, and paint the wallpaper as a rounded cover-fit fill.
    fn fill_with_image(
        &mut self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        inputs: &PaintInputs<'_>,
        art: Rect,
        radius: f32,
        alpha: f32,
    ) -> bool {
        let path = cfg.wallpaper.path.trim();
        if path.is_empty() {
            return false;
        }

        if let Some((input_path, data)) = inputs.wallpaper {
            if input_path == path {
                let stale = match &self.image {
                    Some(img) => {
                        img.path != path || img.width != data.width || img.height != data.height
                    }
                    None => true,
                };
                if stale {
                    r.upload_image(WALLPAPER_IMAGE_ID, data);
                    self.image = Some(CachedImage {
                        path: path.to_string(),
                        width: data.width,
                        height: data.height,
                    });
                }
            }
        }

        let Some(img) = &self.image else {
            return false;
        };
        if img.path != path || img.width == 0 || img.height == 0 {
            return false;
        }

        let (focus_x, focus_y, zoom) = cfg.wallpaper.sanitised();
        let dst_w = art.right - art.left;
        let dst_h = art.bottom - art.top;
        let img_w = img.width as f32;
        let img_h = img.height as f32;
        let scale = (dst_w / img_w).max(dst_h / img_h) * zoom;
        let draw_w = img_w * scale;
        let draw_h = img_h * scale;
        let ox = art.left - (draw_w - dst_w) * focus_x;
        let oy = art.top - (draw_h - dst_h) * focus_y;

        let clip_cmds = rounded_rect_path(art, radius);
        r.push_clip_path(&clip_cmds);
        r.draw_image(
            WALLPAPER_IMAGE_ID,
            Rect::new(ox, oy, ox + draw_w, oy + draw_h),
            0.0,
            alpha,
        );
        r.pop_clip_path();
        true
    }

    /// Three transport buttons — previous, play/pause, next — drawn as
    /// hand-built vector glyphs.
    pub(super) fn paint_media_controls(
        &self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        body: Rect,
        playing: bool,
        alpha: f32,
    ) {
        let [prev, toggle, next] = crate::notch::geom::media_transport_buttons(body);

        for (cx, cy, rad) in [prev, toggle, next] {
            self.dot(r, cx, cy, rad, theme::fade(self.pal.well, alpha * 1.6));
        }

        let dim = theme::fade(self.pal.text_hi, alpha * 0.82);
        self.skip_icon(r, prev, dim, true);
        self.skip_icon(r, next, dim, false);

        let accent = theme::fade(cfg.notch.accent, alpha);
        if playing {
            self.pause_icon(r, toggle, accent);
        } else {
            self.play_icon(r, toggle, accent);
        }
    }

    fn play_icon(&self, r: &mut dyn Renderer2D, (cx, cy, rad): (f32, f32, f32), color: Rgba) {
        let s = rad * 0.55;
        let pts = [
            Point::new(cx - s * 0.7, cy - s),
            Point::new(cx - s * 0.7, cy + s),
            Point::new(cx + s * 0.9, cy),
        ];
        self.fill_triangle(r, pts, color);
    }

    fn pause_icon(&self, r: &mut dyn Renderer2D, (cx, cy, rad): (f32, f32, f32), color: Rgba) {
        let s = rad * 0.55;
        let bar_w = s * 0.5;
        let offset = s * 0.55;
        for cx_bar in [cx - offset, cx + offset] {
            let bar = Rect {
                left: cx_bar - bar_w * 0.5,
                top: cy - s,
                right: cx_bar + bar_w * 0.5,
                bottom: cy + s,
            };
            self.fill_rrect(r, bar, bar_w * 0.25, color);
        }
    }

    fn skip_icon(
        &self,
        r: &mut dyn Renderer2D,
        (cx, cy, rad): (f32, f32, f32),
        color: Rgba,
        to_left: bool,
    ) {
        let s = rad * 0.62;
        let sign: f32 = if to_left { -1.0 } else { 1.0 };

        let bar_x = cx + sign * s * 0.95;
        let bar = Rect {
            left: bar_x - s * 0.16,
            top: cy - s,
            right: bar_x + s * 0.16,
            bottom: cy + s,
        };
        self.fill_rrect(r, bar, s * 0.1, color);

        let tip_x = cx + sign * s * 0.1;
        let base_x = cx - sign * s * 0.75;
        let pts = [
            Point::new(base_x, cy - s),
            Point::new(base_x, cy + s),
            Point::new(tip_x, cy),
        ];
        self.fill_triangle(r, pts, color);
    }

    fn fill_triangle(&self, r: &mut dyn Renderer2D, pts: [Point; 3], color: Rgba) {
        if color[3] <= 0.002 {
            return;
        }
        let cmds = [
            PathCmd::MoveTo(pts[0].x, pts[0].y),
            PathCmd::LineTo(pts[1].x, pts[1].y),
            PathCmd::LineTo(pts[2].x, pts[2].y),
            PathCmd::Close,
        ];
        r.fill_path(&cmds, &Brush::Solid(color));
    }

    /// Upload-on-demand, cache, and paint the current track's album art as a
    /// centred cover-fit crop.
    pub(super) fn fill_media_art(
        &mut self,
        r: &mut dyn Renderer2D,
        inputs: &PaintInputs<'_>,
        art: Rect,
        radius: f32,
        alpha: f32,
    ) -> bool {
        if let Some((key, data)) = inputs.media_art {
            let stale = match &self.media_art {
                Some(cached) => {
                    cached.key != key || cached.width != data.width || cached.height != data.height
                }
                None => true,
            };
            if stale {
                r.upload_image(MEDIA_ART_IMAGE_ID, data);
                self.media_art = Some(CachedArt {
                    key,
                    width: data.width,
                    height: data.height,
                });
            }
        }

        let Some(cached) = &self.media_art else {
            return false;
        };
        if cached.width == 0 || cached.height == 0 {
            return false;
        }

        let dst_w = art.right - art.left;
        let dst_h = art.bottom - art.top;
        let img_w = cached.width as f32;
        let img_h = cached.height as f32;
        let scale = (dst_w / img_w).max(dst_h / img_h);
        let draw_w = img_w * scale;
        let draw_h = img_h * scale;
        let ox = art.left - (draw_w - dst_w) * 0.5;
        let oy = art.top - (draw_h - dst_h) * 0.5;

        let clip_cmds = rounded_rect_path(art, radius);
        r.push_clip_path(&clip_cmds);
        r.draw_image(
            MEDIA_ART_IMAGE_ID,
            Rect::new(ox, oy, ox + draw_w, oy + draw_h),
            0.0,
            alpha,
        );
        r.pop_clip_path();
        true
    }

    /// Slide indicator. The active dot stretches into a short ember capsule and
    /// slides continuously, so it tracks the carousel spring rather than
    /// snapping between positions.
    fn paint_pagination(
        &self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        count: usize,
        pos: f32,
        shape: NotchShape,
        alpha: f32,
    ) {
        let dot_r = 2.4;
        let gap = 12.0;
        let total = (count - 1) as f32 * gap;
        let cx = (shape.left + shape.right) * 0.5;
        let y = shape.bottom - 16.0;
        let start = cx - total * 0.5;

        for i in 0..count {
            let x = start + i as f32 * gap;
            self.dot(r, x, y, dot_r, theme::fade(self.pal.text_lo, alpha * 0.8));
        }

        let px = start + pos.clamp(0.0, (count - 1) as f32) * gap;
        let capsule = Rect {
            left: px - 7.0,
            top: y - dot_r - 0.6,
            right: px + 7.0,
            bottom: y + dot_r + 0.6,
        };
        self.fill_rrect(
            r,
            capsule,
            dot_r + 0.6,
            theme::fade(cfg.notch.accent, alpha),
        );
    }
}

/// Convert HSL color model to RGBA float array.
pub fn hsl_to_rgb(h: f32, s: f32, l: f32) -> Rgba {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (((h * 6.0) % 2.0) - 1.0).abs());
    let m = l - c * 0.5;
    let (r1, g1, b1) = match ((h * 6.0) as u32) % 6 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [r1 + m, g1 + m, b1 + m, 1.0]
}

/// Builds a rounded-rectangle [`PathCmd`] sequence for clipping images.
pub(super) fn rounded_rect_path(rect: Rect, radius: f32) -> Vec<PathCmd> {
    let w = (rect.right - rect.left).max(0.0);
    let h = (rect.bottom - rect.top).max(0.0);
    let r = radius.clamp(0.0, (w * 0.5).min(h * 0.5));
    if r <= 0.1 {
        return vec![
            PathCmd::MoveTo(rect.left, rect.top),
            PathCmd::LineTo(rect.right, rect.top),
            PathCmd::LineTo(rect.right, rect.bottom),
            PathCmd::LineTo(rect.left, rect.bottom),
            PathCmd::Close,
        ];
    }
    let k = r * 0.5522848;
    let (l, t, ri, b) = (rect.left, rect.top, rect.right, rect.bottom);
    vec![
        PathCmd::MoveTo(l + r, t),
        PathCmd::LineTo(ri - r, t),
        PathCmd::CubicTo(ri - r + k, t, ri, t + r - k, ri, t + r),
        PathCmd::LineTo(ri, b - r),
        PathCmd::CubicTo(ri, b - r + k, ri - r + k, b, ri - r, b),
        PathCmd::LineTo(l + r, b),
        PathCmd::CubicTo(l + r - k, b, l, b - r + k, l, b - r),
        PathCmd::LineTo(l, t + r),
        PathCmd::CubicTo(l, t + r - k, l + r - k, t, l + r, t),
        PathCmd::Close,
    ]
}

/// Builds a [`PathCmd`] polyline tracing the 3-sided outer border (left,
/// bottom, right) for any drain progress in `[0.0, 1.0]`, returning the path
/// and the leading tip coordinate.
pub fn build_3sided_border_path(
    shape: &NotchShape,
    drain_fraction: f32,
) -> (Vec<PathCmd>, (f32, f32)) {
    let points = shape.rim_points();
    let first = *points.first().unwrap_or(&(shape.left, shape.top));
    let mut cmds = Vec::with_capacity(points.len());
    cmds.push(PathCmd::MoveTo(first.0, first.1));

    let seg_lens: Vec<f32> = points
        .windows(2)
        .map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt())
        .collect();
    let total_len: f32 = seg_lens.iter().sum();
    let target_len = (total_len * drain_fraction.clamp(0.0, 1.0)).max(0.1);

    let mut consumed = 0.0f32;
    let mut current_pt = first;

    for (i, &seg_len) in seg_lens.iter().enumerate() {
        if seg_len <= 0.0001 {
            continue;
        }
        let remaining = target_len - consumed;
        if remaining <= 0.0 {
            break;
        }

        let (p0, p1) = (points[i], points[i + 1]);
        if remaining >= seg_len {
            cmds.push(PathCmd::LineTo(p1.0, p1.1));
            current_pt = p1;
            consumed += seg_len;
        } else {
            let f = remaining / seg_len;
            let pt = (p0.0 + (p1.0 - p0.0) * f, p0.1 + (p1.1 - p0.1) * f);
            cmds.push(PathCmd::LineTo(pt.0, pt.1));
            current_pt = pt;
            break;
        }
    }

    (cmds, current_pt)
}

/// `m:ss`, or `h:mm:ss` past the hour, for how long something has run.
fn elapsed_text(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Clock time of a local-minutes timestamp.
fn clock_text(at: i64, twenty_four: bool, lang: Language) -> String {
    let m = at.rem_euclid(1440);
    let (h, mm) = (m / 60, m % 60);
    if twenty_four {
        format!("{h:02}:{mm:02}")
    } else {
        let h12 = if h % 12 == 0 { 12 } else { h % 12 };
        let mer = NotchStrings::for_lang(lang).meridiem(h < 12);
        format!("{h12}:{mm:02} {mer}")
    }
}

/// "Today", "Tmrw" or a weekday, for the event list.
fn day_word(at: i64, now: i64, lang: Language) -> &'static str {
    let (d, today) = (at.div_euclid(1440), now.div_euclid(1440));
    let delta = d - today;
    NotchStrings::for_lang(lang).day_word(delta, calendar::weekday(d) as usize)
}

fn event_time_range(ev: &calendar::Event, twenty_four: bool, now: i64, lang: Language) -> String {
    let s = NotchStrings::for_lang(lang);
    if ev.all_day {
        return format!("{}, {}", day_word(ev.start, now, lang), s.cal_all_day_lower);
    }
    format!(
        "{}, {} \u{2013} {}",
        day_word(ev.start, now, lang),
        clock_text(ev.start, twenty_four, lang),
        clock_text(ev.end, twenty_four, lang)
    )
}

fn one_line_clipboard(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Brand color accent for supported AI providers (`claude`, `codex`, `antigravity`, `opencodego`).
pub(super) fn usage_provider_color(id: &str, fallback: Rgba) -> Rgba {
    match id {
        "claude" => [0.85, 0.47, 0.34, 1.0],
        "codex" => [0.06, 0.64, 0.50, 1.0],
        "antigravity" => [0.39, 0.40, 0.95, 1.0],
        "opencodego" | "opencode" => [0.22, 0.74, 0.97, 1.0],
        _ => fallback,
    }
}

/// Highest finite percentage reported across a provider's windows or context meter.
fn usage_provider_peak_pct(provider: &notify::ProviderUsage) -> Option<f32> {
    provider
        .windows
        .iter()
        .map(|w| w.used_pct)
        .chain(provider.context_used_pct)
        .filter(|pct| pct.is_finite())
        .reduce(f32::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockRenderer {
        began: bool,
        ended: bool,
        draw_calls: usize,
        clip_depth: i32,
        opacity_depth: i32,
    }

    impl MockRenderer {
        fn new() -> Self {
            Self {
                began: false,
                ended: false,
                draw_calls: 0,
                clip_depth: 0,
                opacity_depth: 0,
            }
        }
    }

    impl Renderer2D for MockRenderer {
        fn begin_frame(&mut self, _width: u32, _height: u32, _scale: f32) {
            self.began = true;
        }
        fn clear(&mut self, _color: Rgba) {}
        fn fill_rect(&mut self, _rect: Rect, _brush: &Brush) {
            self.draw_calls += 1;
        }
        fn stroke_rect(&mut self, _rect: Rect, _stroke: StrokeStyle, _brush: &Brush) {
            self.draw_calls += 1;
        }
        fn fill_rounded_rect(&mut self, _rect: Rect, _radius: f32, _brush: &Brush) {
            self.draw_calls += 1;
        }
        fn stroke_rounded_rect(
            &mut self,
            _rect: Rect,
            _radius: f32,
            _stroke: StrokeStyle,
            _brush: &Brush,
        ) {
            self.draw_calls += 1;
        }
        fn fill_ellipse(&mut self, _cx: f32, _cy: f32, _rx: f32, _ry: f32, _brush: &Brush) {
            self.draw_calls += 1;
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
            self.draw_calls += 1;
        }
        fn draw_line(&mut self, _a: Point, _b: Point, _stroke: StrokeStyle, _brush: &Brush) {
            self.draw_calls += 1;
        }
        fn fill_path(&mut self, _path: &[PathCmd], _brush: &Brush) {
            self.draw_calls += 1;
        }
        fn stroke_path(&mut self, _path: &[PathCmd], _stroke: StrokeStyle, _brush: &Brush) {
            self.draw_calls += 1;
        }
        fn upload_image(&mut self, _id: ImageId, _data: &ImageData) {}
        fn evict_image(&mut self, _id: ImageId) {}
        fn draw_image(&mut self, _id: ImageId, _dst: Rect, _corner_radius: f32, _opacity: f32) {
            self.draw_calls += 1;
        }
        fn push_clip_rect(&mut self, _rect: Rect) {
            self.clip_depth += 1;
        }
        fn pop_clip_rect(&mut self) {
            self.clip_depth -= 1;
        }
        fn push_clip_path(&mut self, _path: &[PathCmd]) {
            self.clip_depth += 1;
        }
        fn pop_clip_path(&mut self) {
            self.clip_depth -= 1;
        }
        fn push_opacity(&mut self, _alpha: f32) {
            self.opacity_depth += 1;
        }
        fn pop_opacity(&mut self) {
            self.opacity_depth -= 1;
        }
        fn set_transform(&mut self, _matrix: [f32; 6]) {}
        fn reset_transform(&mut self) {}
        fn measure_text(&mut self, text: &str, style: &TextStyle, _max_width: f32) -> Size {
            Size::new(text.len() as f32 * style.size * 0.55, style.size * 1.2)
        }
        fn draw_text(&mut self, _text: &str, _style: &TextStyle, _rect: Rect, _color: Rgba) {
            self.draw_calls += 1;
        }
        fn end_frame(&mut self) {
            self.ended = true;
        }
    }

    #[test]
    fn clock_formats_12h_and_24h() {
        let midnight = Clock::from_local_secs(0);
        assert_eq!(midnight.time_string(true), "00:00");
        assert_eq!(midnight.time_string(false), "12:00");
        assert_eq!(midnight.meridiem(), "AM");

        let afternoon = Clock::from_local_secs(15 * 3600 + 7 * 60 + 30);
        assert_eq!(afternoon.time_string(true), "15:07");
        assert_eq!(afternoon.time_string(false), "3:07");
        assert_eq!(afternoon.meridiem(), "PM");
    }

    #[test]
    fn painter_paints_balanced_clips_and_frame() {
        let cfg = AppConfig::default();
        let state = NotchState::new(&cfg);
        let mut painter = Painter::new();
        let mut renderer = MockRenderer::new();
        let shape = NotchShape {
            left: 100.0,
            top: 0.0,
            right: 360.0,
            bottom: 34.0,
            radius_top: 0.0,
            radius_bottom: 16.0,
            flare: 12.0,
        };
        let scene = Scene::default();
        let inputs = PaintInputs::default();

        painter.paint(
            &mut renderer,
            PaintArgs {
                width: 460,
                height: 120,
                scale: 1.0,
                cfg: &cfg,
                state: &state,
                shape,
                scene: &scene,
                inputs: &inputs,
            },
        );
        assert!(renderer.began);
        assert!(renderer.ended);
        assert_eq!(renderer.clip_depth, 0);
        assert_eq!(renderer.opacity_depth, 0);
        assert!(renderer.draw_calls > 0);
    }

    #[test]
    fn border_drain_path_scales_with_fraction() {
        let shape = NotchShape {
            left: 40.0,
            top: 0.0,
            right: 240.0,
            bottom: 34.0,
            radius_top: 0.0,
            radius_bottom: 14.0,
            flare: 10.0,
        };
        let (full, _) = build_3sided_border_path(&shape, 1.0);
        let (half, _) = build_3sided_border_path(&shape, 0.5);
        assert!(full.len() > half.len());
    }
}
