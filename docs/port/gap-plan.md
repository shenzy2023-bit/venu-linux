# Gap Audit & Completion Plan (2026-11-13)

Audit basis: `venu-src/src` module list vs `crates/venu-platform-linux/src`, `parity-ledger.md`, `scripts/`, live smoke runs. Interactive UI was NOT visually verified in a live session.

## Findings

| # | Gap | Evidence | Severity |
|---|---|---|---|
| G1 | **FlashScreen overlay not ported** (periodic centered text/image flash). Windows: `venu-src/src/flash/{mod,renderer,window}.rs`, `FlashConfig` in config. Linux: no flash code; the ledger never tracked it (51 items missed it). Settings page exists (egui ported) but does nothing. | grep of `crates/venu-platform-linux` finds no Flash | High |
| G2 | **Edge overlay (screen-border strips + edge marquee/border effects) not ported.** Ledger marks `MARQUEE-01` "Limited by Wayland", but 4 `Layer::Overlay` surfaces with empty input region are feasible (the notch already uses this). Windows: `venu-src/src/overlay/*`. | no `EdgeSelection` use in linux crate | High |
| G3 | **AI CLI hooks are not wired.** Scripts exist (`scripts/notch-hooks/*.sh`) and `install.sh` copies them, but nothing registers them in `~/.claude/settings.json` (statusLine/hooks), `~/.codex/config.toml` (`notify`), or Antigravity. So Claude/Codex/Antigravity usage and notifications will not appear until configured. | `~/.claude/settings.json` has no venu hook; `~/.codex` has no config.toml | High |
| G4 | **Global hotkeys do not work** on this Plasma 6.8.2 (`KGlobalAccel.doRegister` UnknownMethod; portal needs interactive session). | smoke log | Medium |
| G5 | Drag-ignore (CTRL-03) unavailable. | ledger | Low (Wayland limit) |
| G6 | 8 features only "Implemented (Needs Live Check)": multi-monitor, hover, Esc/outside-click, mouse triggers, scroll, calendar ICS, single instance, hotkeys. | ledger | Medium |
| G7 | Pixel parity vs Windows is unproven: only self-generated golden PNGs; no Windows reference renders. Icons are substitute vectors (not Segoe Fluent). | Phase 3a | Medium |
| G8 | HiDPI / fractional scale untested. | ledger | Medium |
| G9 | Docs inconsistency: README says socket `/tmp/venu-agent.sock`, code uses `$XDG_RUNTIME_DIR/venu-agent.sock`. | README-LINUX.md L69 | Low |

## Plan

Workers: Gemini 4 Hydrogen Medium via `agy -p ... --model gemini-4-hydrogen-medium --dangerously-skip-permissions --add-dir /home/efe/project/deneme`; cargo always `--offline`; Codex CLI for read-only review. Each phase ends with `RUSTFLAGS="-D warnings" cargo test --workspace --offline` and a release smoke run.

### P8 — FlashScreen (G1)
1. Read `flash/{mod,renderer}.rs` and `FlashConfig`; move timing/animation math into `venu-core/src/flash.rs` (pure, tested).
2. Add `FlashWindow` in `venu-platform-linux/src/flash.rs`: full-output `Layer::Overlay`, empty input region, `KeyboardInteractivity::None`, hidden (surface unmapped) between flashes so idle CPU stays ~0.
3. Render with `LinuxRenderer` (text + image rotation, colours, entry/hold/exit).
4. Wire `request_preview()` from the Settings page; honour master switch.
5. Tests: timing state machine; golden PNG of one mid-flash frame; manual live check.

### P9 — Edge overlay (G2)
1. Port layout (`EdgeSelection`, `PaddingConfig`, thickness, always-on-top, click-through) into core.
2. 1–4 layer-shell strips anchored to screen edges, input region empty; re-layout on output change.
3. Port the strip painter (border effects, edge marquee) using the existing effect code.
4. Update ledger: `MARQUEE-01` → Implemented; add FLASH-01, EDGE-01 rows.

### P10 — AI integrations wiring (G3, G9)
1. `venu --setup-hooks [--dry-run|--remove]` (or `install.sh --wire-hooks`): back up then patch `~/.claude/settings.json` (statusLine + Notification/Stop hooks), `~/.codex/config.toml` (`notify`), and the Antigravity hook mechanism; idempotent, reversible.
2. End-to-end test per tool: send a real event, confirm it reaches the notch (`/notify`, `/activity`, `/usage`).
3. Fix README socket path.
4. Verify Linux reads real Claude usage via statusLine payload.

### P11 — Hotkeys (G4)
Try in order: KGlobalAccel `setShortcut`/component registration with correct signature for Plasma 6.8; portal `GlobalShortcuts` with a persistent session; fallback: register `.desktop` actions / `venu --toggle` CLI that signals the running instance (single-instance IPC) so users can bind it in System Settings. Test live.

### P12 — Live QA & visual parity (G6–G8)
1. Real-session checklist run by the user + a worker with screenshots of the notch region only (no full-screen captures in the repo): hover, Esc, outside click, scroll, mouse triggers, pin, right-click menu, all slides, themes, effects.
2. Multi-monitor and 125%/150%/200% scale tests.
3. Side-by-side compare against Windows screenshots (user supplies from the Windows build); tune spacing/fonts/icons until visually identical; document any intentional substitution (icons).
4. Calendar: test with a real ICS URL.
5. Final Codex read-only review; update `parity-ledger.md` honestly (no "Verified" without evidence).

### Order & cost
P10 (fastest, highest user value) → P8 → P9 → P11 → P12. Estimated one Hydrogen worker each; Codex only for the final review.
