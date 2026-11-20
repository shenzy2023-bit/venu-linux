//! Native Linux file and folder picker dialogs via `rfd::FileDialog`
//! (xdg-desktop-portal on Wayland/KDE Plasma, GTK fallback).

use std::path::{Path, PathBuf};

use venu_core::platform::FileDialog;

/// Native file/folder dialog implementation for Linux.
#[derive(Debug, Default, Clone, Copy)]
pub struct LinuxFileDialog;

impl LinuxFileDialog {
    pub fn new() -> Self {
        Self
    }

    /// Pick an image file, optionally starting in `initial`'s directory.
    pub fn pick_image(&self, initial: Option<&Path>, title: &str) -> Option<PathBuf> {
        let mut dialog = rfd::FileDialog::new().set_title(title).add_filter(
            "Images",
            &[
                "png", "jpg", "jpeg", "jfif", "webp", "bmp", "gif", "tif", "tiff", "avif", "svg",
            ],
        );
        if let Some(dir) = initial.and_then(|p| if p.is_dir() { Some(p) } else { p.parent() }) {
            if !dir.as_os_str().is_empty() {
                dialog = dialog.set_directory(dir);
            }
        }
        dialog.pick_file()
    }

    /// Pick one or more files. Returns an empty `Vec` if cancelled.
    pub fn pick_files(&self, title: &str) -> Vec<PathBuf> {
        rfd::FileDialog::new()
            .set_title(title)
            .pick_files()
            .unwrap_or_default()
    }
}

fn normalize_extensions(extensions: &[&str]) -> Vec<String> {
    extensions
        .iter()
        .map(|ext| ext.trim().trim_start_matches('.').to_owned())
        .filter(|ext| !ext.is_empty())
        .collect()
}

impl FileDialog for LinuxFileDialog {
    fn pick_file(&self, title: &str, extensions: &[&str]) -> Option<PathBuf> {
        let mut dialog = rfd::FileDialog::new().set_title(title);
        let normalized = normalize_extensions(extensions);
        if !normalized.is_empty() {
            dialog = dialog.add_filter("Supported files", &normalized);
        }
        dialog.pick_file()
    }

    fn pick_folder(&self, title: &str) -> Option<PathBuf> {
        rfd::FileDialog::new().set_title(title).pick_folder()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constructs_without_panicking() {
        let _dialogs = LinuxFileDialog::new();
    }

    #[test]
    fn normalize_extensions_strips_leading_dots_and_blanks() {
        let exts = normalize_extensions(&[".png", "jpg", " .webp ", "", "."]);
        assert_eq!(exts, vec!["png", "jpg", "webp"]);
    }
}
