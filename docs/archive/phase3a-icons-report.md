# Phase 3a – Vector Icon Replacement Report

## Summary

Replaced Windows-only Segoe Fluent Icons / Segoe MDL2 Assets PUA glyph rendering in `venu-core` with platform-independent geometric vector icons drawn through `Renderer2D`:

- Added `crates/venu-core/src/notch/icons.rs` (`IconKind`, `IconKind::from_pua`, `draw_pua`, `draw_icon`).
- Exposed `pub mod icons;` in `crates/venu-core/src/notch/mod.rs`.
- Updated `Painter::glyph` in `crates/venu-core/src/notch/paint.rs` to intercept PUA icon strings via `icons::draw_pua(r, glyph, icon_rect, color)` (covering both `paint.rs` and `paint_panels.rs`), falling back to `draw_text_styled` only for any unmapped text.

## Mapped PUA Codepoints

| Codepoint | Source(s) | `IconKind` | Vector Geometry |
|---|---|---|---|
| `\u{E708}` | `paint.rs` (`Toggle::DarkMode`) | `Moon` | Crescent moon (outer + inner concave arc) |
| `\u{E710}` | `menu.rs` (`ADD`), `paint.rs` (Status `+`) | `Add` | Plus (`+`) |
| `\u{E713}` | `menu.rs` (`SETTINGS`) | `Settings` | Gear (inner ring, outer ring, 8 radial teeth) |
| `\u{E718}` | `menu.rs` (`PIN`), `paint.rs` (Shelf), `paint_panels.rs` (`GLYPH_PIN`) | `Pin` | Pushpin (cap, tapered body, needle) |
| `\u{E71B}` | `menu.rs` (`LINK`) | `Link` | Interlocked chain link |
| `\u{E720}` | `paint.rs` (`Toggle::Mic` on) | `MicOn` | Microphone capsule + U-cradle + stand |
| `\u{E72C}` | `paint.rs` (Timer reset) | `Refresh` | Circular arc + arrowhead |
| `\u{E73E}` | Standard checkmark | `Check` | Checkmark |
| `\u{E74D}` | `menu.rs` (`CLEAR`) | `Trash` | Trash can lid, handle, bin, vertical ribs |
| `\u{E74F}` | `paint.rs` (`Toggle::Sound` off) | `SoundOff` | Speaker cone + `X` |
| `\u{E767}` | `paint.rs` (`Toggle::Sound` on) | `SoundOn` | Speaker cone + two sound wave arcs |
| `\u{E768}` | `paint.rs` (Media/Timer play) | `Play` | Filled right-pointing triangle |
| `\u{E769}` | `menu.rs` (`PAUSE`), `paint.rs` (Media/Timer pause) | `Pause` | Two filled rounded vertical bars |
| `\u{E76B}` | `menu.rs` (`PREVIOUS`) | `ChevronLeft` | Left-pointing chevron |
| `\u{E76C}` | `menu.rs` (`NEXT`) | `ChevronRight` | Right-pointing chevron |
| `\u{E77A}` | `menu.rs` (`UNPIN`) | `Unpin` | Pushpin + diagonal slash |
| `\u{E77F}` | `paint.rs` (Clipboard), `paint_panels.rs` (`GLYPH_PASTE`) | `Clipboard` | Clipboard board + top clip + lines |
| `\u{E787}` | Standard calendar | `Calendar` | Rounded frame + header bar + binder pins |
| `\u{E7C9}` | `menu.rs` (`POINTER`) | `Pointer` | Cursor arrow |
| `\u{E7E8}` | `menu.rs` (`POWER`) | `Power` | Open circle + top vertical bar |
| `\u{E823}` | Standard clock | `Clock` | Circle + hour/minute hands |
| `\u{E838}` | `menu.rs` (`FOLDER`), `paint_panels.rs` (`GLYPH_FOLDER`) | `Folder` | Folder tab + body |
| `\u{E890}` | `paint.rs` (`Toggle::KeepAwake`) | `KeepAwake` | Sun circle + 8 radial rays |
| `\u{E892}` | `paint.rs` (Media previous track) | `PrevTrack` | Left-pointing triangle + vertical bar |
| `\u{E893}` | `paint.rs` (Media/Timer next/skip) | `NextTrack` | Right-pointing triangle + vertical bar |
| `\u{E8A5}` | `paint_panels.rs` (`GLYPH_FILE`) | `File` | Document page with folded corner |
| `\u{E8A7}` | `menu.rs` (`OPEN`) | `OpenExternal` | Box + top-right launch arrow |
| `\u{E8BB}` | `menu.rs` (`CLOSE`) | `Close` | Cross (`X`) |
| `\u{E8C8}` | `menu.rs` (`COPY`) | `Copy` | Two overlapping sheets |
| `\u{E8D6}` | `paint.rs` (Media idle note) | `MusicNote` | Beamed eighth notes |
| `\u{E916}` | Standard timer | `Timer` | Stopwatch circle + top button + hand |
| `\u{EA8F}` | Standard notification bell | `Bell` | Bell dome + base + clapper |
| `\u{EC54}` | `paint.rs` (`Toggle::Mic` off) | `MicOff` | Microphone + diagonal slash |

Additional semantic `IconKind` variants (`Stats`, `Sparkle`) are also available for direct `draw_icon` callers.

## Verification

- `cargo test --workspace --offline`:
  - `venu-core`: 102 passed, 0 failed (includes `all_menu_toggle_and_panel_pua_codepoints_are_mapped` and `every_icon_kind_emits_vector_primitives`).
  - `venu-platform-linux`: 7 golden render tests passed (`golden_toggles_expanded.png` and `golden_context_menu.png` visually verified with crisp vector icons instead of fallback tofu boxes) and 6 renderer smoke tests passed.
