# Spike 2 Report – Notch Shape, Blur Visibility, and Input Region

**Environment:** Fedora 44, KDE Plasma 6.8.2 (KWin Wayland), `layer-notch` (`smithay-client-toolkit 0.21.1`, `tiny-skia 0.12.0`, `wayland-protocols 0.32.13` with `ext_background_effect_v1`).

## Summary of Changes
- Added `src/bin/backdrop.rs`: plain `xdg-toplevel` fullscreen window (`WindowDecorations::None`) drawing high-contrast diagonal stripes (white, magenta, cyan, yellow, green, coral) so blur, antialiasing, and corner rounding are clearly visible without exposing any user windows.
- Added `src/geom.rs`: ported `NotchShape`, `Rim`, `Segment`, and continuous-curvature cubic corner math from `venu-src/src/notch/geom.rs` to `tiny-skia::Path` and integer scanline `wl_region` rectangles.
- Updated `src/main.rs`:
  - Increased layer-shell surface size to `420x120` (`Overlay` layer, anchored `TOP`).
  - Sized the notch to Venu's resting pill (`188x34`, `radius_bottom = 17.0`, `flare = 16.0`, centered at `x = 210`).
  - Applied the 14-rectangle scanline `wl_region` to both `wl_surface.set_input_region` and `ext_background_effect_surface_v1.set_blur_region`.
  - Added `--no-blur` and `--duration <secs>` flags.

## Observations & Results

### 1. Notch Silhouette & Antialiasing
- Rendered silhouette matches Venu's resting pill: flat top edge fused to the top bezel, concave continuous-curvature shoulders (`flare = 16`), and continuous-curvature bottom corners (`r_bot = 17`).
- **Corner antialiasing:** `tiny-skia` (`anti_alias = true`) produces smooth, non-jagged edges along both the concave shoulders and rounded bottom corners, clearly visible in [spike2-blur-off.png](spike2-blur-off.png).

### 2. Blur Visibility (`ext_background_effect_v1`)
- **Blur ON** ([spike2-blur-on.png](spike2-blur-on.png)): KWin advertises `Capability(Blur)` and blurs the diagonal stripes behind the `188x34` pill into a smooth frosted backdrop.
- **Blur OFF (`--no-blur`)** ([spike2-blur-off.png](spike2-blur-off.png)): The sharp diagonal stripes remain clearly visible through the semi-transparent (`rgba(10, 10, 14, 150)`) fill.

### 3. KWin Limitations / Artifacts Observed
- **Blur region shape fidelity (1px corner/shoulder fringe):** `ext_background_effect_surface_v1.set_blur_region` takes a `wl_region` composed of integer rectangles (14 merged scanline rects here). Because `wl_region` cannot represent subpixel antialiased alpha coverage, KWin blurs the full integer bounding rects. In `spike2-blur-on.png`, this produces a faint ~1px frosted halo along the curved bottom corners and shoulders where the `floor`/`ceil` scanline rect extends slightly beyond the antialiased fill edge. (Insetting the blur `wl_region` by ~1px is a straightforward mitigation if needed.)
- **Alpha handling:** The semi-transparent fill (`alpha = 150`) composites cleanly over KWin's blurred background without premultiplied-alpha darkening or haloing inside the pill body.

### 4. Frame Pacing (FPS)
- **Blur ON:** `frames=578 secs=4.00 avg_fps=144.5`
- **Blur OFF (`--no-blur`):** `frames=569 secs=4.00 avg_fps=142.1`
- Both configurations sustain ~144 FPS (display refresh rate) with the animated indicator dot.

### 5. Input Region
- Surface is `420x120`, and `wl_surface.set_input_region` was applied with the 14 scanline rectangles covering only the pill (`x=116..304, y=0..34` plus `16px` shoulders).
- Pointer `Enter` / `Leave` logging is implemented in `PointerHandler::pointer_frame`.

## What Was NOT Verified
- **Real click-through / pointer pass-through:** Because no automated pointer injection (`wtype` / `ydotool` / manual mouse movement) was performed, actual pointer pass-through in the transparent `420x120` area outside the pill (e.g., `y=60`) was **not** verified at runtime. Only `wl_region` generation and `set_input_region` submission were verified via logs.
- **Manual interactive close / Escape key:** `backdrop` and `layer-notch` were terminated via `SIGTERM` / `--duration 4`; interactive `Escape` key handling was not manually tested.
