# ADR-001: Linux shell type for the Venu port

**Status:** Accepted (Phase 0 gate)
**Date:** 2026-11-12

## Decision
Build Venu for Linux as a **Rust Wayland client using wlr-layer-shell** (`smithay-client-toolkit`), drawn with a Skia-class 2D renderer, not as a Plasma plasmoid or a KWin script. Keep `venu-core` logic and the Venu drawing math; replace only the platform layer.

## Evidence (all on Fedora 44, Plasma 6.8.2, Wayland, 1920x1080, RTX 4060)
| Question | Result | Source |
|---|---|---|
| Overlay at top-center above windows | Works, `Layer::Overlay`, anchor top | spike 1 |
| Real blur behind the notch | Works via `ext_background_effect_v1`; visible frosted result vs. sharp stripes with blur off | spike 2 images |
| Venu silhouette (flared shoulders, rounded bottom) | Ported from `geom.rs`, antialiased | spike 2 |
| Frame pacing | ~144 FPS with and without blur (software tiny-skia) | spike 2 |
| Click-through outside the pill | Verified with real injected clicks: inside pill hits notch, outside reaches the window below | spike 3 |
| Fullscreen detection | Works through KWin Scripting over D-Bus; flips true/false/true | spike 3 |
| Idle cost, static notch | 0.0% CPU over 20 s (client process only) | spike 3 |

## Known gaps and mitigations
- ~1px blur fringe on curved edges (integer `wl_region`): inset the blur region by 1px.
- Fullscreen probe loads a KWin script per poll: replace with one persistent script that pushes D-Bus signals.
- Not yet tested: 2+ monitors, HiDPI scale > 1, edge-pixel click sweep, Esc/keyboard path, NVIDIA GPU renderer path (spikes used software rendering).
- Pixel-level parity against Windows still depends on reference images; none can be rendered on this machine.

## Consequences
Plasmoid and KWin-script options are dropped. The renderer backend choice (tiny-skia vs skia-safe) is decided in Phase 2 by golden-image diffs, not now.
