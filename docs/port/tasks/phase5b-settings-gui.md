# Task: Phase 5b – Port Venu Settings UI (`egui` / `eframe`) to Linux

Working directory: `/home/efe/project/deneme`
Reference source:
- `/home/efe/project/deneme/venu-src/src/gui/` (`mod.rs`, `control_pages.rs`, `color_picker.rs`, `effect_preview.rs`, `notch_preview.rs`, `theme.rs`, `font_setup.rs`, `glass.rs`, `wallpaper.rs`)
- `/home/efe/project/deneme/crates/venu-core/src/config.rs` & `notch/`

## Environment rules
- Always use `--offline` for `cargo` commands (`eframe = "0.29"`, `egui = "0.29"`, `image = "0.25"` are cached in `~/.cargo`).
- **IMPORTANT (parallel workers):** Do NOT modify `Cargo.toml`, `lib.rs`, or `window.rs`! Create all files under `crates/venu-platform-linux/src/gui/` (`mod.rs`, `control_pages.rs`, `color_picker.rs`, `effect_preview.rs`, `notch_preview.rs`, `theme.rs`, `font_setup.rs`, `glass.rs`) plus `docs/port/phase5b-report.md`.
- Keep all Settings tabs, layout, spacing, color tokens, live previews (`notch_preview.rs`, `effect_preview.rs`), and behavior identical to `venu-src/src/gui/`.

## Steps
1. Inspect `venu-src/src/gui/` and port every module into `crates/venu-platform-linux/src/gui/`:
   - Replace Win32 `HWND` / DWM acrylic calls in `glass.rs` and `mod.rs` with clean Linux/egui translucent styling (`egui::ViewportBuilder::with_transparent(true)` etc.) so the Settings window looks and behaves cleanly on KDE Plasma 6 Wayland.
   - Replace `filedlg.rs` calls with a callback or `rfd::FileDialog` abstraction (matching `FileDialog` trait).
   - Wire `notch_preview.rs` and `effect_preview.rs` to render live previews using `venu-core::notch::paint::Painter` + `crate::renderer::LinuxRenderer` (converting the RGBA buffer to `egui::ColorImage` / `TextureHandle`) so the live notch and border effect previews inside Settings are 100% identical to the real notch!
   - Load `PlusJakartaSans.ttf` and `NotoSansDevanagari.ttf` via `include_bytes!("../assets/fonts/...")` in `font_setup.rs`.
   - Ensure every config edit saves cleanly via `AppConfig::save()` and notifies the main notch loop via an `Arc<AtomicBool>` / callback (`on_config_changed`).
2. Add a clean entry point `pub fn open_settings_window(cfg: Arc<RwLock<AppConfig>>, dirty: Arc<AtomicBool>)` (spawning or running the `eframe` window).
3. Write `docs/port/phase5b-report.md` summarizing ported tabs, live previews, and exact `Cargo.toml` dependencies needed (`eframe = "0.29"`, `egui = "0.29"`).
