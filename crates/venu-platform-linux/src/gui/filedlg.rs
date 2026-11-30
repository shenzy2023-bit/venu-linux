//! Linux file/folder picker abstraction for the Settings UI.
//!
//! Uses `venu_core::platform::FileDialog` when a platform backend is provided,
//! and falls back to `kdialog` (native on KDE Plasma 6) or `zenity` via
//! `std::process::Command` so no extra GUI toolkit crate is required. Saving
//! and reading a settings file go through `rfd`, which talks to the desktop
//! portal on Wayland — the only way to ask for a path without a toolkit of
//! our own.

use std::path::{Path, PathBuf};
use std::process::Command;

use venu_core::platform::FileDialog;

const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "jfif", "bmp", "gif", "webp", "tif", "tiff", "ico", "avif", "heic",
    "heif", "svg",
];

/// Default Linux implementation of [`FileDialog`] backed by `kdialog` or `zenity`.
#[derive(Debug, Default, Clone, Copy)]
pub struct NativeFileDialog;

impl FileDialog for NativeFileDialog {
    fn pick_file(&self, title: &str, extensions: &[&str]) -> Option<PathBuf> {
        let mut cmd = Command::new("kdialog");
        cmd.arg("--getopenfilename").arg(default_start_dir(""));
        if !extensions.is_empty() {
            let filter = extensions
                .iter()
                .map(|ext| format!("*.{ext}"))
                .collect::<Vec<_>>()
                .join(" ");
            cmd.arg(format!("Images ({filter})"));
        }
        cmd.arg("--title").arg(title);
        if let Some(out) = run_stdout(cmd) {
            return Some(PathBuf::from(out));
        }

        let mut zenity = Command::new("zenity");
        zenity
            .arg("--file-selection")
            .arg(format!("--title={title}"));
        if !extensions.is_empty() {
            let filter = extensions
                .iter()
                .map(|ext| format!("*.{ext}"))
                .collect::<Vec<_>>()
                .join(" ");
            zenity.arg(format!("--file-filter=Images | {filter}"));
        }
        run_stdout(zenity).map(PathBuf::from)
    }

    fn pick_folder(&self, title: &str) -> Option<PathBuf> {
        let mut cmd = Command::new("kdialog");
        cmd.arg("--getexistingdirectory")
            .arg(default_start_dir(""))
            .arg("--title")
            .arg(title);
        if let Some(out) = run_stdout(cmd) {
            return Some(PathBuf::from(out));
        }

        let mut zenity = Command::new("zenity");
        zenity
            .arg("--file-selection")
            .arg("--directory")
            .arg(format!("--title={title}"));
        run_stdout(zenity).map(PathBuf::from)
    }
}

/// Ask the user for an image using a [`FileDialog`] trait object.
pub fn pick_image_with(dialog: &dyn FileDialog, _initial: &str, title: &str) -> Option<String> {
    dialog
        .pick_file(title, IMAGE_EXTENSIONS)
        .map(|p| p.to_string_lossy().into_owned())
}

/// Ask the user for a folder using a [`FileDialog`] trait object.
pub fn pick_folder_with(dialog: &dyn FileDialog, title: &str) -> Option<String> {
    dialog
        .pick_folder(title)
        .map(|p| p.to_string_lossy().into_owned())
}

/// Ask the user for an image. `title` names the dialog, so the flash picker
/// and the wallpaper picker can each say what they are for. Returns `None` if
/// they cancel.
pub fn pick_image(initial: &str, title: &str) -> Option<String> {
    let trimmed = initial.trim();
    if !trimmed.is_empty() {
        let start = default_start_dir(trimmed);
        let filter = IMAGE_EXTENSIONS
            .iter()
            .map(|ext| format!("*.{ext}"))
            .collect::<Vec<_>>()
            .join(" ");
        let mut cmd = Command::new("kdialog");
        cmd.arg("--getopenfilename")
            .arg(&start)
            .arg(format!("Images ({filter})"))
            .arg("--title")
            .arg(title);
        if let Some(out) = run_stdout(cmd) {
            return Some(out);
        }
    }
    pick_image_with(&NativeFileDialog, initial, title)
}

/// Ask for any number of files, apps, shortcuts or scripts. Returns the full
/// paths picked, or nothing if cancelled.
pub fn pick_files(title: &str) -> Vec<String> {
    let mut cmd = Command::new("kdialog");
    cmd.arg("--getopenfilename")
        .arg(default_start_dir(""))
        .arg("--multiple")
        .arg("--separate-output")
        .arg("--title")
        .arg(title);
    if let Some(out) = run_stdout(cmd) {
        return out
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect();
    }

    let mut zenity = Command::new("zenity");
    zenity
        .arg("--file-selection")
        .arg("--multiple")
        .arg("--separator=\n")
        .arg(format!("--title={title}"));
    if let Some(out) = run_stdout(zenity) {
        return out
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect();
    }

    Vec::new()
}

/// Ask for a folder. Returns `None` if cancelled.
pub fn pick_folder(title: &str) -> Option<String> {
    pick_folder_with(&NativeFileDialog, title)
}

/// The name offered first when exporting the settings, so two exports from
/// two machines do not both land as `config.json`.
pub const CONFIG_EXPORT_NAME: &str = "venu-config.json";

/// Ask where to write a JSON export. Starts in `directory` — the folder the
/// live settings file lives in — and offers [`CONFIG_EXPORT_NAME`]. Returns
/// `None` if cancelled.
pub fn pick_save_json(directory: &Path, title: &str) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new()
        .set_title(title)
        .add_filter("JSON", &["json"])
        .set_file_name(CONFIG_EXPORT_NAME);
    if directory.is_dir() {
        dialog = dialog.set_directory(directory);
    }
    dialog.save_file()
}

/// Ask for a JSON file to read back: a settings export. Returns `None` if
/// cancelled.
pub fn pick_json_file(title: &str) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title(title)
        .add_filter("JSON", &["json"])
        .pick_file()
}

fn default_start_dir(initial: &str) -> String {
    let trimmed = initial.trim();
    if !trimmed.is_empty() {
        let p = Path::new(trimmed);
        if p.is_dir() {
            return trimmed.to_owned();
        }
        if let Some(parent) = p.parent().filter(|parent| parent.is_dir()) {
            return parent.to_string_lossy().into_owned();
        }
    }
    std::env::var("HOME").unwrap_or_else(|_| "/".to_owned())
}

fn run_stdout(mut cmd: Command) -> Option<String> {
    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}
