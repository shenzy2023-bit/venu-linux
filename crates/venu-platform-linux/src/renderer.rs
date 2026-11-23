//! Software 2D renderer for Linux using `tiny-skia` and `cosmic-text`.

use std::collections::HashMap;
use std::path::Path as FsPath;

use cosmic_text::{
    Align, Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Style, SwashCache, SwashContent,
    Weight, Wrap,
};
use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, GradientStop, LineCap, LineJoin, LinearGradient,
    Mask, Paint, Path, PathBuilder, Pattern, Pixmap, PixmapPaint, Point as SkiaPoint,
    RadialGradient, Rect as SkiaRect, Shader, SpreadMode, Stroke, Transform,
};
use venu_core::notch::layout::Rect;
use venu_core::notch::theme::Rgba;
use venu_core::platform::{
    Brush, FontWeight, ImageData, ImageId, PathCmd, Point, Renderer2D, Size, StrokeStyle,
    TextAlign, TextStyle, TextVAlign,
};

const VENU_FACES: &[&[u8]] = &[
    include_bytes!("../assets/fonts/static/Geist-Regular.ttf"),
    include_bytes!("../assets/fonts/static/Geist-Medium.ttf"),
    include_bytes!("../assets/fonts/static/Geist-SemiBold.ttf"),
    include_bytes!("../assets/fonts/static/Geist-Bold.ttf"),
    include_bytes!("../assets/fonts/static/Geist-ExtraBold.ttf"),
    include_bytes!("../assets/fonts/static/GeistMono-Regular.ttf"),
    include_bytes!("../assets/fonts/static/GeistMono-Medium.ttf"),
    include_bytes!("../assets/fonts/static/GeistMono-SemiBold.ttf"),
    include_bytes!("../assets/fonts/static/GeistMono-Bold.ttf"),
    include_bytes!("../assets/fonts/static/GeistMono-ExtraBold.ttf"),
    include_bytes!("../assets/fonts/static/PlusJakartaSans-Regular.ttf"),
    include_bytes!("../assets/fonts/static/PlusJakartaSans-SemiBold.ttf"),
    include_bytes!("../assets/fonts/static/PlusJakartaSans-Bold.ttf"),
    include_bytes!("../assets/fonts/static/PlusJakartaSans-ExtraBold.ttf"),
    include_bytes!("../assets/fonts/static/NotoSansDevanagari-Regular.ttf"),
    include_bytes!("../assets/fonts/static/NotoSansDevanagari-Bold.ttf"),
];

/// Default font family name. Geist is what the Windows build ships, and the
/// static faces above make every weight of it resolvable on Linux too.
const DEFAULT_FONT_FAMILY: &str = "Geist";
/// The monospaced face the notch asks for by name (`GEIST_MONO`).
const MONO_FONT_FAMILY: &str = "Geist Mono";

fn load_venu_faces(db: &mut cosmic_text::fontdb::Database) {
    for face in VENU_FACES {
        db.load_font_data(face.to_vec());
    }
    db.set_sans_serif_family(DEFAULT_FONT_FAMILY);
    db.set_monospace_family(MONO_FONT_FAMILY);
}

/// `tiny-skia` + `cosmic-text` implementation of [`Renderer2D`].
pub struct LinuxRenderer {
    pixmap: Pixmap,
    scale: f32,
    user_transform: Transform,
    clip_stack: Vec<Option<Mask>>,
    layer_stack: Vec<Option<(Pixmap, f32)>>,
    images: HashMap<ImageId, Pixmap>,
    font_system: FontSystem,
    swash_cache: SwashCache,
}

impl Default for LinuxRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl LinuxRenderer {
    pub fn new() -> Self {
        let mut font_system = FontSystem::new();
        // Host fonts stay available for scripts the bundled faces do not
        // cover, but the two families the notch asks for are always ours.
        load_venu_faces(font_system.db_mut());
        Self::with_font_system(font_system)
    }

    /// A renderer that only knows the fonts bundled with Venu.
    ///
    /// [`Self::new`] lets `cosmic-text` scan the host's font directories, so
    /// text shaping depends on whatever the machine happens to have installed.
    /// Golden renders need the same glyphs on every machine, so this
    /// constructor starts from an empty database and loads only the bundled
    /// faces.
    pub fn new_hermetic() -> Self {
        let mut db = cosmic_text::fontdb::Database::new();
        load_venu_faces(&mut db);
        Self::with_font_system(FontSystem::new_with_locale_and_db("en-US".to_string(), db))
    }

    fn with_font_system(font_system: FontSystem) -> Self {
        let Some(pixmap) = Pixmap::new(1, 1) else {
            unreachable!("1x1 pixmap dimensions are always valid");
        };
        Self {
            pixmap,
            scale: 1.0,
            user_transform: Transform::identity(),
            clip_stack: Vec::new(),
            layer_stack: Vec::new(),
            images: HashMap::new(),
            font_system,
            swash_cache: SwashCache::new(),
        }
    }

    /// Borrow the underlying `tiny-skia` pixmap (premultiplied RGBA8).
    pub fn pixmap(&self) -> &Pixmap {
        &self.pixmap
    }

    /// Mutably borrow the underlying `tiny-skia` pixmap (premultiplied RGBA8).
    pub fn pixmap_mut(&mut self) -> &mut Pixmap {
        &mut self.pixmap
    }

    pub(crate) fn font_system_and_cache(&mut self) -> (&mut FontSystem, &mut SwashCache) {
        (&mut self.font_system, &mut self.swash_cache)
    }

    pub(crate) fn shape_text_buffer(
        &mut self,
        text: &str,
        style: &TextStyle,
        max_width: f32,
    ) -> Buffer {
        self.build_text_buffer(text, style, max_width, f32::INFINITY)
    }

    pub(crate) fn get_image(&self, id: ImageId) -> Option<&Pixmap> {
        self.images.get(&id)
    }

    /// Export the framebuffer as little-endian `ARGB8888` bytes (`[B, G, R, A]`
    /// premultiplied) suitable for Wayland `wl_shm`.
    pub fn pixels_argb8888(&self) -> Vec<u8> {
        let mut out = vec![0u8; self.pixmap.data().len()];
        self.write_argb8888(&mut out);
        out
    }

    /// Write the framebuffer as little-endian `ARGB8888` bytes (`[B, G, R, A]`
    /// premultiplied) into `dst` without allocating.
    pub fn write_argb8888(&self, dst: &mut [u8]) {
        let src = self.pixmap.data();
        let len = src.len().min(dst.len());
        for (d, s) in dst[..len]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(src[..len].as_chunks::<4>().0.iter())
        {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = s[3];
        }
    }

    /// Save the current framebuffer as a straight-alpha RGBA PNG file.
    pub fn save_png<P: AsRef<FsPath>>(&self, path: P) -> Result<(), String> {
        let w = self.pixmap.width();
        let h = self.pixmap.height();
        let src = self.pixmap.data();
        let mut straight = Vec::with_capacity(src.len());
        for px in src.as_chunks::<4>().0 {
            let a = px[3];
            if a == 0 {
                straight.extend_from_slice(&[0, 0, 0, 0]);
            } else if a == 255 {
                straight.extend_from_slice(px);
            } else {
                let af = a as f32 / 255.0;
                straight.push(((px[0] as f32 / af).round()).min(255.0) as u8);
                straight.push(((px[1] as f32 / af).round()).min(255.0) as u8);
                straight.push(((px[2] as f32 / af).round()).min(255.0) as u8);
                straight.push(a);
            }
        }
        let img = image::RgbaImage::from_raw(w, h, straight)
            .ok_or_else(|| "failed to construct RgbaImage".to_string())?;
        img.save(path).map_err(|e| format!("save_png failed: {e}"))
    }

    fn effective_transform(&self) -> Transform {
        Transform::from_scale(self.scale, self.scale).pre_concat(self.user_transform)
    }

    fn active_clip(clip_stack: &[Option<Mask>]) -> Option<&Mask> {
        clip_stack.iter().rev().find_map(Option::as_ref)
    }

    fn push_mask_intersect(&mut self, mut mask: Mask) {
        if let Some(prev) = Self::active_clip(&self.clip_stack) {
            for (dst, src) in mask.data_mut().iter_mut().zip(prev.data().iter()) {
                *dst = ((*dst as u16 * *src as u16) / 255) as u8;
            }
        }
        self.clip_stack.push(Some(mask));
    }

    fn fill_tiny_path(&mut self, path: &Path, brush: &Brush) {
        let paint = brush_to_paint(brush);
        let transform = self.effective_transform();
        let clip = Self::active_clip(&self.clip_stack);
        self.pixmap
            .fill_path(path, &paint, FillRule::Winding, transform, clip);
    }

    fn stroke_tiny_path(&mut self, path: &Path, style: StrokeStyle, brush: &Brush) {
        if style.width <= 0.0 {
            return;
        }
        let paint = brush_to_paint(brush);
        let stroke = Stroke {
            width: style.width,
            miter_limit: 4.0,
            line_cap: if style.round_cap {
                LineCap::Round
            } else {
                LineCap::Butt
            },
            line_join: if style.round_join {
                LineJoin::Round
            } else {
                LineJoin::Miter
            },
            dash: None,
        };
        let transform = self.effective_transform();
        let clip = Self::active_clip(&self.clip_stack);
        self.pixmap
            .stroke_path(path, &paint, &stroke, transform, clip);
    }

    /// Resolve a requested family to one the bundled face set actually has.
    ///
    /// Older configs carry Windows family names ("Segoe UI", "Microsoft
    /// YaHei", "Consolas"). cosmic-text would silently shape them with a
    /// random host face, so fall back to the bundled default instead.
    fn resolve_family_owned(&self, name: &str) -> String {
        let known = self.font_system.db().faces().any(|face| {
            face.families
                .iter()
                .any(|(family, _)| family.eq_ignore_ascii_case(name))
        });
        if known {
            name.to_string()
        } else {
            DEFAULT_FONT_FAMILY.to_string()
        }
    }

    fn build_text_buffer(
        &mut self,
        text: &str,
        style: &TextStyle,
        max_width: f32,
        max_height: f32,
    ) -> Buffer {
        let font_size = style.size.max(1.0);
        let line_height = (font_size * 1.25).max(1.0);

        let mut buffer = Buffer::new(&mut self.font_system, Metrics::new(font_size, line_height));

        let width_opt = if max_width.is_finite() && max_width > 0.0 {
            Some(max_width)
        } else {
            None
        };
        let height_opt = if max_height.is_finite() && max_height > 0.0 {
            Some(max_height)
        } else {
            None
        };
        buffer.set_size(&mut self.font_system, width_opt, height_opt);
        buffer.set_wrap(
            &mut self.font_system,
            if style.wrap {
                Wrap::WordOrGlyph
            } else {
                Wrap::None
            },
        );

        let family_name = style
            .family
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|name| self.resolve_family_owned(name))
            .unwrap_or_else(|| DEFAULT_FONT_FAMILY.to_string());

        let weight = match style.weight {
            FontWeight::Normal => Weight::NORMAL,
            FontWeight::Medium => Weight::MEDIUM,
            FontWeight::SemiBold => Weight::SEMIBOLD,
            FontWeight::Bold => Weight::BOLD,
            FontWeight::ExtraBold => Weight::EXTRA_BOLD,
        };

        let attrs = Attrs::new()
            .family(Family::Name(&family_name))
            .weight(weight)
            .style(if style.italic {
                Style::Italic
            } else {
                Style::Normal
            });

        let align = match style.align {
            TextAlign::Left => Align::Left,
            TextAlign::Center => Align::Center,
            TextAlign::Right => Align::Right,
        };

        let display_text =
            if style.ellipsis && !style.wrap && max_width.is_finite() && max_width > 0.0 {
                self.truncate_with_ellipsis(
                    text,
                    font_size,
                    line_height,
                    attrs,
                    max_width,
                    style.tracking,
                )
            } else {
                text.to_string()
            };

        buffer.set_text(
            &mut self.font_system,
            &display_text,
            attrs,
            Shaping::Advanced,
        );
        for line in buffer.lines.iter_mut() {
            line.set_align(Some(align));
        }
        buffer.shape_until_scroll(&mut self.font_system, false);
        buffer
    }

    fn truncate_with_ellipsis(
        &mut self,
        text: &str,
        font_size: f32,
        line_height: f32,
        attrs: Attrs<'_>,
        max_width: f32,
        tracking: f32,
    ) -> String {
        let full_w = self.measure_unwrapped_width(text, font_size, line_height, attrs, tracking);
        if full_w <= max_width {
            return text.to_string();
        }

        let ellipsis = "\u{2026}";
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let mut lo = 0usize;
        let mut hi = chars.len();
        let mut best = String::new();

        while lo <= hi {
            let mid = (lo + hi) / 2;
            let end_byte = if mid == chars.len() {
                text.len()
            } else {
                chars[mid].0
            };
            let candidate = format!("{}{}", &text[..end_byte], ellipsis);
            let w =
                self.measure_unwrapped_width(&candidate, font_size, line_height, attrs, tracking);
            if w <= max_width {
                best = candidate;
                lo = mid + 1;
            } else if mid == 0 {
                break;
            } else {
                hi = mid - 1;
            }
        }

        best
    }

    fn measure_unwrapped_width(
        &mut self,
        text: &str,
        font_size: f32,
        line_height: f32,
        attrs: Attrs<'_>,
        tracking: f32,
    ) -> f32 {
        let mut buffer = Buffer::new(&mut self.font_system, Metrics::new(font_size, line_height));
        buffer.set_size(&mut self.font_system, None, None);
        buffer.set_wrap(&mut self.font_system, Wrap::None);
        buffer.set_text(&mut self.font_system, text, attrs, Shaping::Advanced);
        buffer.shape_until_scroll(&mut self.font_system, false);
        buffer
            .layout_runs()
            .map(|r| r.line_w + tracking_advance(tracking, r.glyphs.len()))
            .fold(0.0f32, f32::max)
    }
}

/// How much wider `tracking` makes a run of `count` glyphs, in logical px.
///
/// The gap trails each glyph except the last, so a run grows by
/// `(count - 1) * tracking` — the same growth DirectWrite's character
/// spacing produces for the uppercase captions the Windows painter tracks.
fn tracking_advance(tracking: f32, count: usize) -> f32 {
    if tracking <= 0.0 || count == 0 {
        return 0.0;
    }
    (count.saturating_sub(1)) as f32 * tracking
}

/// Leftward shift (device px) that keeps a tracked run visually aligned.
///
/// cosmic-text has already placed the run by its untracked width, so a
/// centred or right-aligned run would drift by half or all of the growth.
fn tracking_alignment_shift(align: TextAlign, advance: f32) -> f32 {
    match align {
        TextAlign::Left => 0.0,
        TextAlign::Center => -advance * 0.5,
        TextAlign::Right => -advance,
    }
}

impl Renderer2D for LinuxRenderer {
    fn begin_frame(&mut self, width: u32, height: u32, scale: f32) {
        let w = width.max(1);
        let h = height.max(1);
        if self.pixmap.width() != w || self.pixmap.height() != h {
            if let Some(pm) = Pixmap::new(w, h) {
                self.pixmap = pm;
            } else {
                eprintln!("venu: failed to allocate {w}x{h} framebuffer pixmap");
            }
        }
        self.scale = if scale > 0.0 && scale.is_finite() {
            scale
        } else {
            1.0
        };
        self.user_transform = Transform::identity();
        self.clip_stack.clear();
        self.layer_stack.clear();
    }

    fn clear(&mut self, color: Rgba) {
        self.pixmap.fill(rgba_to_color(color));
    }

    fn fill_rect(&mut self, rect: Rect, brush: &Brush) {
        if let Some(sk_rect) = to_skia_rect(rect) {
            let path = PathBuilder::from_rect(sk_rect);
            self.fill_tiny_path(&path, brush);
        }
    }

    fn stroke_rect(&mut self, rect: Rect, stroke: StrokeStyle, brush: &Brush) {
        if let Some(sk_rect) = to_skia_rect(rect) {
            let path = PathBuilder::from_rect(sk_rect);
            self.stroke_tiny_path(&path, stroke, brush);
        }
    }

    fn fill_rounded_rect(&mut self, rect: Rect, radius: f32, brush: &Brush) {
        if let Some(path) = rounded_rect_path(rect, radius) {
            self.fill_tiny_path(&path, brush);
        }
    }

    fn stroke_rounded_rect(&mut self, rect: Rect, radius: f32, stroke: StrokeStyle, brush: &Brush) {
        if let Some(path) = rounded_rect_path(rect, radius) {
            self.stroke_tiny_path(&path, stroke, brush);
        }
    }

    fn fill_ellipse(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, brush: &Brush) {
        if let Some(path) = ellipse_path(cx, cy, rx, ry) {
            self.fill_tiny_path(&path, brush);
        }
    }

    fn stroke_ellipse(
        &mut self,
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        stroke: StrokeStyle,
        brush: &Brush,
    ) {
        if let Some(path) = ellipse_path(cx, cy, rx, ry) {
            self.stroke_tiny_path(&path, stroke, brush);
        }
    }

    fn draw_line(&mut self, a: Point, b: Point, stroke: StrokeStyle, brush: &Brush) {
        let mut pb = PathBuilder::new();
        pb.move_to(a.x, a.y);
        pb.line_to(b.x, b.y);
        if let Some(path) = pb.finish() {
            self.stroke_tiny_path(&path, stroke, brush);
        }
    }

    fn fill_path(&mut self, path: &[PathCmd], brush: &Brush) {
        if let Some(sk_path) = cmds_to_path(path) {
            self.fill_tiny_path(&sk_path, brush);
        }
    }

    fn stroke_path(&mut self, path: &[PathCmd], stroke: StrokeStyle, brush: &Brush) {
        if let Some(sk_path) = cmds_to_path(path) {
            self.stroke_tiny_path(&sk_path, stroke, brush);
        }
    }

    fn upload_image(&mut self, id: ImageId, data: &ImageData) {
        if data.width == 0 || data.height == 0 {
            return;
        }
        let expected = (data.width as usize) * (data.height as usize) * 4;
        if data.rgba.len() < expected {
            return;
        }
        let Some(mut pixmap) = Pixmap::new(data.width, data.height) else {
            return;
        };
        for (dst, src) in pixmap
            .data_mut()
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(data.rgba[..expected].as_chunks::<4>().0.iter())
        {
            let a = src[3] as f32 / 255.0;
            dst[0] = (src[0] as f32 * a).round().min(255.0) as u8;
            dst[1] = (src[1] as f32 * a).round().min(255.0) as u8;
            dst[2] = (src[2] as f32 * a).round().min(255.0) as u8;
            dst[3] = src[3];
        }
        self.images.insert(id, pixmap);
    }

    fn evict_image(&mut self, id: ImageId) {
        self.images.remove(&id);
    }

    fn draw_image(&mut self, id: ImageId, dst: Rect, corner_radius: f32, opacity: f32) {
        let Some(src) = self.images.get(&id) else {
            return;
        };
        let w = dst.width();
        let h = dst.height();
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let Some(path) = rounded_rect_path(dst, corner_radius) else {
            return;
        };
        let sx = w / src.width() as f32;
        let sy = h / src.height() as f32;
        let pattern_transform = Transform::from_scale(sx, sy).post_translate(dst.left, dst.top);
        let paint = Paint {
            shader: Pattern::new(
                src.as_ref(),
                SpreadMode::Pad,
                FilterQuality::Bilinear,
                opacity.clamp(0.0, 1.0),
                pattern_transform,
            ),
            blend_mode: BlendMode::SourceOver,
            anti_alias: true,
            force_hq_pipeline: false,
        };
        let transform = self.effective_transform();
        let clip = Self::active_clip(&self.clip_stack);
        self.pixmap
            .fill_path(&path, &paint, FillRule::Winding, transform, clip);
    }

    fn push_clip_rect(&mut self, rect: Rect) {
        let Some(mut mask) = Mask::new(self.pixmap.width(), self.pixmap.height()) else {
            self.clip_stack.push(None);
            return;
        };
        if let Some(sk_rect) = to_skia_rect(rect) {
            let path = PathBuilder::from_rect(sk_rect);
            mask.fill_path(&path, FillRule::Winding, true, self.effective_transform());
        }
        self.push_mask_intersect(mask);
    }

    fn pop_clip_rect(&mut self) {
        self.clip_stack.pop();
    }

    fn push_clip_path(&mut self, path: &[PathCmd]) {
        let Some(mut mask) = Mask::new(self.pixmap.width(), self.pixmap.height()) else {
            self.clip_stack.push(None);
            return;
        };
        if let Some(sk_path) = cmds_to_path(path) {
            mask.fill_path(
                &sk_path,
                FillRule::Winding,
                true,
                self.effective_transform(),
            );
        }
        self.push_mask_intersect(mask);
    }

    fn pop_clip_path(&mut self) {
        self.clip_stack.pop();
    }

    fn push_opacity(&mut self, alpha: f32) {
        let w = self.pixmap.width();
        let h = self.pixmap.height();
        let Some(fresh) = Pixmap::new(w, h) else {
            self.layer_stack.push(None);
            return;
        };
        let parent = std::mem::replace(&mut self.pixmap, fresh);
        self.layer_stack.push(Some((parent, alpha.clamp(0.0, 1.0))));
    }

    fn pop_opacity(&mut self) {
        if let Some(Some((parent, alpha))) = self.layer_stack.pop() {
            let layer = std::mem::replace(&mut self.pixmap, parent);
            let paint = PixmapPaint {
                opacity: alpha,
                blend_mode: BlendMode::SourceOver,
                quality: FilterQuality::Nearest,
            };
            self.pixmap
                .draw_pixmap(0, 0, layer.as_ref(), &paint, Transform::identity(), None);
        }
    }

    fn compose_squash(&mut self, scale: (f32, f32), anchor: Point, opacity: f32) {
        let (sx, sy) = scale;
        let opacity = opacity.clamp(0.0, 1.0);
        // At rest — and that is every frame outside a fold — nothing may touch
        // the buffer, not even a copy: the identity case has to be free.
        if sx == 1.0 && sy == 1.0 && opacity >= 1.0 {
            return;
        }
        if !sx.is_finite() || !sy.is_finite() || sx <= 0.0 || sy <= 0.0 {
            return;
        }
        let (w, h) = (self.pixmap.width() as f32, self.pixmap.height() as f32);
        if w <= 0.0 || h <= 0.0 {
            return;
        }

        // The pattern's own transform maps source pixels to device pixels, so
        // the anchor arrives in logical px and leaves scaled to the buffer.
        let (ax, ay) = (anchor.x * self.scale, anchor.y * self.scale);
        let src = self.pixmap.clone();
        self.pixmap.fill(Color::TRANSPARENT);
        if opacity <= 0.0 {
            // Content fully faded: the cleared frame *is* the result.
            return;
        }

        // Only the image of the source rectangle can receive anything. Pad
        // spread would otherwise repeat the border row/column of the frame,
        // smearing the silhouette into the margins during the overshoot.
        let x0 = (ax + (0.0 - ax) * sx).min(ax + (w - ax) * sx).max(0.0);
        let x1 = (ax + (0.0 - ax) * sx).max(ax + (w - ax) * sx).min(w);
        let y0 = (ay + (0.0 - ay) * sy).min(ay + (h - ay) * sy).max(0.0);
        let y1 = (ay + (0.0 - ay) * sy).max(ay + (h - ay) * sy).min(h);
        let Some(rect) = SkiaRect::from_ltrb(x0, y0, x1, y1) else {
            return;
        };

        let transform = Transform::from_translate(ax, ay)
            .pre_scale(sx, sy)
            .pre_translate(-ax, -ay);
        let paint = Paint {
            shader: Pattern::new(
                src.as_ref(),
                SpreadMode::Pad,
                FilterQuality::Bilinear,
                opacity,
                transform,
            ),
            blend_mode: BlendMode::SourceOver,
            // The destination rect is pixel-aligned and only the inside of it
            // is sampled, so edge antialiasing would add cost for nothing.
            anti_alias: false,
            force_hq_pipeline: false,
        };
        self.pixmap
            .fill_rect(rect, &paint, Transform::identity(), None);
    }

    fn set_transform(&mut self, matrix: [f32; 6]) {
        self.user_transform = Transform::from_row(
            matrix[0], matrix[1], matrix[2], matrix[3], matrix[4], matrix[5],
        );
    }

    fn reset_transform(&mut self) {
        self.user_transform = Transform::identity();
    }

    fn measure_text(&mut self, text: &str, style: &TextStyle, max_width: f32) -> Size {
        let buffer = self.build_text_buffer(text, style, max_width, f32::INFINITY);
        let mut width = 0.0f32;
        let mut line_count = 0usize;
        for run in buffer.layout_runs() {
            width = width.max(run.line_w + tracking_advance(style.tracking, run.glyphs.len()));
            line_count += 1;
        }
        let line_height = buffer.metrics().line_height;
        let height = if line_count == 0 {
            0.0
        } else {
            line_count as f32 * line_height
        };
        Size::new(width, height)
    }

    fn draw_text(&mut self, text: &str, style: &TextStyle, rect: Rect, color: Rgba) {
        let rect_w = rect.width();
        let rect_h = rect.height();
        if rect_w <= 0.0 || rect_h <= 0.0 || text.is_empty() || color[3] <= 0.0 {
            return;
        }

        let buffer = self.build_text_buffer(text, style, rect_w, rect_h);
        let line_count = buffer.layout_runs().count();
        if line_count == 0 {
            return;
        }
        let total_h = line_count as f32 * buffer.metrics().line_height;
        let y_offset = match style.valign {
            TextVAlign::Top => 0.0,
            TextVAlign::Center => ((rect_h - total_h) * 0.5).max(0.0),
            TextVAlign::Bottom => (rect_h - total_h).max(0.0),
        };

        let transform = self.effective_transform();
        let origin_x = rect.left * transform.sx + transform.tx;
        let origin_y = (rect.top + y_offset) * transform.sy + transform.ty;

        let fb_w = self.pixmap.width() as i32;
        let fb_h = self.pixmap.height() as i32;

        let cr = (color[0].clamp(0.0, 1.0) * 255.0).round() as u8;
        let cg = (color[1].clamp(0.0, 1.0) * 255.0).round() as u8;
        let cb = (color[2].clamp(0.0, 1.0) * 255.0).round() as u8;
        let ca = color[3].clamp(0.0, 1.0);

        for run in buffer.layout_runs() {
            // Tracking is per run and restarts on every line: DirectWrite's
            // character spacing widens each run by `(n - 1) * tracking`, and
            // the run is nudged back so centred/right text stays put.
            let advance = tracking_advance(style.tracking, run.glyphs.len());
            let shift = tracking_alignment_shift(style.align, advance) * self.scale;
            let step = style.tracking.max(0.0) * self.scale;
            for (index, glyph) in run.glyphs.iter().enumerate() {
                let physical = glyph.physical(
                    (origin_x + shift + index as f32 * step, origin_y),
                    self.scale,
                );
                let Some(image) = self
                    .swash_cache
                    .get_image(&mut self.font_system, physical.cache_key)
                else {
                    continue;
                };

                let gx = physical.x + image.placement.left;
                let gy =
                    physical.y + (run.line_y * self.scale).round() as i32 - image.placement.top;
                let gw = image.placement.width as i32;
                let gh = image.placement.height as i32;

                for iy in 0..gh {
                    let py = gy + iy;
                    if py < 0 || py >= fb_h {
                        continue;
                    }
                    for ix in 0..gw {
                        let px = gx + ix;
                        if px < 0 || px >= fb_w {
                            continue;
                        }
                        let clip_alpha = if let Some(mask) = Self::active_clip(&self.clip_stack) {
                            let idx = (py as usize) * (fb_w as usize) + (px as usize);
                            mask.data()[idx] as f32 / 255.0
                        } else {
                            1.0
                        };
                        if clip_alpha <= 0.0 {
                            continue;
                        }

                        let pidx = ((py as usize) * (fb_w as usize) + (px as usize)) * 4;
                        let gidx = (iy as usize) * (gw as usize) + (ix as usize);

                        match image.content {
                            SwashContent::Mask => {
                                let cov = image.data[gidx] as f32 / 255.0;
                                let a = cov * ca * clip_alpha;
                                if a > 0.0 {
                                    blend_premul(
                                        &mut self.pixmap.data_mut()[pidx..pidx + 4],
                                        cr,
                                        cg,
                                        cb,
                                        a,
                                    );
                                }
                            }
                            SwashContent::SubpixelMask => {
                                let sidx = gidx * 3;
                                let cov = (image.data[sidx] as u16
                                    + image.data[sidx + 1] as u16
                                    + image.data[sidx + 2] as u16)
                                    as f32
                                    / (3.0 * 255.0);
                                let a = cov * ca * clip_alpha;
                                if a > 0.0 {
                                    blend_premul(
                                        &mut self.pixmap.data_mut()[pidx..pidx + 4],
                                        cr,
                                        cg,
                                        cb,
                                        a,
                                    );
                                }
                            }
                            SwashContent::Color => {
                                let sidx = gidx * 4;
                                let sr = image.data[sidx];
                                let sg = image.data[sidx + 1];
                                let sb = image.data[sidx + 2];
                                let sa = (image.data[sidx + 3] as f32 / 255.0) * ca * clip_alpha;
                                if sa > 0.0 {
                                    blend_premul(
                                        &mut self.pixmap.data_mut()[pidx..pidx + 4],
                                        sr,
                                        sg,
                                        sb,
                                        sa,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn end_frame(&mut self) {
        while !self.layer_stack.is_empty() {
            self.pop_opacity();
        }
        self.clip_stack.clear();
    }
}

pub(crate) fn blend_premul(dst: &mut [u8], sr: u8, sg: u8, sb: u8, sa: f32) {
    let inv = 1.0 - sa;
    let r = (sr as f32 * sa + dst[0] as f32 * inv).round().min(255.0) as u8;
    let g = (sg as f32 * sa + dst[1] as f32 * inv).round().min(255.0) as u8;
    let b = (sb as f32 * sa + dst[2] as f32 * inv).round().min(255.0) as u8;
    let a = (255.0 * sa + dst[3] as f32 * inv).round().min(255.0) as u8;
    dst[0] = r;
    dst[1] = g;
    dst[2] = b;
    dst[3] = a;
}

fn rgba_to_color(c: Rgba) -> Color {
    Color::from_rgba(
        c[0].clamp(0.0, 1.0),
        c[1].clamp(0.0, 1.0),
        c[2].clamp(0.0, 1.0),
        c[3].clamp(0.0, 1.0),
    )
    .unwrap_or(Color::TRANSPARENT)
}

fn brush_to_paint(brush: &Brush) -> Paint<'static> {
    let shader = match brush {
        Brush::Solid(c) => Shader::SolidColor(rgba_to_color(*c)),
        Brush::LinearGradient { start, end, stops } => {
            if stops.is_empty() {
                Shader::SolidColor(Color::TRANSPARENT)
            } else if stops.len() == 1 {
                Shader::SolidColor(rgba_to_color(stops[0].1))
            } else {
                let sk_stops: Vec<GradientStop> = stops
                    .iter()
                    .map(|(pos, c)| GradientStop::new(pos.clamp(0.0, 1.0), rgba_to_color(*c)))
                    .collect();
                LinearGradient::new(
                    SkiaPoint::from_xy(start.x, start.y),
                    SkiaPoint::from_xy(end.x, end.y),
                    sk_stops,
                    SpreadMode::Pad,
                    Transform::identity(),
                )
                .unwrap_or(Shader::SolidColor(rgba_to_color(stops[0].1)))
            }
        }
        Brush::RadialGradient {
            center,
            radius,
            stops,
        } => {
            if stops.is_empty() {
                Shader::SolidColor(Color::TRANSPARENT)
            } else if stops.len() == 1 {
                Shader::SolidColor(rgba_to_color(stops[0].1))
            } else {
                let sk_stops: Vec<GradientStop> = stops
                    .iter()
                    .map(|(pos, c)| GradientStop::new(pos.clamp(0.0, 1.0), rgba_to_color(*c)))
                    .collect();
                let c = SkiaPoint::from_xy(center.x, center.y);
                RadialGradient::new(
                    c,
                    c,
                    radius.max(0.001),
                    sk_stops,
                    SpreadMode::Pad,
                    Transform::identity(),
                )
                .unwrap_or(Shader::SolidColor(rgba_to_color(stops[0].1)))
            }
        }
    };

    Paint {
        shader,
        blend_mode: BlendMode::SourceOver,
        anti_alias: true,
        force_hq_pipeline: false,
    }
}

fn to_skia_rect(rect: Rect) -> Option<SkiaRect> {
    let w = rect.width();
    let h = rect.height();
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    SkiaRect::from_xywh(rect.left, rect.top, w, h)
}

pub(crate) fn rounded_rect_path(rect: Rect, radius: f32) -> Option<Path> {
    let w = rect.width();
    let h = rect.height();
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = radius.max(0.0).min(w * 0.5).min(h * 0.5);
    if r <= 0.0 {
        return Some(PathBuilder::from_rect(SkiaRect::from_xywh(
            rect.left, rect.top, w, h,
        )?));
    }
    let k = 0.552_284_8 * r;
    let (l, t, right, b) = (rect.left, rect.top, rect.right, rect.bottom);

    let mut pb = PathBuilder::new();
    pb.move_to(l + r, t);
    pb.line_to(right - r, t);
    pb.cubic_to(right - r + k, t, right, t + r - k, right, t + r);
    pb.line_to(right, b - r);
    pb.cubic_to(right, b - r + k, right - r + k, b, right - r, b);
    pb.line_to(l + r, b);
    pb.cubic_to(l + r - k, b, l, b - r + k, l, b - r);
    pb.line_to(l, t + r);
    pb.cubic_to(l, t + r - k, l + r - k, t, l + r, t);
    pb.close();
    pb.finish()
}

fn ellipse_path(cx: f32, cy: f32, rx: f32, ry: f32) -> Option<Path> {
    if rx <= 0.0 || ry <= 0.0 {
        return None;
    }
    let rect = SkiaRect::from_xywh(cx - rx, cy - ry, rx * 2.0, ry * 2.0)?;
    PathBuilder::from_oval(rect)
}

fn cmds_to_path(cmds: &[PathCmd]) -> Option<Path> {
    if cmds.is_empty() {
        return None;
    }
    let mut pb = PathBuilder::new();
    for cmd in cmds {
        match *cmd {
            PathCmd::MoveTo(x, y) => pb.move_to(x, y),
            PathCmd::LineTo(x, y) => pb.line_to(x, y),
            PathCmd::QuadTo(cx, cy, x, y) => pb.quad_to(cx, cy, x, y),
            PathCmd::CubicTo(c1x, c1y, c2x, c2y, x, y) => pb.cubic_to(c1x, c1y, c2x, c2y, x, y),
            PathCmd::Close => pb.close(),
        }
    }
    pb.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn families(renderer: &LinuxRenderer) -> Vec<String> {
        renderer
            .font_system
            .db()
            .faces()
            .flat_map(|face| face.families.iter().map(|(name, _)| name.clone()))
            .collect()
    }

    #[test]
    fn hermetic_renderer_loads_only_the_bundled_faces() {
        let renderer = LinuxRenderer::new_hermetic();
        let db = renderer.font_system.db();

        assert_eq!(
            db.faces().count(),
            VENU_FACES.len(),
            "hermetic renderer should hold exactly the bundled faces, got families {:?}",
            families(&renderer)
        );
        for face in db.faces() {
            assert!(
                matches!(face.source, cosmic_text::fontdb::Source::Binary(_)),
                "hermetic renderer loaded a font from disk: {:?}",
                face.families
            );
        }

        let names = families(&renderer);
        for expected in [
            "Geist",
            "Geist Mono",
            "Plus Jakarta Sans",
            "Noto Sans Devanagari",
        ] {
            assert!(
                names.iter().any(|n| n == expected),
                "bundled {expected} face missing, got {names:?}"
            );
        }

        // Every weight the painter asks for must resolve inside Geist, or
        // cosmic-text silently swaps in a host face.
        for weight in [
            cosmic_text::Weight::NORMAL,
            cosmic_text::Weight::MEDIUM,
            cosmic_text::Weight::SEMIBOLD,
            cosmic_text::Weight::BOLD,
            cosmic_text::Weight::EXTRA_BOLD,
        ] {
            assert!(
                db.faces().any(|face| {
                    face.weight == weight && face.families.iter().any(|(name, _)| name == "Geist")
                }),
                "Geist has no {weight:?} face"
            );
        }
    }

    #[test]
    fn hermetic_renderer_draws_text_without_host_fonts() {
        let mut renderer = LinuxRenderer::new_hermetic();
        renderer.begin_frame(240, 64, 1.0);
        renderer.clear([0.0, 0.0, 0.0, 0.0]);

        let style = TextStyle {
            family: Some("Plus Jakarta Sans".to_string()),
            size: 28.0,
            weight: FontWeight::SemiBold,
            ..Default::default()
        };
        let measured = renderer.measure_text("VENU 14:30", &style, 220.0);
        assert!(
            measured.width > 40.0 && measured.height > 10.0,
            "bundled font should measure glyphs, got {measured:?}"
        );

        renderer.draw_text(
            "VENU 14:30",
            &style,
            Rect::new(0.0, 0.0, 220.0, 48.0),
            [1.0, 1.0, 1.0, 1.0],
        );
        renderer.end_frame();

        let lit = renderer
            .pixmap()
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] > 0)
            .count();
        assert!(lit > 100, "expected rendered glyph coverage, got {lit}");
    }

    /// Alpha of one pixel in the current framebuffer.
    fn alpha_at(renderer: &LinuxRenderer, x: u32, y: u32) -> u8 {
        let idx = ((y * renderer.pixmap().width() + x) * 4 + 3) as usize;
        renderer.pixmap().data()[idx]
    }

    #[test]
    fn composing_by_identity_leaves_every_pixel_alone() {
        let mut renderer = LinuxRenderer::new_hermetic();
        renderer.begin_frame(64, 40, 1.0);
        renderer.clear([0.0, 0.0, 0.0, 0.0]);
        renderer.fill_rect(
            Rect::new(8.0, 6.0, 40.0, 30.0),
            &Brush::Solid([0.9, 0.4, 0.2, 1.0]),
        );
        renderer.fill_rounded_rect(
            Rect::new(44.0, 2.0, 60.0, 24.0),
            6.0,
            &Brush::Solid([0.2, 0.8, 0.5, 0.5]),
        );
        let before = renderer.pixmap().data().to_vec();

        // The resting frame calls this with an untouched scale: it has to be a
        // true no-op, or every still frame would pay a copy and drift a pixel.
        renderer.compose_squash((1.0, 1.0), Point::new(32.0, 0.0), 1.0);

        assert_eq!(
            renderer.pixmap().data(),
            before.as_slice(),
            "an identity squash must not touch the framebuffer"
        );
    }

    #[test]
    fn a_half_squash_keeps_the_top_row_fixed() {
        let mut renderer = LinuxRenderer::new_hermetic();
        renderer.begin_frame(64, 60, 1.0);
        renderer.clear([0.0, 0.0, 0.0, 0.0]);
        // One band on the anchor row, one twice as far down.
        renderer.fill_rect(
            Rect::new(0.0, 0.0, 64.0, 4.0),
            &Brush::Solid([1.0, 1.0, 1.0, 1.0]),
        );
        renderer.fill_rect(
            Rect::new(0.0, 40.0, 64.0, 44.0),
            &Brush::Solid([1.0, 1.0, 1.0, 1.0]),
        );

        // Anchored at the top edge: the notch is pinned to the bezel, so the
        // fold must pull everything *up* into that edge, not towards the middle.
        renderer.compose_squash((1.0, 0.5), Point::new(32.0, 0.0), 1.0);

        assert_eq!(
            alpha_at(&renderer, 4, 0),
            255,
            "the anchor row must stay lit and in place"
        );
        assert_eq!(
            alpha_at(&renderer, 4, 1),
            255,
            "rows 0..4 land on rows 0..2: the band halves in place"
        );
        assert_eq!(
            alpha_at(&renderer, 4, 2),
            0,
            "past the halved band the row is dark again"
        );
        assert_eq!(
            alpha_at(&renderer, 4, 3),
            0,
            "the top band is half as tall, not shifted down"
        );
        assert_eq!(
            alpha_at(&renderer, 4, 20),
            255,
            "the lower band should have moved up to half its distance"
        );
        assert_eq!(
            alpha_at(&renderer, 4, 21),
            255,
            "rows 40..44 land on rows 20..22"
        );
        assert_eq!(
            alpha_at(&renderer, 4, 22),
            0,
            "nothing below the halved lower band"
        );
        assert_eq!(
            alpha_at(&renderer, 4, 40),
            0,
            "the lower band must leave its original row behind"
        );
        // Nothing at the very top is halved in width either.
        assert_eq!(alpha_at(&renderer, 63, 0), 255);
    }

    /// Horizontal extent of the pixels a run of text actually lit.
    fn lit_extent(renderer: &LinuxRenderer) -> (i32, i32, usize) {
        let width = renderer.pixmap().width() as i32;
        let mut min_x = i32::MAX;
        let mut max_x = i32::MIN;
        let mut lit = 0usize;
        for (index, px) in renderer
            .pixmap()
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
        {
            if px[3] == 0 {
                continue;
            }
            lit += 1;
            let x = index as i32 % width;
            min_x = min_x.min(x);
            max_x = max_x.max(x);
        }
        (min_x, max_x, lit)
    }

    #[test]
    fn tracking_widens_measured_text_by_one_gap_per_glyph() {
        let mut renderer = LinuxRenderer::new_hermetic();
        let base = TextStyle {
            family: Some("Geist".to_string()),
            size: 11.0,
            weight: FontWeight::ExtraBold,
            ..Default::default()
        };
        let tracked = TextStyle {
            tracking: 1.7,
            ..base.clone()
        };
        let text = "CONTEXT WINDOW";

        let plain = renderer.measure_text(text, &base, 2000.0).width;
        let spaced = renderer.measure_text(text, &tracked, 2000.0).width;
        let expected = (text.chars().count() - 1) as f32 * 1.7;
        assert!(
            (spaced - plain - expected).abs() < 1.0,
            "tracked {spaced} vs untracked {plain}: expected +{expected}"
        );
    }

    #[test]
    fn tracked_text_draws_wider_inside_a_clip_rect() {
        let text = "ON DECK";
        let rect = Rect::new(0.0, 0.0, 300.0, 24.0);
        let base = TextStyle {
            family: Some("Geist".to_string()),
            size: 11.0,
            weight: FontWeight::ExtraBold,
            ..Default::default()
        };
        let tracked = TextStyle {
            tracking: 1.7,
            ..base.clone()
        };

        let draw = |style: &TextStyle| {
            let mut renderer = LinuxRenderer::new_hermetic();
            renderer.begin_frame(320, 32, 1.0);
            renderer.clear([0.0, 0.0, 0.0, 0.0]);
            renderer.push_clip_rect(Rect::new(0.0, 0.0, 310.0, 30.0));
            renderer.draw_text(text, style, rect, [1.0, 1.0, 1.0, 1.0]);
            renderer.pop_clip_rect();
            renderer.end_frame();
            lit_extent(&renderer)
        };

        let (_, plain_right, plain_lit) = draw(&base);
        let (_, spaced_right, spaced_lit) = draw(&tracked);
        assert!(plain_lit > 50 && spaced_lit > 50, "glyphs went missing");
        assert!(
            spaced_right - plain_right >= 6,
            "tracked run should reach {spaced_right}, untracked reached {plain_right}"
        );
    }
}
