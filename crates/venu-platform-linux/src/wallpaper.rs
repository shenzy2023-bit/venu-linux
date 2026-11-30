//! KDE Plasma 6 wallpaper discovery, framing preview helpers, and dominant
//! accent color extraction using the `image` crate.

use std::fs;
use std::path::{Path, PathBuf};

use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView};
use venu_core::notch::layout::Rect;
use venu_core::notch::theme::Rgba;
use venu_core::platform::ImageData;

const PLASMA_APPLETS_RC: &str = "plasma-org.kde.plasma.desktop-appletsrc";
const DEFAULT_ACCENT: Rgba = [0.463, 0.580, 0.980, 1.0];
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp", "avif"];
/// Video wallpapers (the Plasma video plugin's `LastVideo=`) cannot be decoded
/// by the `image` crate, so they are only usable through a still preview.
const VIDEO_EXTENSIONS: &[&str] = &["mp4", "webm", "mkv", "mov"];
/// Extensions a still preview of a video wallpaper is looked up under, in
/// preference order.
const PREVIEW_IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp"];

/// Resolve `$XDG_CONFIG_HOME/plasma-org.kde.plasma.desktop-appletsrc` or
/// `~/.config/plasma-org.kde.plasma.desktop-appletsrc`.
pub fn plasma_applets_rc_path() -> Option<PathBuf> {
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".config"))
        })?;
    Some(config_home.join(PLASMA_APPLETS_RC))
}

/// Read and resolve the active KDE Plasma 6 wallpaper image path.
pub fn active_plasma_wallpaper() -> Option<PathBuf> {
    let rc_path = plasma_applets_rc_path()?;
    let contents = fs::read_to_string(rc_path).ok()?;
    let raw = parse_plasma_wallpaper_rc(&contents)?;
    resolve_wallpaper_path(&raw)
}

/// Wallpaper plugin of a panel containment; a panel never owns the desktop
/// backdrop even when it carries an `Image=` of its own.
const PANEL_PLUGIN: &str = "org.kde.panel";

/// Keys wallpaper plugins use for the picture they show, in preference order:
/// `Image=` is the plain picture, `SlidePaths=` the slideshow folder, `LastVideo=`
/// the video plugin's last frame source, and `model=` the comma separated frame
/// list that Librepixel-style dynamic plugins store instead of `Image=`.
const WALLPAPER_KEYS: &[&str] = &["Image", "SlidePaths", "LastVideo", "model"];

/// One `[A][B]...` section of the appletsrc, with its entries in file order.
struct AppletsSection {
    path: Vec<String>,
    entries: Vec<(String, String)>,
}

impl AppletsSection {
    /// Last value wins, matching KDE's INI writer.
    fn get(&self, key: &str) -> Option<&str> {
        self.entries
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
}

/// One desktop/panel containment and every wallpaper section below it.
struct Containment {
    plugin: Option<String>,
    wallpaper_plugin: Option<String>,
    /// `(plugin, entries)` in file order.
    wallpapers: Vec<(String, Vec<(String, String)>)>,
}

impl Containment {
    fn is_panel(&self) -> bool {
        [self.plugin.as_deref(), self.wallpaper_plugin.as_deref()]
            .into_iter()
            .flatten()
            .any(|plugin| plugin.eq_ignore_ascii_case(PANEL_PLUGIN))
    }

    /// The picture this containment would show, preferring the wallpaper plugin
    /// the containment actually names so a leftover section from an uninstalled
    /// plugin cannot win.
    fn wallpaper_value(&self) -> Option<String> {
        let active = self.wallpaper_plugin.as_deref();
        let (preferred, rest): (Vec<_>, Vec<_>) = self
            .wallpapers
            .iter()
            .partition(|(plugin, _)| Some(plugin.as_str()) == active);
        preferred
            .into_iter()
            .chain(rest)
            .find_map(|(_, entries)| group_value(entries))
    }
}

/// Parse the active wallpaper out of `plasma-org.kde.plasma.desktop-appletsrc`.
///
/// The file is plugin-agnostic: the desktop containment can run
/// `org.kde.image`, a slideshow, a video or a third-party dynamic wallpaper, and
/// each stores its picture under `[Containments][N][Wallpaper][<plugin>][General]`
/// with a different key. Panel containments are skipped even when they carry an
/// `Image=` — they draw the panel background, not the desktop.
pub fn parse_plasma_wallpaper_rc(contents: &str) -> Option<String> {
    let sections = parse_applets_sections(contents);
    let mut containments: Vec<(String, Containment)> = Vec::new();

    for section in &sections {
        let Some((id, kind)) = containment_ref(&section.path) else {
            continue;
        };
        let index = match containments.iter().position(|(seen, _)| seen == id) {
            Some(index) => index,
            None => {
                containments.push((
                    id.to_owned(),
                    Containment {
                        plugin: None,
                        wallpaper_plugin: None,
                        wallpapers: Vec::new(),
                    },
                ));
                containments.len() - 1
            }
        };
        let containment = &mut containments[index].1;
        match kind {
            ContainmentRef::Root => {
                if let Some(plugin) = section.get("plugin") {
                    containment.plugin = Some(plugin.to_owned());
                }
                if let Some(plugin) = section.get("wallpaperplugin") {
                    containment.wallpaper_plugin = Some(plugin.to_owned());
                }
            }
            ContainmentRef::Wallpaper(plugin) => {
                let entries = section
                    .entries
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect::<Vec<_>>();
                match containment
                    .wallpapers
                    .iter_mut()
                    .find(|(seen, _)| seen == plugin)
                {
                    Some((_, merged)) => merged.extend(entries),
                    None => containment.wallpapers.push((plugin.to_owned(), entries)),
                }
            }
        }
    }

    containments
        .into_iter()
        .filter(|(_, containment)| !containment.is_panel())
        .find_map(|(_, containment)| containment.wallpaper_value())
}

enum ContainmentRef<'a> {
    /// `[Containments][N]` itself.
    Root,
    /// `[Containments][N][Wallpaper][plugin]...`.
    Wallpaper(&'a str),
}

/// Classify a section path and return its containment id.
fn containment_ref(path: &[String]) -> Option<(&str, ContainmentRef<'_>)> {
    let id = path.get(1)?.as_str();
    if !path.first().is_some_and(|head| head == "Containments") {
        return None;
    }
    match path.get(2).map(String::as_str) {
        None => Some((id, ContainmentRef::Root)),
        Some("Wallpaper") => {
            let plugin = path.get(3)?;
            Some((id, ContainmentRef::Wallpaper(plugin)))
        }
        // Applets, ConfigDialog, ... do not describe the backdrop.
        Some(_) => None,
    }
}

fn parse_applets_sections(contents: &str) -> Vec<AppletsSection> {
    let mut sections: Vec<AppletsSection> = Vec::new();
    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(path) = parse_section_header(line) {
            sections.push(AppletsSection {
                path,
                entries: Vec::new(),
            });
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if let Some(section) = sections.last_mut() {
            section
                .entries
                .push((key.trim().to_owned(), value.trim().to_owned()));
        }
    }
    sections
}

fn parse_section_header(line: &str) -> Option<Vec<String>> {
    let inner = line.strip_prefix('[')?.strip_suffix(']')?;
    let parts: Vec<String> = inner.split("][").map(str::to_owned).collect();
    if parts.iter().any(String::is_empty) {
        return None;
    }
    Some(parts)
}

fn group_value(entries: &[(String, String)]) -> Option<String> {
    for key in WALLPAPER_KEYS {
        let Some(raw) = lookup(entries, key) else {
            continue;
        };
        let candidate = match *key {
            // `SlidePaths` and `model` are comma separated lists; Plasma shows
            // the first entry, so that is the frame the accent comes from.
            "SlidePaths" | "model" => match first_list_entry(raw) {
                Some(first) => first,
                None => continue,
            },
            _ => raw.trim().to_owned(),
        };
        if !candidate.is_empty() {
            return Some(candidate);
        }
    }
    None
}

fn lookup<'a>(entries: &'a [(String, String)], key: &str) -> Option<&'a str> {
    entries
        .iter()
        .rev()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

fn first_list_entry(raw: &str) -> Option<String> {
    raw.split(',')
        .map(str::trim)
        .find(|entry| !entry.is_empty())
        .map(str::to_owned)
}

/// Strip `file://` URLs (with basic percent-decoding) and resolve Plasma
/// wallpaper pack directories to an actual image file.
pub fn resolve_wallpaper_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let decoded = if let Some(rest) = trimmed.strip_prefix("file://") {
        percent_decode(rest)
    } else {
        trimmed.to_owned()
    };

    let path = PathBuf::from(&decoded);
    if path.is_file() {
        // A video wallpaper has no single frame on disk; the `image` decoder
        // would only fail on the raw container, so resolve to its still preview.
        if is_video(&path) {
            return video_preview_image(&path);
        }
        return Some(path);
    }
    if path.is_dir() {
        return pick_image_from_pack(&path);
    }
    None
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Resolve a Plasma wallpaper package directory (`contents/images/...` or
/// direct image files) to the largest available image.
fn pick_image_from_pack(dir: &Path) -> Option<PathBuf> {
    let candidates = [
        dir.join("contents").join("images"),
        dir.join("contents").join("images_dark"),
        dir.to_path_buf(),
    ];

    for candidate in &candidates {
        if !candidate.is_dir() {
            continue;
        }
        if let Some(best) = largest_image_in_dir(candidate) {
            return Some(best);
        }
    }
    None
}

fn largest_image_in_dir(dir: &Path) -> Option<PathBuf> {
    let entries = fs::read_to_string(dir).err();
    let _ = entries;
    let read_dir = fs::read_dir(dir).ok()?;
    let mut best: Option<(u64, PathBuf)> = None;

    for entry in read_dir.flatten() {
        let path = entry.path();
        if !path.is_file() || !is_supported_image(&path) {
            continue;
        }
        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        match &best {
            Some((best_size, _)) if *best_size >= size => {}
            _ => best = Some((size, path)),
        }
    }

    best.map(|(_, path)| path)
}

fn is_supported_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| IMAGE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

fn is_video(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| VIDEO_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

/// Find the still image that stands in for a video wallpaper: a sibling with the
/// video's stem (`clip.mp4` -> `clip.png`) wins, otherwise the largest image in
/// the same directory. `None` means the video has no preview, so the accent has
/// no frame to sample and must be left alone.
fn video_preview_image(video: &Path) -> Option<PathBuf> {
    let dir = video.parent()?;
    if let Some(stem) = video.file_stem().and_then(|s| s.to_str()) {
        if let Some(preview) = sibling_preview(dir, stem) {
            return Some(preview);
        }
    }
    largest_image_in_dir(dir)
}

fn sibling_preview(dir: &Path, stem: &str) -> Option<PathBuf> {
    let entries: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .collect();

    PREVIEW_IMAGE_EXTENSIONS.iter().find_map(|ext| {
        entries
            .iter()
            .find(|candidate| {
                candidate.is_file()
                    && candidate
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
                    && candidate
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .is_some_and(|s| s.eq_ignore_ascii_case(stem))
            })
            .cloned()
    })
}

/// Compute the visible region of a source image in normalized `0..1` UV
/// coordinates for cover-fit framing, mirroring `venu-src/src/gui/wallpaper.rs`.
pub fn crop_uv(
    src_w: f32,
    src_h: f32,
    dst_w: f32,
    dst_h: f32,
    focus_x: f32,
    focus_y: f32,
    zoom: f32,
) -> Rect {
    if src_w <= 0.0 || src_h <= 0.0 || dst_w <= 0.0 || dst_h <= 0.0 {
        return Rect::new(0.0, 0.0, 1.0, 1.0);
    }

    let zoom = zoom.max(1.0);
    let scale = (dst_w / src_w).max(dst_h / src_h) * zoom;
    let fw = (dst_w / (scale * src_w)).clamp(0.0, 1.0);
    let fh = (dst_h / (scale * src_h)).clamp(0.0, 1.0);

    let u0 = focus_x.clamp(0.0, 1.0) * (1.0 - fw);
    let v0 = focus_y.clamp(0.0, 1.0) * (1.0 - fh);

    Rect::new(u0, v0, u0 + fw, v0 + fh)
}

/// Decode and downscale a wallpaper image for preview/upload, capping the
/// longest edge at `max_dim` pixels (matching Venu's 1024px preview cap).
pub fn load_wallpaper_preview(path: &Path, max_dim: u32) -> Result<ImageData, String> {
    let img = image::open(path)
        .map_err(|e| format!("failed to open wallpaper {}: {e}", path.display()))?;
    let (w, h) = img.dimensions();
    let max_dim = max_dim.max(1);
    let resized = if w > max_dim || h > max_dim {
        img.resize(max_dim, max_dim, FilterType::Triangle)
    } else {
        img
    };
    let rgba = resized.to_rgba8();
    let (rw, rh) = rgba.dimensions();
    Ok(ImageData {
        width: rw,
        height: rh,
        rgba: rgba.into_raw(),
    })
}

/// Extract a vibrant dominant accent color from an image file.
pub fn extract_accent_from_path(path: &Path) -> Result<Rgba, String> {
    let img = image::open(path)
        .map_err(|e| format!("failed to open wallpaper {}: {e}", path.display()))?;
    Ok(extract_accent_color(&img))
}

/// Extract a dominant, visually balanced accent color (`[r, g, b, 1.0]`) from
/// `img` by downsampling and weighting saturated mid-luminance hue buckets.
pub fn extract_accent_color(img: &DynamicImage) -> Rgba {
    let thumb = img.resize_exact(64, 64, FilterType::Triangle).to_rgba8();
    const HUE_BUCKETS: usize = 24;

    let mut weights = [0.0_f64; HUE_BUCKETS];
    let mut sum_r = [0.0_f64; HUE_BUCKETS];
    let mut sum_g = [0.0_f64; HUE_BUCKETS];
    let mut sum_b = [0.0_f64; HUE_BUCKETS];

    for pixel in thumb.pixels() {
        let [r8, g8, b8, a8] = pixel.0;
        if a8 < 32 {
            continue;
        }
        let r = r8 as f64 / 255.0;
        let g = g8 as f64 / 255.0;
        let b = b8 as f64 / 255.0;

        let (hue, sat, val) = rgb_to_hsv(r, g, b);
        if sat < 0.15 || val < 0.14 || val > 0.96 {
            continue;
        }

        // Favor vibrant colors without letting near-neon highlights dominate.
        let lum_score = 1.0 - (val - 0.62).abs() * 0.8;
        let weight = (sat * sat) * lum_score.max(0.2);

        let bucket = ((hue / 360.0) * HUE_BUCKETS as f64).floor() as usize % HUE_BUCKETS;
        weights[bucket] += weight;
        sum_r[bucket] += r * weight;
        sum_g[bucket] += g * weight;
        sum_b[bucket] += b * weight;
    }

    let best = weights
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .filter(|(_, w)| **w > 0.0);

    match best {
        Some((idx, w)) => {
            let r = (sum_r[idx] / w).clamp(0.0, 1.0) as f32;
            let g = (sum_g[idx] / w).clamp(0.0, 1.0) as f32;
            let b = (sum_b[idx] / w).clamp(0.0, 1.0) as f32;
            [r, g, b, 1.0]
        }
        None => DEFAULT_ACCENT,
    }
}

fn rgb_to_hsv(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;

    let hue = if delta <= 1e-6 {
        0.0
    } else if (max - r).abs() <= 1e-6 {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max - g).abs() <= 1e-6 {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };

    let sat = if max <= 1e-6 { 0.0 } else { delta / max };
    (hue, sat, max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba as ImgRgba, RgbaImage};

    #[test]
    fn parses_plasma_appletsrc_image_entry() {
        let sample = r#"
[Containments][1]
formfactor=0
immutability=1

[Containments][1][Wallpaper][org.kde.image][General]
Image=file:///usr/share/wallpapers/Next/contents/images/1920x1080.png
SlidePaths=/usr/share/wallpapers/
"#;
        let parsed = parse_plasma_wallpaper_rc(sample);
        assert_eq!(
            parsed.as_deref(),
            Some("file:///usr/share/wallpapers/Next/contents/images/1920x1080.png")
        );
    }

    #[test]
    fn accepts_third_party_slideshow_paths() {
        // A slideshow plugin stores no Image=; the first SlidePaths entry is the
        // frame Plasma shows initially.
        let sample = r#"
[Containments][1]
plugin=org.kde.plasma.folder
wallpaperplugin=com.github.example.slideshow

[Containments][1][Wallpaper][com.github.example.slideshow][General]
SlidePaths=/usr/share/wallpapers/MyPack/,/home/efe/other/

[Containments][1][Wallpaper][org.kde.image][General]
Image=file:///usr/share/wallpapers/Stale.png
"#;
        assert_eq!(
            parse_plasma_wallpaper_rc(sample).as_deref(),
            Some("/usr/share/wallpapers/MyPack/")
        );
    }

    #[test]
    fn accepts_dynamic_plugin_model_and_video_fallbacks() {
        // Librepixel-style plugins write a comma separated `model=` list, which
        // is what this machine's desktop actually uses (P-23).
        let dynamic = r#"
[Containments][1]
plugin=org.kde.plasma.folder
wallpaperplugin=Librepixel.Wallpaper.Dinamic

[Containments][1][Wallpaper][Librepixel.Wallpaper.Dinamic][General]
model=/home/efe/.local/share/plasma/wallpapers/BigSur/1.jpg,/home/efe/.local/share/plasma/wallpapers/BigSur/2.jpg
"#;
        assert_eq!(
            parse_plasma_wallpaper_rc(dynamic).as_deref(),
            Some("/home/efe/.local/share/plasma/wallpapers/BigSur/1.jpg")
        );

        let video = r#"
[Containments][1]
plugin=org.kde.plasma.folder
wallpaperplugin=com.github.example.video

[Containments][1][Wallpaper][com.github.example.video][General]
LastVideo=file:///home/efe/wallpapers/clip.mp4
"#;
        assert_eq!(
            parse_plasma_wallpaper_rc(video).as_deref(),
            Some("file:///home/efe/wallpapers/clip.mp4")
        );
    }

    #[test]
    fn skips_panel_containment_even_with_an_image() {
        // The desktop runs a dynamic wallpaper; the panel still carries
        // `wallpaperplugin=org.kde.image` with an Image=. Borrowing the panel
        // background for the accent is the bug P-23 describes.
        let sample = r#"
[Containments][1]
plugin=org.kde.plasma.folder
wallpaperplugin=Librepixel.Wallpaper.Dinamic

[Containments][1][Wallpaper][Librepixel.Wallpaper.Dinamic][General]
model=/home/efe/wallpapers/BigSur/1.jpg

[Containments][2]
plugin=org.kde.panel
wallpaperplugin=org.kde.image

[Containments][2][Wallpaper][org.kde.image][General]
Image=file:///usr/share/wallpapers/Panel.png

[Containments][70]
plugin=org.kde.panel
wallpaperplugin=org.kde.image

[Containments][70][Wallpaper][org.kde.image][General]
Image=file:///usr/share/wallpapers/Panel2.png
"#;
        assert_eq!(
            parse_plasma_wallpaper_rc(sample).as_deref(),
            Some("/home/efe/wallpapers/BigSur/1.jpg")
        );
    }

    #[test]
    fn ignores_panel_only_files() {
        let sample = r#"
[Containments][2]
plugin=org.kde.panel
wallpaperplugin=org.kde.image

[Containments][2][Wallpaper][org.kde.image][General]
Image=file:///usr/share/wallpapers/Panel.png
"#;
        assert_eq!(parse_plasma_wallpaper_rc(sample), None);
    }

    #[test]
    fn ignores_containments_without_wallpaper_data() {
        // Applets and ConfigDialog groups mention `plugin=` too, but they have no
        // wallpaper section, so they must not shadow a real desktop containment.
        let sample = r#"
[Containments][1][Applets][75]
plugin=com.github.prayag2.modernclock

[Containments][2]
plugin=org.kde.plasma.folder
wallpaperplugin=org.kde.image

[Containments][2][Wallpaper][org.kde.image][General]
Image=file:///usr/share/wallpapers/Next.png
"#;
        assert_eq!(
            parse_plasma_wallpaper_rc(sample).as_deref(),
            Some("file:///usr/share/wallpapers/Next.png")
        );
    }

    #[test]
    fn resolves_file_url_and_wallpaper_pack_directory() {
        let root = std::env::temp_dir().join(format!("venu-wp-test-{}", std::process::id()));
        let images_dir = root.join("contents").join("images");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&images_dir).expect("create pack dir");

        let small = images_dir.join("800x600.png");
        let large = images_dir.join("1920x1080.png");
        fs::write(&small, vec![0u8; 32]).expect("write small");
        fs::write(&large, vec![0u8; 128]).expect("write large");

        let pack_url = format!("file://{}", root.display());
        assert_eq!(resolve_wallpaper_path(&pack_url), Some(large.clone()));

        let file_url = format!("file://{}", small.display());
        assert_eq!(resolve_wallpaper_path(&file_url), Some(small));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resolves_video_wallpaper_to_matching_stem_preview() {
        let root = std::env::temp_dir().join(format!("venu-wp-video-stem-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create video dir");

        let video = root.join("clip.mp4");
        let preview = root.join("clip.png");
        let unrelated = root.join("other.jpg");
        fs::write(&video, vec![0u8; 64]).expect("write video");
        fs::write(&preview, vec![0u8; 128]).expect("write preview");
        fs::write(&unrelated, vec![0u8; 512]).expect("write unrelated");

        // The stem match wins even though the unrelated image is larger.
        let url = format!("file://{}", video.display());
        assert_eq!(resolve_wallpaper_path(&url), Some(preview.clone()));
        assert_eq!(
            resolve_wallpaper_path(&video.display().to_string()),
            Some(preview)
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resolves_video_wallpaper_to_largest_directory_image_without_stem_match() {
        let root = std::env::temp_dir().join(format!("venu-wp-video-dir-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create video dir");

        let video = root.join("clip.webm");
        let small = root.join("thumbnail.png");
        let large = root.join("frame.webp");
        fs::write(&video, vec![0u8; 64]).expect("write video");
        fs::write(&small, vec![0u8; 32]).expect("write small");
        fs::write(&large, vec![0u8; 256]).expect("write large");

        assert_eq!(
            resolve_wallpaper_path(&video.display().to_string()),
            Some(large)
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn video_wallpaper_without_any_preview_resolves_to_none() {
        let root = std::env::temp_dir().join(format!("venu-wp-video-none-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create video dir");

        let video = root.join("clip.MOV");
        fs::write(&video, vec![0u8; 64]).expect("write video");
        // A non-image sibling must not stand in for a preview.
        fs::write(root.join("notes.txt"), b"hi").expect("write notes");

        let url = format!("file://{}", video.display());
        assert_eq!(resolve_wallpaper_path(&url), None);
        assert_eq!(resolve_wallpaper_path(&video.display().to_string()), None);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn video_preview_lookup_is_case_insensitive() {
        let root = std::env::temp_dir().join(format!("venu-wp-video-case-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create video dir");

        let video = root.join("Clip.MKV");
        let preview = root.join("clip.PNG");
        fs::write(&video, vec![0u8; 64]).expect("write video");
        fs::write(&preview, vec![0u8; 128]).expect("write preview");

        assert_eq!(
            resolve_wallpaper_path(&video.display().to_string()),
            Some(preview)
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn last_video_entry_never_resolves_to_the_video_file() {
        let root = std::env::temp_dir().join(format!("venu-wp-lastvideo-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create video dir");

        let video = root.join("clip.mp4");
        let preview = root.join("clip.jpg");
        fs::write(&video, vec![0u8; 64]).expect("write video");
        fs::write(&preview, vec![0u8; 128]).expect("write preview");

        let sample = format!(
            r#"
[Containments][1]
plugin=org.kde.plasma.folder
wallpaperplugin=com.github.example.video

[Containments][1][Wallpaper][com.github.example.video][General]
LastVideo=file://{}
"#,
            video.display()
        );

        // Parsing still reports what Plasma stored ...
        let raw = parse_plasma_wallpaper_rc(&sample).expect("parse LastVideo");
        assert!(raw.ends_with("clip.mp4"));
        // ... but resolution hands back the preview, never the container.
        assert_eq!(resolve_wallpaper_path(&raw), Some(preview));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn extracts_accent_from_synthetic_gradient_image() {
        let mut img = RgbaImage::new(64, 64);
        for y in 0..64 {
            for x in 0..64 {
                // Warm orange-amber gradient across the frame.
                let r = 235;
                let g = (110 + (x * 40 / 64)) as u8;
                let b = (30 + (y * 20 / 64)) as u8;
                img.put_pixel(x, y, ImgRgba([r, g, b, 255]));
            }
        }
        let accent = extract_accent_color(&DynamicImage::ImageRgba8(img));
        assert!(accent[0] > 0.85, "expected strong red channel: {accent:?}");
        assert!(
            accent[1] > 0.40 && accent[1] < 0.70,
            "expected mid green channel: {accent:?}"
        );
        assert!(accent[2] < 0.25, "expected low blue channel: {accent:?}");
        assert_eq!(accent[3], 1.0);
    }

    #[test]
    fn crop_uv_centers_overflow_with_half_focus() {
        // 16:9 image cropped into a 2:1 panel -> width fits (1.0), height crops.
        let uv = crop_uv(1600.0, 900.0, 400.0, 200.0, 0.5, 0.5, 1.0);
        assert!((uv.left - 0.0).abs() < 1e-4);
        assert!((uv.right - 1.0).abs() < 1e-4);
        assert!(uv.top > 0.0 && uv.bottom < 1.0);
        assert!(((uv.top + uv.bottom) - 1.0).abs() < 1e-4);
    }
}
