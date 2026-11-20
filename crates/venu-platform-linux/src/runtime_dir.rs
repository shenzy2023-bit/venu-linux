//! Private XDG runtime / cache / `/tmp/venu-<uid>` directory resolution and permission checks.

use std::ffi::OsStr;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

extern "C" {
    fn geteuid() -> u32;
}

/// Returns the effective UID of the current process via POSIX `geteuid(2)`.
pub(crate) fn current_uid() -> u32 {
    // SAFETY: `geteuid(2)` is an infallible POSIX syscall wrapper with no pointer arguments.
    unsafe { geteuid() }
}

/// Resolves a runtime file path across XDG runtime, XDG cache, home cache, and
/// private `/tmp/venu-<uid>` fallback locations.
pub(crate) fn resolve_runtime_path(
    xdg_runtime_dir: Option<&OsStr>,
    xdg_cache_home: Option<&OsStr>,
    home: Option<&OsStr>,
    filename: &str,
    uid: u32,
) -> PathBuf {
    if let Some(dir) = xdg_runtime_dir.filter(|v| !v.is_empty()) {
        return PathBuf::from(dir).join(filename);
    }
    if let Some(dir) = xdg_cache_home.filter(|v| !v.is_empty()) {
        return PathBuf::from(dir).join("venu").join(filename);
    }
    if let Some(dir) = home.filter(|v| !v.is_empty()) {
        return PathBuf::from(dir)
            .join(".cache")
            .join("venu")
            .join(filename);
    }
    PathBuf::from(format!("/tmp/venu-{uid}")).join(filename)
}

fn is_private_venu_dir(dir: &Path) -> bool {
    dir.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n == "venu" || n.starts_with("venu-"))
}

/// Ensures the parent directory of `path` exists; for `venu` / `venu-*` directories,
/// refuses symlinks/non-dirs/foreign owners and enforces `0o700` permissions.
pub(crate) fn ensure_private_parent_dir(path: &Path) -> std::io::Result<()> {
    let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) else {
        return Ok(());
    };
    if is_private_venu_dir(parent) {
        if let Some(grandparent) = parent.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(grandparent)?;
        }
        match std::fs::DirBuilder::new().mode(0o700).create(parent) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                let meta = std::fs::symlink_metadata(parent)?;
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        format!(
                            "venu private directory {} must be a real directory",
                            parent.display()
                        ),
                    ));
                }
                if meta.uid() != current_uid() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        format!(
                            "venu private directory {} is not owned by current user",
                            parent.display()
                        ),
                    ));
                }
                std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))?;
            }
            Err(err) => return Err(err),
        }
    } else {
        std::fs::create_dir_all(parent)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn resolve_runtime_path_prefers_xdg_then_private_tmp_dir() {
        assert_eq!(
            resolve_runtime_path(
                Some(OsStr::new("/run/user/1000")),
                None,
                None,
                "a.sock",
                1000
            ),
            PathBuf::from("/run/user/1000/a.sock")
        );
        assert_eq!(
            resolve_runtime_path(None, Some(OsStr::new("/cache")), None, "a.sock", 7),
            PathBuf::from("/cache/venu/a.sock")
        );
        assert_eq!(
            resolve_runtime_path(None, None, Some(OsStr::new("/home/u")), "a.sock", 7),
            PathBuf::from("/home/u/.cache/venu/a.sock")
        );
        assert_eq!(
            resolve_runtime_path(None, None, None, "a.sock", 7),
            PathBuf::from("/tmp/venu-7/a.sock")
        );
    }

    #[test]
    fn ensure_private_parent_dir_rejects_symlink_and_tightens_permissions() {
        let base = std::env::temp_dir().join(format!("venu-rtdir-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        let real_target = base.join("target");
        std::fs::create_dir_all(&real_target).unwrap();
        let sym_dir = base.join("venu-999");
        symlink(&real_target, &sym_dir).unwrap();

        let err = ensure_private_parent_dir(&sym_dir.join("venu-control.sock")).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);

        let permissive = base.join("venu");
        std::fs::create_dir_all(&permissive).unwrap();
        std::fs::set_permissions(&permissive, std::fs::Permissions::from_mode(0o755)).unwrap();
        ensure_private_parent_dir(&permissive.join("venu-control.sock")).unwrap();
        let mode = std::fs::metadata(&permissive).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);

        let _ = std::fs::remove_dir_all(&base);
    }
}
