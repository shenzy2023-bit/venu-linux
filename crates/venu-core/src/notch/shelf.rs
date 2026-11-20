//! The Shelf: files, folders, apps and scripts pinned to the notch, plus the
//! newest few files of one folder (Screenshots, Downloads…).
//!
//! Venu stores paths only. Nothing is copied, moved or indexed: opening an
//! item hands its path to Windows exactly as a double-click in Explorer
//! would.
//!
//! Everything that touches the disk or the shell runs on one background
//! thread: listing the folder, checking pinned paths still exist, and asking
//! the shell for icons and thumbnails, any of which can stall on a slow or
//! network drive. The painter only ever reads the finished snapshot. The
//! folder is re-listed when Windows reports a change in it
//! (`FindFirstChangeNotificationW`), not on a timer, and the thread only
//! exists while the Shelf is in the deck.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use parking_lot::{Mutex, RwLock};

use crate::config::ShelfConfig;

/// How long the worker waits on a folder change before checking for new
/// instructions. Only the wait's timeout; nothing is re-read on it.
const WAIT_SLICE: Duration = Duration::from_millis(400);

/// Platform-specific hooks for the Shelf (folder watching, icon extraction,
/// opening/revealing files).
pub trait ShelfBackend: Send + Sync + 'static {
    fn open_watch(&self, folder: &str) -> Box<dyn FolderWatcher>;
    fn extract_icon(&self, path: &str) -> Option<Icon>;
    fn open(&self, path: &str);
    fn reveal(&self, path: &str);
}

pub trait FolderWatcher: Send {
    fn is_active(&self) -> bool;
    fn changed(&mut self, timeout: Duration) -> bool;
}

struct NoopWatcher;
impl FolderWatcher for NoopWatcher {
    fn is_active(&self) -> bool {
        false
    }
    fn changed(&mut self, _timeout: Duration) -> bool {
        false
    }
}

static BACKEND: OnceLock<Arc<dyn ShelfBackend>> = OnceLock::new();

pub fn set_backend(backend: Arc<dyn ShelfBackend>) {
    let _ = BACKEND.set(backend);
}

/// One tile on the shelf.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShelfEntry {
    pub path: String,
    /// What the tile says: the file name, minus `.lnk`/`.exe`/`.url`.
    pub name: String,
    pub pinned: bool,
    /// Pinned paths that were moved or deleted stay on the shelf, greyed,
    /// until the user removes them.
    pub exists: bool,
}

/// An icon or thumbnail, premultiplied BGRA, top-down.
pub struct Icon {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// What the painter reads.
#[derive(Default)]
pub struct Snapshot {
    pub pinned: Vec<ShelfEntry>,
    pub recent: Vec<ShelfEntry>,
    /// The peeked folder's own name, for the row heading.
    pub folder_name: String,
    pub icons: HashMap<String, Arc<Icon>>,
}

enum Command {
    Configure(ShelfConfig),
    Refresh,
    Stop,
}

struct Worker {
    tx: Sender<Command>,
    config: ShelfConfig,
    visible: bool,
}

static SNAPSHOT: OnceLock<RwLock<Snapshot>> = OnceLock::new();
static REVISION: AtomicU64 = AtomicU64::new(0);
static WORKER: Mutex<Option<Worker>> = Mutex::new(None);

fn snapshot_cell() -> &'static RwLock<Snapshot> {
    SNAPSHOT.get_or_init(|| RwLock::new(Snapshot::default()))
}

/// Read the current shelf.
pub fn snapshot() -> parking_lot::RwLockReadGuard<'static, Snapshot> {
    snapshot_cell().read()
}

/// Bumped whenever the snapshot changes, for the notch's frame key.
pub fn revision() -> u64 {
    REVISION.load(Ordering::Acquire)
}

/// Keep the worker in step with the settings. Called every tick; costs a
/// comparison unless something changed. `in_deck` starts or stops the
/// worker; `visible` re-checks pinned paths each time the page comes into
/// view.
pub fn sync(cfg: &ShelfConfig, in_deck: bool, visible: bool) {
    let mut worker = WORKER.lock();
    if !in_deck {
        if let Some(w) = worker.take() {
            let _ = w.tx.send(Command::Stop);
        }
        return;
    }

    match worker.as_mut() {
        None => {
            let (tx, rx) = mpsc::channel();
            let spawned = std::thread::Builder::new()
                .name("Venu shelf".to_owned())
                .spawn(move || run(rx))
                .is_ok();
            if !spawned {
                eprintln!("[shelf] could not start the shelf thread");
                return;
            }
            let _ = tx.send(Command::Configure(cfg.clone()));
            *worker = Some(Worker {
                tx,
                config: cfg.clone(),
                visible,
            });
        }
        Some(w) => {
            if w.config != *cfg {
                w.config = cfg.clone();
                let _ = w.tx.send(Command::Configure(cfg.clone()));
            } else if visible && !w.visible {
                let _ = w.tx.send(Command::Refresh);
            }
            w.visible = visible;
        }
    }
}

/// The tile's caption.
pub fn display_name(path: &str) -> String {
    let trimmed = path.trim_end_matches(['\\', '/']);
    let is_bare_drive = trimmed.len() == 2
        && trimmed.as_bytes()[0].is_ascii_alphabetic()
        && trimmed.as_bytes()[1] == b':';
    let file = if trimmed.is_empty() || is_bare_drive {
        // A bare root ("/" or "C:\") has no file name.
        return path.to_owned();
    } else {
        trimmed.rsplit(['\\', '/']).next().unwrap_or(path)
    };
    for ext in [".lnk", ".exe", ".url"] {
        if file.len() > ext.len() && file.to_ascii_lowercase().ends_with(ext) {
            return file[..file.len() - ext.len()].to_owned();
        }
    }
    file.to_owned()
}

fn run(rx: Receiver<Command>) {
    let backend = BACKEND.get().cloned();
    let mut config = ShelfConfig::default();
    let mut watch: Box<dyn FolderWatcher> = Box::new(NoopWatcher);
    let mut icons: HashMap<String, Arc<Icon>> = HashMap::new();
    let mut dirty = true;

    loop {
        // Block on instructions, or on the folder, whichever comes first.
        let command = if watch.is_active() {
            if watch.changed(WAIT_SLICE) {
                dirty = true;
            }
            match rx.try_recv() {
                Ok(command) => Some(command),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
        } else if dirty {
            None
        } else {
            match rx.recv_timeout(Duration::from_secs(3600)) {
                Ok(command) => Some(command),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        };

        match command {
            Some(Command::Stop) => break,
            Some(Command::Configure(next)) => {
                if next.folder != config.folder {
                    watch = backend.as_ref().map_or_else(
                        || Box::new(NoopWatcher) as Box<dyn FolderWatcher>,
                        |b| b.open_watch(&next.folder),
                    );
                }
                config = next;
                dirty = true;
            }
            Some(Command::Refresh) => dirty = true,
            None => {}
        }

        if !dirty {
            continue;
        }
        dirty = false;

        let pinned: Vec<ShelfEntry> = config
            .items
            .iter()
            .map(|path| ShelfEntry {
                path: path.clone(),
                name: display_name(path),
                pinned: true,
                exists: Path::new(path).exists(),
            })
            .collect();
        let recent = newest_files(&config.folder, config.folder_count as usize);
        let folder_name = if config.folder.trim().is_empty() {
            String::new()
        } else {
            display_name(&config.folder)
        };

        // Icons for whatever is on the shelf now; drop the rest.
        let wanted: Vec<&ShelfEntry> = pinned.iter().chain(recent.iter()).collect();
        icons.retain(|path, _| wanted.iter().any(|e| &e.path == path));
        if let Some(b) = backend.as_ref() {
            for entry in wanted.iter().filter(|e| e.exists) {
                if !icons.contains_key(&entry.path) {
                    if let Some(icon) = b.extract_icon(&entry.path) {
                        icons.insert(entry.path.clone(), Arc::new(icon));
                    }
                }
            }
        }

        {
            let mut snap = snapshot_cell().write();
            snap.pinned = pinned;
            snap.recent = recent;
            snap.folder_name = folder_name;
            snap.icons = icons.clone();
        }
        REVISION.fetch_add(1, Ordering::AcqRel);
    }

    drop(watch);
    *snapshot_cell().write() = Snapshot::default();
    REVISION.fetch_add(1, Ordering::AcqRel);
}

/// The newest `count` files directly in `folder`, newest first. Hidden and
/// system files (desktop.ini and friends) are skipped.
fn newest_files(folder: &str, count: usize) -> Vec<ShelfEntry> {
    if folder.trim().is_empty() || count == 0 {
        return Vec::new();
    }
    let Ok(dir) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut files: Vec<(SystemTime, String)> = dir
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            if !meta.is_file() || hidden(&entry.file_name(), &meta) {
                return None;
            }
            let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            Some((modified, entry.path().to_string_lossy().into_owned()))
        })
        .collect();
    files.sort_by_key(|a| std::cmp::Reverse(a.0));
    files
        .into_iter()
        .take(count)
        .map(|(_, path)| ShelfEntry {
            name: display_name(&path),
            path,
            pinned: false,
            exists: true,
        })
        .collect()
}

#[cfg(target_os = "windows")]
fn hidden(_name: &std::ffi::OsStr, meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const HIDDEN: u32 = 0x2;
    const SYSTEM: u32 = 0x4;
    meta.file_attributes() & (HIDDEN | SYSTEM) != 0
}

#[cfg(not(target_os = "windows"))]
fn hidden(name: &std::ffi::OsStr, _meta: &std::fs::Metadata) -> bool {
    name.to_string_lossy().starts_with('.')
}

/// Shell bitmaps arrive either with no alpha at all (photo thumbnails) or
/// with straight alpha (icons). Direct2D wants premultiplied.
pub fn normalise_alpha(bgra: &mut [u8]) {
    if bgra.as_chunks::<4>().0.iter().all(|px| px[3] == 0) {
        for px in bgra.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        return;
    }
    let straight = bgra
        .as_chunks::<4>()
        .0
        .iter()
        .any(|px| px[0] > px[3] || px[1] > px[3] || px[2] > px[3]);
    if straight {
        for px in bgra.as_chunks_mut::<4>().0 {
            let a = px[3] as u32;
            for c in &mut px[..3] {
                *c = ((*c as u32 * a + 127) / 255) as u8;
            }
        }
    }
}

/// Open a path the way a double-click in the file manager would.
pub fn open(path: &str) {
    if let Some(backend) = BACKEND.get() {
        backend.open(path);
    }
}

/// Show a path selected in its folder.
pub fn reveal(path: &str) {
    if let Some(backend) = BACKEND.get() {
        backend.reveal(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_drop_shortcut_and_program_extensions_only() {
        assert_eq!(display_name(r"C:\Users\me\Desktop\Chrome.lnk"), "Chrome");
        assert_eq!(display_name(r"C:\tools\build.exe"), "build");
        assert_eq!(display_name(r"C:\tools\deploy.bat"), "deploy.bat");
        assert_eq!(
            display_name(r"C:\Users\me\Pictures\Screenshots\"),
            "Screenshots"
        );
        assert_eq!(display_name(r"D:\"), r"D:\");
    }

    #[test]
    fn opaque_thumbnails_get_alpha_and_icons_get_premultiplied() {
        let mut photo = vec![10, 20, 30, 0, 40, 50, 60, 0];
        normalise_alpha(&mut photo);
        assert_eq!(photo, vec![10, 20, 30, 255, 40, 50, 60, 255]);

        let mut icon = vec![200, 100, 50, 128];
        normalise_alpha(&mut icon);
        assert_eq!(icon, vec![100, 50, 25, 128]);

        let mut already = vec![50, 40, 30, 128];
        normalise_alpha(&mut already);
        assert_eq!(already, vec![50, 40, 30, 128]);
    }
}
