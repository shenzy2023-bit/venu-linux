# Live QA — real Plasma 6 Wayland session

**Date:** 2026-11-23
**Session:** Fedora 44, KDE Plasma 6.8.3, Wayland, `HDMI-A-2` 1920×1080 @ scale 1
**Build under test:** `target/release/venu` installed to `~/.local/bin/venu` via `packaging/linux/install.sh --enable-service` (commit `4400907`+)
**Driving method:** `/dev/uinput` virtual pointer/keyboard (ACL grants the desktop user access), KWin `ScreenShot2` via `spectacle` for full-frame capture, ImageMagick crops/diffs. Screenshots live in `/tmp/opencode/venu-test/` and are **not** committed.

This is the first run where the agent drove the running overlay itself rather than asking the user to.

## Results

| # | Scenario | Expected | Observed | Verdict |
|---|---|---|---|---|
| S1 | Hover the closed pill at (960, 17) for 600 ms | Panel expands onto the resting slide | Expanded; Status slide, pagination dots, split segments visible | **PASS** |
| S1b | Move the cursor away | Panel collapses after the leave delay | Collapsed; frame diff vs baseline ~0.04 % | **PASS** |
| S3 | `Esc` with the panel open | Panel closes, app keeps running | Closed; service still active | **PASS** |
| S5 | Wheel over the open panel | Slide changes | Calendar → Shelf, dots moved | **PASS** |
| S8 | Right-click inside the open panel | Glass context menu | Menu with Açık Tut / Görünmeyi Duraklat / Tıklamalar Geçsin / Önceki-Sonraki / Çentiği kapat / Ayarları Aç / Venu'dan Çık | **PASS** |
| S8b | Arrow key while the menu is open | Highlight moves | Highlight moved from a hovered row to the first row | **PASS** |
| P-01 | `org.freedesktop.Notifications.Notify` from an app **not** in `allowed_apps` | Toast appears (upstream parity) | Before the fix: no toast. After: Thunderbird and Firefox toasts appear with the app chip | **FIXED** |
| P-04/C-03 | Click the resting toast | Notification detail opens | Before: nothing. After: detail view with GERİ / Kapat, panel pinned | **FIXED** |
| C-02 | Play button on the resting media pill (pill widened to 320 px, hover disabled to isolate the click) | MPRIS `PlaybackStatus` flips to `Playing` | Firefox went `Paused → Playing`; clicking again returned it to `Paused` | **FIXED** |
| P-39 | Change the resting slide, wait 1 s | `notch.active_slide` written back | Config moved 1 → 0 after the quiet beat | **FIXED** |
| W-06 | Locate the startup log | `~/.local/share/venu/startup.log` | Still `~/.local/share/Venu/startup.log` (capital V) | **KNOWN GAP** |
| P-28 | Edge marquee strips while click-through is off | Strip never takes pointer input | Code changed to install an empty input region unconditionally; **not** driven live (top strip overlaps the Plasma panel, so a click test would be ambiguous) | **CODE-VERIFIED** |

## Behaviour notes from the run

- Hover open/close, wheel paging, the context menu and its arrow navigation all work on this Plasma build.
- Keyboard focus is `OnDemand` while the panel is open, `Exclusive` while editing/menu. Keys sent in one burst immediately after opening can still land in the previously focused window; a deliberate click first makes keyboard input reliable. This is worth a Settings note and a code guard.
- `venu --version` on the *old* installed build printed "already running; forwarded settings request" instead of a version; the rebuilt binary parses `-V/--version` before the IPC shortcut.
- The media pill shows transport controls only from `PILL_CONTROLS_MIN_W` = 250 px; with the default 188 px resting width they are not drawn at all. That is upstream behaviour, but it means the feature is invisible on a default install unless the split pill widens the face.

## Not driven (and why)

| Area | Reason |
|---|---|
| Click outside to close | Wayland never delivers the event to the layer surface; it can only be recorded as "not observed" |
| Ctrl/Alt/Shift + click on the closed pill | Closed surface uses `KeyboardInteractivity::None`, so no modifiers arrive |
| Drag-ignore | Would require driving another application's window drag |
| Multi-monitor / HiDPI | Machine has one 1920×1080 output at scale 1 |
| Screen lock, suspend, GPU vendor coverage | Not exercised in this run |
