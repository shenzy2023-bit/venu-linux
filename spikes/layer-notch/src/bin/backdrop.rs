//! High-contrast striped backdrop window for testing notch blur, corner
//! antialiasing, and screenshot capture without exposing user windows.

use std::num::NonZeroU32;

use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_registry,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
        Capability, SeatHandler, SeatState,
    },
    shell::{
        xdg::{
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
            XdgShell,
        },
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};
use wayland_client::{
    globals::registry_queue_init,
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
    Connection, QueueHandle,
};

fn main() {
    let conn = Connection::connect_to_env().expect("connect to Wayland");
    let (globals, mut event_queue) = registry_queue_init(&conn).expect("registry init");
    let qh = event_queue.handle();

    let compositor = CompositorState::bind(&globals, &qh).expect("wl_compositor unavailable");
    let xdg_shell = XdgShell::bind(&globals, &qh).expect("xdg_shell unavailable");
    let shm = Shm::bind(&globals, &qh).expect("wl_shm unavailable");

    let windowed = std::env::args().any(|a| a == "--windowed");

    let surface = compositor.create_surface(&qh);
    let window = xdg_shell.create_window(surface, WindowDecorations::None, &qh);
    window.set_title("spike2-backdrop");
    window.set_app_id("spike2-backdrop");
    if !windowed {
        window.set_fullscreen(None);
    }
    window.commit();

    let pool = SlotPool::new(1920 * 1080 * 4, &shm).expect("create shm pool");

    let mut app = Backdrop {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        shm,
        exit: false,
        first_configure: true,
        is_fullscreen: !windowed,
        pool,
        width: if windowed { 1280 } else { 1920 },
        height: if windowed { 720 } else { 1080 },
        window,
        keyboard: None,
        pointer: None,
    };

    loop {
        event_queue.blocking_dispatch(&mut app).expect("dispatch");
        if app.exit {
            break;
        }
    }
}

struct Backdrop {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    shm: Shm,
    exit: bool,
    first_configure: bool,
    is_fullscreen: bool,
    pool: SlotPool,
    width: u32,
    height: u32,
    window: Window,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
}

impl CompositorHandler for Backdrop {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_factor: i32,
    ) {
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _time: u32,
    ) {
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for Backdrop {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }

    fn update_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }
}

impl WindowHandler for Backdrop {
    fn request_close(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _window: &Window) {
        self.exit = true;
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _window: &Window,
        configure: WindowConfigure,
        _serial: u32,
    ) {
        let new_w = NonZeroU32::new(configure.new_size.0.map_or(1920, NonZeroU32::get))
            .map_or(1920, NonZeroU32::get);
        let new_h = NonZeroU32::new(configure.new_size.1.map_or(1080, NonZeroU32::get))
            .map_or(1080, NonZeroU32::get);
        let size_changed = new_w != self.width || new_h != self.height;
        self.width = new_w;
        self.height = new_h;

        if self.first_configure || size_changed {
            self.first_configure = false;
            self.draw();
        } else {
            self.window.commit();
        }
    }
}

impl SeatHandler for Backdrop {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            if let Ok(kb) = self.seat_state.get_keyboard(qh, &seat, None) {
                self.keyboard = Some(kb);
            }
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            if let Ok(ptr) = self.seat_state.get_pointer(qh, &seat) {
                self.pointer = Some(ptr);
            }
        }
    }

    fn remove_capability(
        &mut self,
        _conn: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard {
            if let Some(kb) = self.keyboard.take() {
                kb.release();
            }
        }
        if capability == Capability::Pointer {
            if let Some(ptr) = self.pointer.take() {
                ptr.release();
            }
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl KeyboardHandler for Backdrop {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
    ) {
    }

    fn press_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        if event.keysym == Keysym::Escape {
            self.exit = true;
        } else if event.keysym == Keysym::f {
            if self.is_fullscreen {
                self.window.unset_fullscreen();
                self.is_fullscreen = false;
                println!("backdrop: unset_fullscreen");
            } else {
                self.window.set_fullscreen(None);
                self.is_fullscreen = true;
                println!("backdrop: set_fullscreen");
            }
            self.window.commit();
        }
    }

    fn repeat_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        _event: KeyEvent,
    ) {
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        _event: KeyEvent,
    ) {
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _serial: u32,
        _modifiers: Modifiers,
        _raw_modifiers: RawModifiers,
        _layout: u32,
    ) {
    }
}

impl PointerHandler for Backdrop {
    fn pointer_frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _pointer: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        use PointerEventKind::*;
        for event in events {
            if &event.surface != self.window.wl_surface() {
                continue;
            }
            match event.kind {
                Enter { .. } => {
                    println!("backdrop pointer Enter @{:?}", event.position);
                }
                Leave { .. } => {
                    println!("backdrop pointer Leave");
                }
                Motion { .. } => {}
                Press { button, .. } => {
                    println!("backdrop pointer Press {:x} @{:?}", button, event.position);
                }
                Release { button, .. } => {
                    println!("backdrop pointer Release {:x} @{:?}", button, event.position);
                }
                Axis { .. } => {}
            }
        }
    }
}

impl ShmHandler for Backdrop {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl Backdrop {
    fn draw(&mut self) {
        let width = self.width;
        let height = self.height;
        let stride = width as i32 * 4;
        let needed = (width as usize) * (height as usize) * 4;
        if self.pool.len() < needed {
            let _ = self.pool.resize(needed);
        }

        let (buffer, canvas) = self
            .pool
            .create_buffer(width as i32, height as i32, stride, wl_shm::Format::Argb8888)
            .expect("create buffer");

        // High-contrast diagonal stripes (white and bright colors) in ARGB8888 (little-endian BGRA).
        let palette: [[u8; 4]; 6] = [
            [0xFF, 0xFF, 0xFF, 0xFF], // White
            [0xFF, 0x40, 0xFF, 0xFF], // Bright Magenta
            [0xFF, 0xFF, 0x20, 0xFF], // Bright Cyan
            [0x20, 0xFF, 0xFF, 0xFF], // Bright Yellow
            [0x40, 0xFF, 0x40, 0xFF], // Bright Green
            [0x40, 0x60, 0xFF, 0xFF], // Bright Coral/Red
        ];
        let stripe_w = 24_u32;

        for y in 0..height {
            let row_offset = (y as usize) * (width as usize) * 4;
            for x in 0..width {
                let idx = (((x + y) / stripe_w) as usize) % palette.len();
                let px = row_offset + (x as usize) * 4;
                canvas[px..px + 4].copy_from_slice(&palette[idx]);
            }
        }

        self.window
            .wl_surface()
            .damage_buffer(0, 0, width as i32, height as i32);
        buffer
            .attach_to(self.window.wl_surface())
            .expect("buffer attach");
        self.window.commit();
        println!("backdrop drawn {}x{}", width, height);
    }
}

delegate_registry!(Backdrop);
smithay_client_toolkit::delegate_dispatch2!(Backdrop);

impl ProvidesRegistryState for Backdrop {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}
