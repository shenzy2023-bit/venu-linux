# Task: Spike 2 – notch shape, blur visibility, input region (Fedora 44, KDE Plasma 6.8.2, Wayland)

Working crate: `/home/efe/project/deneme/spikes/layer-notch` (Rust, smithay-client-toolkit 0.21, tiny-skia 0.12, wayland-protocols 0.32 with `ext_background_effect_v1`). It already opens a 420x44 layer-shell Overlay surface at top-center, requests blur, draws a notch with tiny-skia, and reports FPS.

## Environment rules
- Cargo needs `export CARGO_HTTP_CAINFO="$SSL_CERT_FILE"` (sandbox proxy CA). Never disable TLS verification.
- No sudo. Do not install system packages.
- NEVER capture the full screen into the repo: it shows the user's private windows. Open your own test window instead (see step 1) and crop screenshots to the notch region only. Delete any full-screen capture right after cropping.
- Reference for the real notch shape: `/home/efe/project/deneme/venu-src/src/notch/geom.rs` (read it; port its path math, radii, shoulder logic).

## Steps
1. Add a second binary `backdrop` (new file `src/bin/backdrop.rs`) that opens a plain xdg-toplevel window, fullscreen-ish at top of screen, filled with a high-contrast pattern (diagonal colored stripes, white and bright colors) so blur and corner rounding are visible. Run it for the duration of the test, then close it.
2. Update `layer-notch` to draw the real Venu notch silhouette from `geom.rs` (flat top edge, shoulders, rounded bottom corners) instead of the placeholder path, and size it as in Venu's resting pill.
3. Make the surface taller than the pill (e.g. 420x120) and set the input region to only the pill shape. Log pointer Enter/Leave events from the surface. Verify (with `wtype`-free methods, e.g. logging only) that the region is applied; document that real click-through needs a manual or scripted pointer test.
4. Blur: set the blur region to the exact pill shape (use a wl_region built from rectangles approximating the rounded bottom). Take a cropped screenshot with and without the blur request (add a `--no-blur` flag) over the striped backdrop and save both to `docs/port/spikes/` as `spike2-blur-on.png` and `spike2-blur-off.png`.
5. Write `docs/port/spikes/spike2-report.md`: what works, what is visibly different with/without blur, whether corners are antialiased, FPS, and any KWin limitation (for example: blur region shape fidelity, alpha handling).

## Acceptance
- `cargo build --release` passes with no warnings in both binaries.
- Both screenshots exist, cropped to the notch area, no private content.
- Report states plainly what was NOT verified.
- Do not edit anything outside `spikes/layer-notch` and `docs/port/spikes`.
