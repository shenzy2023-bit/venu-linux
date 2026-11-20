# Task: Phase 1a – Source Inventory & Parity Ledger (Source Analyst)

Target files to create:
1. `/home/efe/project/deneme/docs/port/inventory.md`
2. `/home/efe/project/deneme/docs/port/parity-ledger.md`

## Rules
- Read-only on `venu-src/`. Do NOT modify any file in `venu-src/` or `spikes/`.
- Only create/edit `docs/port/inventory.md` and `docs/port/parity-ledger.md`.

## Steps
1. Inspect every `.rs` file in `/home/efe/project/deneme/venu-src/src/` and `/home/efe/project/deneme/venu-src/tests/`.
2. Write `docs/port/inventory.md`:
   - Table of every file with: path, line count, `windows::` usage summary, classification (`Portable`, `Hybrid (split core/platform)`, `Platform-only (Win32/D2D/WinRT)`), and exact Linux replacement notes.
3. Read `/home/efe/project/deneme/venu-src/README.md` completely.
4. Write `docs/port/parity-ledger.md`:
   - Every feature, slide (Status, Clock, Media, Notifications, Wallpaper, Marquee, AI Usage, Stats, Focus Timer, Calendar, Quick Toggles, Shelf, Clipboard), layout mode (Split Pill, Satellite Pods), Notch Shape & presets, all 9 Border Effects, Controls (hover delay, drag ignore, fullscreen suppression, right-click menu, global hotkeys, mouse triggers, scroll paging, pin, click-through, auto mode), Settings tabs, Tray, Autostart, CLI hooks & webhook, and Packaging.
   - Columns: `ID`, `Category`, `Feature`, `Windows Source`, `Linux Plan`, `Status` (set to `Pending` or `Spike Verified` where Phase 0 verified it), `Evidence`.
   - Include MIT attribution note at the top.

## Acceptance
- Both markdown files exist, are complete (no "TBD" or "..." placeholders), and cover 100% of `venu-src/src/` files and 100% of README features.
