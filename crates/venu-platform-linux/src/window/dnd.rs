//! Wayland drag-and-drop onto the notch.
//!
//! A file manager drags `text/uri-list`; dropping it on the notch pins the
//! paths to the Shelf and opens that slide. Upstream Windows accepts dropped
//! files through `WM_DROPFILES`; this is the Wayland equivalent.
//!
//! The drop payload is read on a short-lived thread because the pipe created
//! by `wl_data_offer.receive` is blocking; the UI thread only sees the parsed
//! paths on a later tick.

use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use smithay_client_toolkit::data_device_manager::{
    data_device::{DataDevice, DataDeviceHandler},
    data_offer::{DataOfferHandler, DragOffer},
    DataDeviceManagerState,
};
use venu_core::config::SlideKind;
use venu_core::dnd::{parse_uri_list, URI_LIST_MIME};
use wayland_client::globals::GlobalList;
use wayland_client::protocol::{
    wl_data_device::WlDataDevice, wl_data_device_manager::DndAction, wl_seat::WlSeat, wl_surface,
};
use wayland_client::{Connection, QueueHandle};

use super::LinuxAppLoop;

/// Largest drop payload accepted; a `text/uri-list` longer than this is not a
/// file drag.
const MAX_DROP_BYTES: usize = 256 * 1024;
/// How long the reader thread waits for the source to finish.
const DROP_READ_TIMEOUT: Duration = Duration::from_millis(750);

/// State that travels with a drag while it is over the notch.
#[derive(Default)]
pub(crate) struct DragDrop {
    manager: Option<DataDeviceManagerState>,
    pub(super) device: Option<DataDevice>,
    pub(super) offer: Option<DragOffer>,
    /// Channel from the reader thread back to the UI loop.
    pub(super) rx: Option<Receiver<Vec<PathBuf>>>,
    /// Serial used for `wl_data_offer.accept`; a counter is accepted by KWin
    /// and matches what other toolkit examples do.
    pub(super) serial: u32,
}

impl DragDrop {
    /// Bind `wl_data_device_manager`. A compositor without it simply has no
    /// drag-and-drop; the notch keeps working, the drop is ignored.
    pub(super) fn bind(&mut self, globals: &GlobalList, qh: &QueueHandle<LinuxAppLoop>) {
        match DataDeviceManagerState::bind(globals, qh) {
            Ok(manager) => self.manager = Some(manager),
            Err(err) => {
                eprintln!("[venu-dnd] wl_data_device_manager unavailable: {err}");
            }
        }
    }

    /// Create the seat's data device once the seat advertises a pointer.
    pub(super) fn attach(&mut self, seat: &WlSeat, qh: &QueueHandle<LinuxAppLoop>) {
        let Some(manager) = self.manager.as_ref() else {
            return;
        };
        self.device = Some(manager.get_data_device(qh, seat));
    }

    /// Poll the reader thread; returns parsed paths exactly once.
    pub(super) fn take_dropped(&mut self) -> Option<Vec<PathBuf>> {
        let rx = self.rx.as_ref()?;
        match rx.try_recv() {
            Ok(paths) => {
                self.rx = None;
                Some(paths)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.rx = None;
                None
            }
        }
    }
}

impl LinuxAppLoop {
    /// Pin paths dropped on the notch and open the Shelf.
    ///
    /// Returns whether anything was newly pinned. Missing paths are skipped:
    /// a URI list may name a file that moved between the drag and the drop.
    pub(super) fn apply_dropped_paths(&mut self, paths: &[PathBuf]) -> bool {
        let mut pinned_any = false;
        for path in paths {
            if !path.exists() {
                continue;
            }
            let Some(text) = path.to_str() else {
                continue;
            };
            if self.cfg.notch.shelf.pin(text) {
                pinned_any = true;
            }
        }
        if !pinned_any {
            return false;
        }
        self.state.open_onto(&[SlideKind::Shelf], &self.cfg);
        self.state.open_sticky();
        self.config_dirty = true;
        self.config_save_due = Some(Instant::now());
        self.request_redraw();
        true
    }
}

fn pick_uri_mime(offer: &DragOffer) -> Option<String> {
    offer.with_mime_types(|mime_types| {
        mime_types
            .iter()
            .find(|mime| mime.as_str() == URI_LIST_MIME)
            .cloned()
    })
}

fn spawn_reader(
    mut pipe: smithay_client_toolkit::data_device_manager::ReadPipe,
) -> Receiver<Vec<PathBuf>> {
    let (tx, rx) = mpsc::channel();
    let spawned = thread::Builder::new()
        .name("venu-dnd-read".to_owned())
        .spawn(move || {
            use std::os::fd::AsRawFd;
            // The pipe is blocking by default. Make it non-blocking so a
            // source that never closes cannot pin this thread forever; the
            // deadline below is then a real bound.
            let fd = pipe.as_raw_fd();
            // SAFETY: `fd` is owned by `pipe` and stays open for the call.
            unsafe {
                let flags = libc::fcntl(fd, libc::F_GETFL);
                if flags >= 0 {
                    libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
                }
            }

            // The source closes its end after writing the URI list, so the
            // usual case is a handful of reads followed by EOF.
            let mut bytes = Vec::new();
            let mut buffer = [0u8; 8192];
            let deadline = Instant::now() + DROP_READ_TIMEOUT;
            loop {
                match pipe.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(n) => {
                        bytes.extend_from_slice(&buffer[..n]);
                        if bytes.len() >= MAX_DROP_BYTES {
                            break;
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        if Instant::now() >= deadline {
                            break;
                        }
                        thread::sleep(Duration::from_millis(2));
                        continue;
                    }
                    Err(_) => break,
                }
            }
            let text = String::from_utf8_lossy(&bytes);
            let _ = tx.send(parse_uri_list(&text));
        });
    if spawned.is_err() {
        eprintln!("[venu-dnd] could not start the drop reader thread");
    }
    rx
}

impl DataDeviceHandler for LinuxAppLoop {
    fn enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        data_device: &WlDataDevice,
        _x: f64,
        _y: f64,
        _surface: &wl_surface::WlSurface,
    ) {
        if self
            .dnd
            .device
            .as_ref()
            .is_none_or(|device| device.inner() != data_device)
        {
            return;
        }
        let offer = self
            .dnd
            .device
            .as_ref()
            .and_then(|device| device.data().drag_offer());
        self.dnd.offer = offer.clone();
        let Some(offer) = offer else {
            return;
        };
        if let Some(mime) = pick_uri_mime(&offer) {
            self.dnd.serial = self.dnd.serial.wrapping_add(1);
            offer.accept_mime_type(self.dnd.serial, Some(mime));
            offer.set_actions(DndAction::Copy, DndAction::Copy);
        }
    }

    fn leave(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _device: &WlDataDevice) {
        self.dnd.offer = None;
    }

    fn motion(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _device: &WlDataDevice,
        _x: f64,
        _y: f64,
    ) {
    }

    fn selection(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _device: &WlDataDevice) {}

    fn drop_performed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _device: &WlDataDevice,
    ) {
        let Some(offer) = self.dnd.offer.take() else {
            return;
        };
        let Some(mime) = pick_uri_mime(&offer) else {
            return;
        };
        match offer.receive(mime) {
            Ok(pipe) => {
                self.dnd.rx = Some(spawn_reader(pipe));
            }
            Err(err) => eprintln!("[venu-dnd] failed to receive the drop: {err}"),
        }
    }
}

impl DataOfferHandler for LinuxAppLoop {
    fn source_actions(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        offer: &mut DragOffer,
        _actions: DndAction,
    ) {
        // Venu only ever copies: pinning a path must not move or link it.
        offer.set_actions(DndAction::Copy, DndAction::Copy);
    }

    fn selected_action(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _offer: &mut DragOffer,
        _actions: DndAction,
    ) {
    }
}
