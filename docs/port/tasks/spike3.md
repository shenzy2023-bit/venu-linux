# Task: Spike 3 – click-through, fullscreen suppression, multi-monitor (KDE Plasma 6.8.2 Wayland)

Crate: `/home/efe/project/deneme/spikes/layer-notch` (already builds; see `docs/port/spikes/spike2-report.md`).

## Rules
- `export CARGO_HTTP_CAINFO="$SSL_CERT_FILE"` for cargo. No sudo. Never disable TLS verification.
- Never save full-screen captures into the repo (private content on the user's screen). Use your own `backdrop` window and crop to the notch area. Delete any uncropped capture.
- Only edit `spikes/layer-notch` and `docs/port/spikes`.
- Do not leave processes running when you finish.

## Questions to answer with evidence
1. **Click-through.** The layer surface is 420x120 with the input region limited to the pill. Prove that a pointer click at a point inside the surface but outside the pill (e.g. y=60) reaches the window underneath, and a click inside the pill is received by the notch. Try, in order: KWin's fake input via D-Bus/`org.kde.KWin` scripting, `ydotool`/`uinput` only if already usable without sudo, or a log-based test using a second client window (`backdrop`) that logs pointer events when the notch region does not cover it. Record which method worked.
2. **Fullscreen detection.** Venu does not open over full-screen apps/games. Find a way, usable from a normal Wayland client on Plasma 6, to know that the active window on an output is fullscreen. Candidates: KWin scripting API (`workspace.activeWindow.fullScreen`) via `org.kde.kwin.Scripting` D-Bus, the `plasma-window-management` / `ext-foreign-toplevel-list` protocols, `org.kde.KWin` D-Bus. Implement the cheapest working one as a function `fullscreen_active(output) -> bool`, and show it flips when `backdrop` is made fullscreen and back.
3. **Multi-monitor.** List outputs (name, geometry, scale) with `wl_output`/xdg-output and place the notch on a chosen output by name. State how many outputs this machine has; if only one, say that multi-output placement is untested.
4. **Idle cost.** With the notch static (no animation, no frame callbacks), measure CPU% over 20 s with `pidstat` or `/proc/<pid>/stat`. Report the figure.

## Deliverables
- Code for the above in the crate (separate modules, no dead code).
- `docs/port/spikes/spike3-report.md`: for each question: method, result, evidence (command output or cropped image), limitation, and an explicit "NOT verified" list.
- `cargo build --release` with zero warnings.
