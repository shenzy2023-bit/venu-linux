//! Spike 3: Click-through, fullscreen detection, multi-monitor output selection, and idle cost.

mod fullscreen;
mod geom;
mod outputs;

use std::{num::NonZeroU32, time::{Duration, Instant}};

use geom::NotchShape;

const SURFACE_W: u32 = 420;
const SURFACE_H: u32 = 120;

// Venu resting pill dimensions (from venu-src/src/config.rs: NotchConfig + ShapePreset::Classic)
const PILL_W: f32 = 188.0;
const PILL_H: f32 = 34.0;
const PILL_RADIUS_BOTTOM: f32 = 17.0; // 20.0.min(34.0 * 0.5)
const PILL_FLARE: f32 = 16.0;

fn resting_pill_shape(surface_w: u32) -> NotchShape {
    let cx = surface_w as f32 * 0.5;
    NotchShape {
        left: cx - PILL_W * 0.5,
        top: 0.0,
        right: cx + PILL_W * 0.5,
        bottom: PILL_H,
        radius_top: 0.0,
        radius_bottom: PILL_RADIUS_BOTTOM,
        flare: PILL_FLARE,
    }
}

use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData},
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
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};
use wayland_protocols::ext::background_effect::v1::client::{
    ext_background_effect_manager_v1::{self, ExtBackgroundEffectManagerV1},
    ext_background_effect_surface_v1::{self, ExtBackgroundEffectSurfaceV1},
};
use wayland_client::{
    Dispatch,
    protocol::wl_region,
    globals::registry_queue_init,
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
    Connection, QueueHandle,
};

fn main() {
    let mut no_blur = false;
    let mut static_mode = false;
    let mut list_only = false;
    let mut duration_secs: u64 = 12;
    let mut output_name: Option<String> = None;
    let mut watch_fs_secs: Option<u64> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--no-blur" => no_blur = true,
            "--static" => static_mode = true,
            "--list-outputs" => list_only = true,
            "--duration" => {
                if let Some(val) = args.next() {
                    if let Ok(s) = val.parse::<u64>() {
                        duration_secs = s;
                    }
                }
            }
            "--output" => {
                output_name = args.next();
            }
            "--watch-fullscreen" => {
                let s = args.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(6);
                watch_fs_secs = Some(s);
            }
            _ => {}
        }
    }

    if let Some(secs) = watch_fs_secs {
        let target = output_name.as_deref().unwrap_or("");
        let start = Instant::now();
        let mut last: Option<bool> = None;
        println!("watching fullscreen_active({target:?}) for {secs}s...");
        while start.elapsed() < Duration::from_secs(secs) {
            let active = fullscreen::fullscreen_active(target);
            if last != Some(active) {
                println!("t={:.2}s fullscreen_active({target:?}) = {active}", start.elapsed().as_secs_f32());
                last = Some(active);
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        return;
    }

    // All Wayland apps start by connecting the compositor (server).
    let conn = Connection::connect_to_env().unwrap();

    // Enumerate the list of globals to get the protocols the server implements.
    let (globals, mut event_queue) = registry_queue_init(&conn).unwrap();
    let qh = event_queue.handle();

    let compositor = CompositorState::bind(&globals, &qh).expect("wl_compositor is not available");
    let layer_shell = LayerShell::bind(&globals, &qh).expect("layer shell is not available");
    let shm = Shm::bind(&globals, &qh).expect("wl_shm is not available");

    let pool = SlotPool::new((SURFACE_W * SURFACE_H * 4) as usize, &shm).expect("Failed to create pool");

    let mut simple_layer = SimpleLayer {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        shm,

        exit: false,
        first_configure: true,
        static_mode,
        pool,
        width: SURFACE_W,
        height: SURFACE_H,
        shift: None,
        start: Instant::now(),
        frames: 0,
        layer: None,
        keyboard: None,
        keyboard_focus: false,
        pointer: None,
    };

    // Roundtrip so OutputState receives wl_output / xdg_output info before surface creation.
    event_queue.roundtrip(&mut simple_layer).unwrap();
    event_queue.roundtrip(&mut simple_layer).unwrap();

    let avail_outputs = outputs::list_outputs(&simple_layer.output_state);
    println!("outputs ({}):", avail_outputs.len());
    for o in &avail_outputs {
        println!(
            "  name={:?} pos={:?} size={:?} scale={}",
            o.name, o.position, o.size, o.scale
        );
    }
    if list_only {
        return;
    }

    let selected_output = output_name.as_deref().and_then(|name| {
        let found = outputs::find_output(&simple_layer.output_state, name);
        if found.is_none() {
            eprintln!("warning: output {name:?} not found; using compositor default");
        } else {
            println!("placing notch on output {name:?}");
        }
        found
    });

    let surface = compositor.create_surface(&qh);
    let layer = layer_shell.create_layer_surface(
        &qh,
        surface,
        Layer::Overlay,
        Some("venu-spike"),
        selected_output.as_ref(),
    );
    layer.set_anchor(Anchor::TOP);
    layer.set_exclusive_zone(-1);
    layer.set_keyboard_interactivity(KeyboardInteractivity::None);
    layer.set_size(SURFACE_W, SURFACE_H);

    // --- Input region = exact pill shape (surface is 420x120, pill is 188x34 + 16px shoulders)
    let pill = resting_pill_shape(SURFACE_W);
    let rects = pill.scanline_rects();
    let region = compositor.wl_compositor().create_region(&qh, ());
    for &(x, y, w, h) in &rects {
        region.add(x, y, w, h);
    }
    layer.wl_surface().set_input_region(Some(&region));
    println!(
        "input_region applied: {} rects, surface={}x{}, pill=({:.0},{:.0})..({:.0},{:.0}) flare={:.0} r_bot={:.0}",
        rects.len(),
        SURFACE_W,
        SURFACE_H,
        pill.left,
        pill.top,
        pill.right,
        pill.bottom,
        pill.flare,
        pill.radius_bottom
    );

    // --- Background blur via ext_background_effect_v1
    let _effect = if no_blur {
        println!("blur disabled via --no-blur");
        None
    } else {
        let mgr: Result<ExtBackgroundEffectManagerV1, _> = globals.bind(&qh, 1..=1, ());
        match mgr {
            Ok(m) => {
                println!("ext_background_effect_manager_v1 bound (blur_region={} rects)", rects.len());
                let eff = m.get_background_effect(layer.wl_surface(), &qh, ());
                eff.set_blur_region(Some(&region));
                Some((m, eff))
            }
            Err(e) => {
                println!("blur manager unavailable: {e}");
                None
            }
        }
    };
    region.destroy();

    layer.commit();
    simple_layer.layer = Some(layer);

    loop {
        event_queue.blocking_dispatch(&mut simple_layer).unwrap();

        if !static_mode && simple_layer.start.elapsed() > Duration::from_secs(duration_secs) {
            simple_layer.exit = true;
        }
        if simple_layer.exit {
            let secs = simple_layer.start.elapsed().as_secs_f32();
            println!("frames={} secs={:.2} avg_fps={:.1}", simple_layer.frames, secs, simple_layer.frames as f32 / secs);
            println!("exiting example");
            break;
        }
    }
}

struct SimpleLayer {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    shm: Shm,

    exit: bool,
    first_configure: bool,
    static_mode: bool,
    pool: SlotPool,
    width: u32,
    height: u32,
    shift: Option<u32>,
    start: Instant,
    frames: u64,
    layer: Option<LayerSurface>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    keyboard_focus: bool,
    pointer: Option<wl_pointer::WlPointer>,
}

impl CompositorHandler for SimpleLayer {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_factor: i32,
    ) {
        // Not needed for this example.
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
        // Not needed for this example.
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _time: u32,
    ) {
        self.draw(qh);
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
        // Not needed for this example.
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
        // Not needed for this example.
    }
}

impl OutputHandler for SimpleLayer {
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

impl LayerShellHandler for SimpleLayer {
    fn closed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _layer: &LayerSurface) {
        self.exit = true;
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        self.width = NonZeroU32::new(configure.new_size.0).map_or(SURFACE_W, NonZeroU32::get);
        self.height = NonZeroU32::new(configure.new_size.1).map_or(SURFACE_H, NonZeroU32::get);

        // Initiate the first draw.
        if self.first_configure {
            self.first_configure = false;
            self.draw(qh);
        }
    }
}

impl SeatHandler for SimpleLayer {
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
            println!("Set keyboard capability");
            let keyboard =
                self.seat_state.get_keyboard(qh, &seat, None).expect("Failed to create keyboard");
            self.keyboard = Some(keyboard);
        }

        if capability == Capability::Pointer && self.pointer.is_none() {
            println!("Set pointer capability");
            let pointer = self.seat_state.get_pointer(qh, &seat).expect("Failed to create pointer");
            self.pointer = Some(pointer);
        }
    }

    fn remove_capability(
        &mut self,
        _conn: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard && self.keyboard.is_some() {
            println!("Unset keyboard capability");
            self.keyboard.take().unwrap().release();
        }

        if capability == Capability::Pointer && self.pointer.is_some() {
            println!("Unset pointer capability");
            self.pointer.take().unwrap().release();
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl KeyboardHandler for SimpleLayer {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        keysyms: &[Keysym],
    ) {
        if self.layer.as_ref().map(|l| l.wl_surface() == surface).unwrap_or(false) {
            println!("Keyboard focus on window with pressed syms: {keysyms:?}");
            self.keyboard_focus = true;
        }
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _: u32,
    ) {
        if self.layer.as_ref().map(|l| l.wl_surface() == surface).unwrap_or(false) {
            println!("Release keyboard focus on window");
            self.keyboard_focus = false;
        }
    }

    fn press_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        println!("Key press: {event:?}");
        // press 'esc' to exit
        if event.keysym == Keysym::Escape {
            self.exit = true;
        }
    }

    fn repeat_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        event: KeyEvent,
    ) {
        println!("Key repeat: {event:?}");
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        println!("Key release: {event:?}");
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _serial: u32,
        modifiers: Modifiers,
        _raw_modifiers: RawModifiers,
        _layout: u32,
    ) {
        println!("Update modifiers: {modifiers:?}");
    }
}

impl PointerHandler for SimpleLayer {
    fn pointer_frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _pointer: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        use PointerEventKind::*;
        for event in events {
            // Ignore events for other surfaces
            let Some(layer) = self.layer.as_ref() else { continue };
            if &event.surface != layer.wl_surface() {
                continue;
            }
            match event.kind {
                Enter { .. } => {
                    println!("Pointer entered @{:?}", event.position);
                }
                Leave { .. } => {
                    println!("Pointer left");
                }
                Motion { .. } => {}
                Press { button, .. } => {
                    println!("Press {:x} @ {:?}", button, event.position);
                    self.shift = self.shift.xor(Some(0));
                }
                Release { button, .. } => {
                    println!("Release {:x} @ {:?}", button, event.position);
                }
                Axis { horizontal, vertical, .. } => {
                    println!("Scroll H:{horizontal:?}, V:{vertical:?}");
                }
            }
        }
    }
}

impl ShmHandler for SimpleLayer {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl SimpleLayer {
    pub fn draw(&mut self, qh: &QueueHandle<Self>) {
        let Some(layer) = self.layer.as_ref() else { return };
        let width = self.width;
        let height = self.height;
        let stride = self.width as i32 * 4;

        let (buffer, canvas) = self
            .pool
            .create_buffer(width as i32, height as i32, stride, wl_shm::Format::Argb8888)
            .expect("create buffer");

        // Draw the real Venu resting pill silhouette with tiny-skia.
        {
            let t = self.start.elapsed().as_secs_f32();
            let mut pm = tiny_skia::PixmapMut::from_bytes(canvas, width, height).unwrap();
            pm.fill(tiny_skia::Color::TRANSPARENT);
            let pill = resting_pill_shape(width);
            let path = pill.to_tiny_skia_path().expect("valid notch path");
            let mut paint = tiny_skia::Paint::default();
            paint.anti_alias = true;
            // Semi transparent so a compositor blur behind it is visible.
            paint.set_color_rgba8(10, 10, 14, 150);
            pm.fill_path(&path, &paint, tiny_skia::FillRule::Winding, tiny_skia::Transform::identity(), None);
            if !self.static_mode {
                // A moving dot proves continuous animation / frame pacing.
                let margin = PILL_RADIUS_BOTTOM;
                let x = (pill.left + margin) + (pill.width() - 2.0 * margin) * (0.5 + 0.5 * (t * 2.0).sin());
                let mut dot = tiny_skia::Paint::default();
                dot.anti_alias = true;
                dot.set_color_rgba8(255, 255, 255, 230);
                let c = tiny_skia::PathBuilder::from_circle(x, pill.top + pill.height() * 0.5, 5.0).unwrap();
                pm.fill_path(&c, &dot, tiny_skia::FillRule::Winding, tiny_skia::Transform::identity(), None);
            }
        }
        self.frames += 1;

        // Damage the entire window
        layer.wl_surface().damage_buffer(0, 0, width as i32, height as i32);

        if !self.static_mode {
            // Request our next frame
            layer.wl_surface().frame(qh, FrameCallbackData(layer.wl_surface().clone()));
        }

        // Attach and commit to present.
        buffer.attach_to(layer.wl_surface()).expect("buffer attach");
        layer.commit();

        // TODO save and reuse buffer when the window size is unchanged.  This is especially
        // useful if you do damage tracking, since you don't need to redraw the undamaged parts
        // of the canvas.
    }
}

delegate_registry!(SimpleLayer);

impl ProvidesRegistryState for SimpleLayer {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

smithay_client_toolkit::delegate_dispatch2!(SimpleLayer);

impl Dispatch<ExtBackgroundEffectManagerV1, ()> for SimpleLayer {
    fn event(_: &mut Self, _: &ExtBackgroundEffectManagerV1, ev: ext_background_effect_manager_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        println!("blur manager event: {ev:?}");
    }
}
impl Dispatch<ExtBackgroundEffectSurfaceV1, ()> for SimpleLayer {
    fn event(_: &mut Self, _: &ExtBackgroundEffectSurfaceV1, _: ext_background_effect_surface_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<wl_region::WlRegion, ()> for SimpleLayer {
    fn event(_: &mut Self, _: &wl_region::WlRegion, _: wl_region::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
