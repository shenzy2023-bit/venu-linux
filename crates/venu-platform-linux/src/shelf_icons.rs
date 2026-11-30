//! Shelf icons: real bitmaps for the files, folders and apps pinned to the notch.
//!
//! The Windows backend asks the shell for a tile's icon or thumbnail; Wayland has
//! no such service, so the Linux backend does the lookup itself. Two sources
//! exist and both are filesystem work:
//!
//! * an image file is decoded and downscaled, and
//! * a `.desktop` launcher names its icon (`Icon=`), either as an absolute path
//!   or as a theme icon name that has to be resolved through the XDG icon
//!   directories.
//!
//! Everything here is called from the shelf worker thread (see
//! [`venu_core::notch::shelf`]), which caches the result, so file I/O and a full
//! image decode are acceptable. Nothing panics: a missing, unreadable or corrupt
//! file simply returns `None`, which leaves the painter's vector glyph fallback
//! in place.
//!
//! Icons come out as premultiplied BGRA, top-down, longest side at most
//! [`MAX_ICON_SIDE`] pixels, which is what [`venu_core::notch::shelf::Icon`]
//! promises the renderer.

use std::path::{Path, PathBuf};

use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView};
use venu_core::notch::shelf::Icon;

/// Longest side of a shelf icon, in pixels. Four times the 32 px tile slot, so
/// HiDPI compositing still has real pixels to sample, and small enough that the
/// decode stays cheap. Icon themes use the same number as the "sharp enough"
/// threshold: the first size at or above it wins.
pub const MAX_ICON_SIDE: u32 = 64;

/// Extensions the `image` dependency is built with. Anything else stays a
/// vector glyph rather than a decode attempt that is guaranteed to fail.
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp"];

/// Extensions that are stripped from a `.desktop` `Icon=` value before it is
/// looked up as a theme icon name (`Icon=foo.png` means the theme's `foo`).
const ICON_NAME_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "svg", "svgz", "xpm"];

/// The hicolor pixel sizes every freedesktop icon theme ships, smallest first.
const HICOLOR_SIZES: [u32; 10] = [16, 22, 24, 32, 48, 64, 96, 128, 256, 512];

/// Icon for `path`, or `None` when it has no bitmap Venu can read.
pub fn extract_icon(path: &str) -> Option<Icon> {
    let path = Path::new(path.trim());
    // Directories keep the vector fallback: a folder's preview thumbnail would
    // need a shell service Wayland does not provide.
    if !path.is_file() {
        return None;
    }
    match extension(path).as_deref() {
        Some("desktop") => desktop_icon(path),
        Some(ext) if IMAGE_EXTENSIONS.contains(&ext) => load_icon_file(path),
        _ => None,
    }
}

/// The icon a `.desktop` launcher names, resolved and decoded.
fn desktop_icon(path: &Path) -> Option<Icon> {
    let contents = std::fs::read_to_string(path).ok()?;
    let icon = parse_desktop_icon(&contents)?;
    let direct = Path::new(&icon);
    if direct.is_absolute() {
        return load_icon_file(direct);
    }
    let found = find_icon_in_roots(&icon, &data_roots())?;
    load_icon_file(&found)
}

/// The `Icon=` value of `[Desktop Entry]`, or `None` when the group has none.
///
/// Only the main group counts: `[Desktop Action …]` sub-groups carry their own
/// `Icon=` keys, and per-locale `Icon[xx]=` variants must not shadow the real
/// one, so the key has to match exactly.
pub fn parse_desktop_icon(contents: &str) -> Option<String> {
    let mut in_desktop_entry = false;
    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(group) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            in_desktop_entry = group.trim() == "Desktop Entry";
            continue;
        }
        if !in_desktop_entry {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "Icon" {
            continue;
        }
        let value = value.trim();
        if !value.is_empty() {
            return Some(value.to_owned());
        }
    }
    None
}

/// XDG data directories to search for icons, most specific first:
/// `$XDG_DATA_HOME` (default `~/.local/share`) and every `$XDG_DATA_DIRS` entry
/// (default `/usr/local/share:/usr/share`).
pub fn data_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();

    let home = std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| home.map(|home| home.join(".local").join("share")));
    if let Some(dir) = data_home {
        roots.push(dir);
    }

    let data_dirs = std::env::var_os("XDG_DATA_DIRS")
        .filter(|value| !value.is_empty())
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_owned());
    roots.extend(
        data_dirs
            .split(':')
            .filter(|entry| !entry.is_empty())
            .map(PathBuf::from),
    );

    // Duplicates would only repeat lookups; keep the first occurrence.
    let mut seen: Vec<PathBuf> = Vec::with_capacity(roots.len());
    roots.retain(|root| {
        if seen.contains(root) {
            return false;
        }
        seen.push(root.clone());
        true
    });
    roots
}

/// Resolve a `.desktop` icon name to a PNG under `roots`.
///
/// Candidates are `icons/hicolor/<N>x<N>/apps/<name>.png` for each standard
/// size, plus `icons/hicolor/scalable/apps/<name>.png` and `pixmaps/<name>.png`.
/// SVG is skipped throughout: the `image` crate cannot rasterise it, so a
/// scalable-only icon falls back to the painter's vector glyph.
///
/// The first size at or above [`MAX_ICON_SIDE`] wins (smallest such PNG, so the
/// decode stays cheap); failing that the largest smaller PNG, then the first
/// scalable/pixmaps candidate, whose true size is unknown.
pub fn find_icon_in_roots(name: &str, roots: &[PathBuf]) -> Option<PathBuf> {
    let mut at_least_cap: Option<(u32, PathBuf)> = None;
    let mut below_cap: Option<(u32, PathBuf)> = None;
    let mut unknown_size: Option<PathBuf> = None;

    for (size, path) in icon_candidates(name, roots) {
        if !path.is_file() {
            continue;
        }
        match size {
            Some(size) if size >= MAX_ICON_SIDE => {
                if at_least_cap.as_ref().is_none_or(|(best, _)| size < *best) {
                    at_least_cap = Some((size, path));
                }
            }
            Some(size) => {
                if below_cap.as_ref().is_none_or(|(best, _)| size > *best) {
                    below_cap = Some((size, path));
                }
            }
            None => {
                unknown_size.get_or_insert(path);
            }
        }
    }

    at_least_cap
        .map(|(_, path)| path)
        .or_else(|| below_cap.map(|(_, path)| path))
        .or(unknown_size)
}

/// Every path worth probing for `name`, in root/size order.
fn icon_candidates(name: &str, roots: &[PathBuf]) -> Vec<(Option<u32>, PathBuf)> {
    let stem = strip_icon_extension(name);
    if !is_plain_icon_name(stem) {
        return Vec::new();
    }
    let file = format!("{stem}.png");
    let mut out = Vec::with_capacity(roots.len() * (HICOLOR_SIZES.len() + 2));
    for root in roots {
        for size in HICOLOR_SIZES {
            out.push((
                Some(size),
                root.join("icons/hicolor")
                    .join(format!("{size}x{size}"))
                    .join("apps")
                    .join(&file),
            ));
        }
        // Third-party themes (Breeze, Papirus, Adwaita, …) lay their app icons
        // out as `<theme>/apps/<N>/<name>`, not `<N>x<N>`. They are probed
        // after hicolor so the shared theme wins, and only PNGs are useful
        // here (Breeze's SVG-only icons keep the vector fallback).
        for theme in theme_dirs(root) {
            for size in HICOLOR_SIZES {
                out.push((
                    Some(size),
                    theme.join("apps").join(size.to_string()).join(&file),
                ));
            }
        }
        // Scalable and pixmaps candidates carry no known pixel size.
        out.push((None, root.join("icons/hicolor/scalable/apps").join(&file)));
        out.push((None, root.join("pixmaps").join(&file)));
    }
    out
}

/// Icon theme directories under `<root>/icons`, excluding `hicolor` (probed
/// separately) and sorted so lookups are deterministic.
fn theme_dirs(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(root.join("icons")) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_dir()
                && path
                    .file_name()
                    .is_some_and(|name| name != "hicolor" && !name.is_empty())
        })
        .collect();
    dirs.sort();
    dirs
}

/// Drop a trailing image extension from an icon name.
///
/// Only image extensions are stripped: `org.kde.kate` is a name with dots in it,
/// not a file with a `.kate` extension.
fn strip_icon_extension(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((stem, ext))
            if !stem.is_empty()
                && ICON_NAME_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()) =>
        {
            stem
        }
        _ => name,
    }
}

/// A theme icon name has to stay a single path segment, so a hostile or broken
/// `Icon=` value cannot walk out of the icon root.
fn is_plain_icon_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.contains('\\')
        && !name.chars().any(char::is_control)
}

/// Decode an image file into a shelf icon.
///
/// The format is sniffed from the content as well as the extension: a
/// `Screenshot.png` that is really a JPEG (a rename away) still decodes.
pub fn load_icon_file(path: &Path) -> Option<Icon> {
    let reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    icon_from_image(reader.decode().ok()?)
}

/// Downscale (never upscale) to [`MAX_ICON_SIDE`] and convert to premultiplied
/// BGRA.
pub fn icon_from_image(image: DynamicImage) -> Option<Icon> {
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    let scaled = if width > MAX_ICON_SIDE || height > MAX_ICON_SIDE {
        // `resize` fits inside the box and keeps the aspect ratio.
        image.resize(MAX_ICON_SIDE, MAX_ICON_SIDE, FilterType::Triangle)
    } else {
        image
    };
    let rgba = scaled.to_rgba8();
    let (width, height) = rgba.dimensions();
    if width == 0 || height == 0 {
        return None;
    }

    let mut bgra = Vec::with_capacity(rgba.len());
    for pixel in rgba.as_raw().as_chunks::<4>().0 {
        bgra.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
    }
    premultiply_bgra(&mut bgra);

    Some(Icon {
        width,
        height,
        bgra,
    })
}

/// Premultiply straight-alpha BGRA in place, rounding to nearest.
///
/// The renderer takes premultiplied pixels and the decoders hand out straight
/// alpha, so a translucent icon corner would otherwise glow white.
pub fn premultiply_bgra(bgra: &mut [u8]) {
    for pixel in bgra.as_chunks_mut::<4>().0 {
        let alpha = pixel[3] as u32;
        if alpha == 255 {
            continue;
        }
        for channel in &mut pixel[..3] {
            *channel = ((*channel as u32 * alpha + 127) / 255) as u8;
        }
    }
}

/// Lower-cased extension of `path`, when it has one.
fn extension(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use image::Rgba;

    use super::*;

    /// A private scratch directory that cleans itself up. Tests run in parallel,
    /// so the name carries the pid and a per-process counter.
    struct TempTree(PathBuf);

    impl TempTree {
        fn new(label: &str) -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let unique = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "venu-shelf-icons-{}-{label}-{unique}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create scratch directory");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }

        /// Writes a solid-colour PNG (creating parents) and returns its path.
        fn write_png(&self, relative: &str, width: u32, height: u32, rgba: [u8; 4]) -> PathBuf {
            let path = self.0.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("create icon directories");
            }
            let mut image = image::RgbaImage::new(width, height);
            for pixel in image.pixels_mut() {
                *pixel = Rgba(rgba);
            }
            image.save(&path).expect("write png");
            path
        }

        fn write(&self, relative: &str, bytes: &[u8]) {
            let path = self.0.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("create parent directories");
            }
            std::fs::write(path, bytes).expect("write file");
        }
    }

    #[test]
    fn parses_the_desktop_entry_icon() {
        let sample = r#"
# A launcher, with a comment that mentions Icon=nonsense
[Desktop Entry]
Type=Application
Name=Kate
Icon=org.kde.kate
# Icon=commented-out
Exec=kate %U

[Desktop Action new]
Name=New Window
Icon=document-new
"#;
        assert_eq!(parse_desktop_icon(sample).as_deref(), Some("org.kde.kate"));
    }

    #[test]
    fn parses_an_absolute_icon_path() {
        let sample = "[Desktop Entry]\nIcon=/usr/share/pixmaps/venu.png\n";
        assert_eq!(
            parse_desktop_icon(sample).as_deref(),
            Some("/usr/share/pixmaps/venu.png")
        );
    }

    #[test]
    fn ignores_desktop_files_without_an_icon() {
        assert_eq!(parse_desktop_icon("[Desktop Entry]\nName=Nothing\n"), None);
        // An Icon= outside [Desktop Entry] belongs to some other group.
        assert_eq!(
            parse_desktop_icon("[Desktop Action x]\nIcon=whatever\n"),
            None
        );
        // A localized variant is not the icon name.
        assert_eq!(parse_desktop_icon("[Desktop Entry]\nIcon[tr]=x\n"), None);
        assert_eq!(parse_desktop_icon("[Desktop Entry]\nIcon=\n"), None);
        assert_eq!(parse_desktop_icon(""), None);
    }

    #[test]
    fn prefers_the_smallest_theme_png_at_or_above_the_cap() {
        let tree = TempTree::new("theme");
        let root = tree.path();
        tree.write_png("icons/hicolor/32x32/apps/app.png", 32, 32, [1, 2, 3, 255]);
        tree.write_png(
            "icons/hicolor/128x128/apps/app.png",
            128,
            128,
            [1, 2, 3, 255],
        );
        tree.write_png("icons/hicolor/64x64/apps/app.png", 64, 64, [1, 2, 3, 255]);

        let found = find_icon_in_roots("app", &[root.to_path_buf()]).expect("resolved icon");
        assert_eq!(found, root.join("icons/hicolor/64x64/apps/app.png"));
    }

    #[test]
    fn resolves_icons_from_third_party_themes_in_their_own_layout() {
        let tree = TempTree::new("third-party");
        let root = tree.path();
        tree.write_png("icons/Papirus/apps/64/app.png", 64, 64, [9, 8, 7, 255]);

        let found = find_icon_in_roots("app", &[root.to_path_buf()]).expect("resolved icon");
        assert_eq!(found, root.join("icons/Papirus/apps/64/app.png"));
    }

    #[test]
    fn falls_back_to_the_largest_smaller_png() {
        let tree = TempTree::new("small");
        let root = tree.path();
        tree.write_png("icons/hicolor/16x16/apps/app.png", 16, 16, [1, 2, 3, 255]);
        tree.write_png("icons/hicolor/48x48/apps/app.png", 48, 48, [1, 2, 3, 255]);

        let found = find_icon_in_roots("app", &[root.to_path_buf()]).expect("resolved icon");
        assert_eq!(found, root.join("icons/hicolor/48x48/apps/app.png"));
    }

    #[test]
    fn resolves_pixmaps_and_strips_a_png_suffix_from_the_name() {
        let tree = TempTree::new("pixmaps");
        let root = tree.path();
        tree.write_png("pixmaps/app.png", 48, 48, [1, 2, 3, 255]);

        let roots = [root.to_path_buf()];
        let found = find_icon_in_roots("app.png", &roots).expect("resolved icon");
        assert_eq!(found, root.join("pixmaps/app.png"));
    }

    #[test]
    fn skips_svg_and_rejects_names_that_escape_the_roots() {
        let tree = TempTree::new("svg");
        let root = tree.path();
        tree.write(
            "icons/hicolor/scalable/apps/app.svg",
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
        );

        let roots = [root.to_path_buf()];
        // No rasteriser is compiled in, so a scalable-only icon has no bitmap.
        assert_eq!(find_icon_in_roots("app", &roots), None);
        assert_eq!(find_icon_in_roots("../app", &roots), None);
        assert_eq!(find_icon_in_roots("/etc/passwd", &roots), None);
        assert_eq!(find_icon_in_roots("", &roots), None);
        assert_eq!(find_icon_in_roots("app", &[]), None);
    }

    #[test]
    fn searches_the_roots_in_order() {
        let first = TempTree::new("first");
        let second = TempTree::new("second");
        first.write_png("icons/hicolor/64x64/apps/app.png", 64, 64, [1, 2, 3, 255]);
        second.write_png("icons/hicolor/64x64/apps/app.png", 64, 64, [4, 5, 6, 255]);

        let found = find_icon_in_roots(
            "app",
            &[first.path().to_path_buf(), second.path().to_path_buf()],
        )
        .expect("resolved icon");
        assert_eq!(found, first.path().join("icons/hicolor/64x64/apps/app.png"));
    }

    #[test]
    fn decodes_png_into_premultiplied_bgra() {
        let tree = TempTree::new("decode");
        // 32x16 already fits inside the cap, so no resampling touches the colour.
        let path = tree.write_png("icon.png", 32, 16, [200, 100, 50, 128]);

        let icon = load_icon_file(&path).expect("decoded icon");
        assert_eq!((icon.width, icon.height), (32, 16));
        assert_eq!(icon.bgra.len(), 32 * 16 * 4);
        // Straight RGBA (200, 100, 50, 128) premultiplied: half the channels.
        assert_eq!(&icon.bgra[..4], &[25, 50, 100, 128]);
        assert!(icon.bgra.as_chunks::<4>().0.iter().all(|px| px[3] == 128));
    }

    #[test]
    fn keeps_opaque_pixels_untouched() {
        let tree = TempTree::new("opaque");
        let path = tree.write_png("icon.png", 8, 8, [10, 20, 30, 255]);

        let icon = load_icon_file(&path).expect("decoded icon");
        assert_eq!(&icon.bgra[..4], &[30, 20, 10, 255]);
    }

    #[test]
    fn downscales_large_images_preserving_aspect() {
        let tree = TempTree::new("resize");
        let wide = tree.write_png("wide.png", 200, 100, [10, 20, 30, 255]);
        let tall = tree.write_png("tall.png", 100, 200, [10, 20, 30, 255]);

        let wide = load_icon_file(&wide).expect("decoded wide icon");
        assert_eq!((wide.width, wide.height), (64, 32));
        assert_eq!(wide.bgra.len(), 64 * 32 * 4);

        let tall = load_icon_file(&tall).expect("decoded tall icon");
        assert_eq!((tall.width, tall.height), (32, 64));
    }

    #[test]
    fn corrupt_or_missing_files_return_none() {
        let tree = TempTree::new("corrupt");
        tree.write("broken.png", b"this is not a png");
        let broken = tree.path().join("broken.png");
        assert!(load_icon_file(&broken).is_none());
        assert!(extract_icon(&broken.to_string_lossy()).is_none());

        assert!(load_icon_file(&tree.path().join("absent.png")).is_none());
        assert!(extract_icon(&tree.path().join("absent.png").to_string_lossy()).is_none());
    }

    #[test]
    fn decodes_a_mislabelled_file_by_its_content() {
        let tree = TempTree::new("mislabelled");
        // A JPEG saved under a `.png` name: renaming a download must not turn
        // the tile back into a vector glyph.
        let jpeg = tree.path().join("actually-jpeg.jpg");
        let mut image = image::RgbImage::new(16, 16);
        for pixel in image.pixels_mut() {
            *pixel = image::Rgb([10, 20, 30]);
        }
        image.save(&jpeg).expect("write jpeg");
        let renamed = tree.path().join("renamed.png");
        std::fs::rename(&jpeg, &renamed).expect("rename to .png");

        let icon = load_icon_file(&renamed).expect("decoded icon");
        assert_eq!((icon.width, icon.height), (16, 16));
        // JPEG is lossy, so only the channel order and opacity are pinned here.
        let [b, g, r, a] = icon.bgra[..4] else {
            panic!("a BGRA icon pixel is four bytes");
        };
        assert_eq!(a, 255);
        for (channel, expected) in [(r, 10u8), (g, 20), (b, 30)] {
            assert!(
                channel.abs_diff(expected) <= 8,
                "channel {channel} is too far from {expected}"
            );
        }
    }

    #[test]
    fn directories_and_unknown_extensions_keep_the_vector_glyph() {
        let tree = TempTree::new("unsupported");
        // Same bytes as a valid PNG would start with, but the extension is the
        // point: only known extensions are worth a decode attempt.
        tree.write("note.txt", b"hello");

        assert!(extract_icon(&tree.path().join("note.txt").to_string_lossy()).is_none());
        assert!(extract_icon(&tree.path().to_string_lossy()).is_none());
        assert!(extract_icon("").is_none());
    }

    #[test]
    fn desktop_files_resolve_their_icon() {
        let tree = TempTree::new("launcher");
        let root = tree.path();
        tree.write_png(
            "icons/hicolor/64x64/apps/app.png",
            64,
            64,
            [10, 20, 30, 255],
        );
        tree.write(
            "app.desktop",
            b"[Desktop Entry]\nType=Application\nName=App\nIcon=app\n",
        );

        // The launcher uses the theme name, resolved against an explicit root.
        let contents = std::fs::read_to_string(root.join("app.desktop")).expect("read launcher");
        assert_eq!(parse_desktop_icon(&contents).as_deref(), Some("app"));
        let found = find_icon_in_roots("app", &[root.to_path_buf()]).expect("theme icon");
        assert!(load_icon_file(&found).is_some());

        // And an absolute Icon= path is used as-is.
        let direct = tree.write_png("direct.png", 16, 16, [10, 20, 30, 255]);
        tree.write(
            "direct.desktop",
            format!("[Desktop Entry]\nIcon={}\n", direct.to_string_lossy()).as_bytes(),
        );
        let icon = extract_icon(&root.join("direct.desktop").to_string_lossy()).expect("icon");
        assert_eq!((icon.width, icon.height), (16, 16));
    }

    #[test]
    fn premultiply_is_idempotent_for_opaque_pixels() {
        let mut pixels = vec![10, 20, 30, 255, 10, 20, 30, 0];
        premultiply_bgra(&mut pixels);
        assert_eq!(pixels, vec![10, 20, 30, 255, 0, 0, 0, 0]);

        let mut already = vec![50, 40, 30, 128];
        premultiply_bgra(&mut already);
        assert_eq!(already, vec![25, 20, 15, 128]);
    }
}
