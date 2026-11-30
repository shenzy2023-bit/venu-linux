# Changelog

All notable changes to the Linux port of Venu are documented in this file.

## [Unreleased]

### Fixed
- Tray registration is idle-safe: `tray.rs` now retries a failed StatusNotifierItem registration on a doubling back-off (2 s, capped at 30 s) instead of giving up for the session, and the window loop keeps its wake alive while `needs_registration()` is true. A tray that started before `plasmashell` used to stay missing forever because an idle session never polls.
- Video wallpapers get a real preview: `wallpaper.rs` resolves a video wallpaper (`LastVideo=`) to a still image (`clip.mp4` → `clip.png`, otherwise the largest image beside it) before decoding, instead of handing the raw container to the `image` crate. Plasma's video plugin now shows a preview and contributes an accent colour.
- `venu.spec` installs the same multi-size icon set as `install.sh` (512→32 px, downscaled from the 512 px source when ImageMagick is present, 512-only fallback otherwise), so the RPM and the user-space install no longer disagree on icon buckets.
- `flash.rs` and `edge_overlay.rs` no longer depend on the `window` module: `OverlayDispatch` and the buffer-scale helpers live in `flash.rs`, and `edge_overlay` is generic over the trait instead of `window::LinuxAppLoop`, which breaks the `window` → overlay → `window` cycle.
- Folded notch left ghost pixels: over a full-screen app the media pod (and a dismissed toast) stayed on screen beside the tab. Damage now covers the un-squashed frame plus the last resting frame (which is the only place satellite pod rects exist), a fold transition forces one full repaint, and fully folded frames paint only the tab. Live-verified with a pixel diff: 0 painted pixels outside the tab in both the full-screen and the covered-window cases.
- Notification toasts never expired on a resting notch: the store's clock only advanced while frames were drawn, so a toast froze on screen and held the notch open. `toast_progress` is now stepped from the store, which both animates the pill (Windows parity) and keeps frames coming for the toast's lifetime.
- Native desktop notifications are no longer filtered by the webhook allow-list; alerts from any app now raise a notch toast, matching the Windows build. (Live-verified: an unlisted app produced no toast before, and does now.)
- The closed pill's prev / play-pause / next buttons are real targets again; the painted transport row used to be unclickable because no `Hit::Pill` target was ever produced, and the closed-click path never consulted targets anyway.
- Clicking a resting alert toast opens the notification detail (upstream parity) instead of doing nothing.
- Edge marquee strips no longer grab pointer input; every enabled edge used to swallow clicks while click-through was off.
- Charging, unplugged and low-battery alerts are ported (`venu-core::notch::battery`, EN/TR), so the Settings switch is no longer inert.
- Compositor blur is only requested by themes whose palette asks for a blurred backdrop; Dark/Light/Transparent stay sharp, and the three glass themes are no longer identical.
- Bundled static Geist / Geist Mono / Plus Jakarta Sans / Noto Devanagari faces: Medium, SemiBold and Bold now resolve inside the requested family instead of silently falling back to a host font. Unknown Windows family names (`Segoe UI`, `Microsoft YaHei`, …) resolve to the bundled default.
- Text layout honours the rectangle's height and uses a real ellipsis, so wrapped notification bodies no longer spill out of their box.
- The resting slide is written back to `config.json` after a quiet beat, as the config documentation promised.
- `pactl` is queried with `LC_ALL=C`, so a Turkish locale can no longer make the mute switch read `None`.
- The hover peek growth is back to the Windows value (10 px, was drifts to 6 px).
- Runtime settings (click-through, tray reset) are written back after the same 700 ms quiet beat as the resting slide, instead of only on a clean exit.
- GPU stats fall back to DRM sysfs (`gpu_busy_percent`) when NVML is unavailable, so AMD machines are no longer blank.
- Autostart is written only by the platform module; the Settings page used to emit an unquoted `Exec=` line without `--startup`, which broke paths containing spaces.
- Calendar timezone offset comes from `localtime_r` instead of shelling out to `date`, so a missing `date`/PATH can no longer silently shift every event by hours.

### Added
- Modular plugin system. `venu-core::plugin` validates the `plugin.json` manifest (`api_version`, id rules, entry path, capabilities), the declarative widget IR and the push protocol. `plugin_host.rs` discovers `~/.config/venu/plugins/<id>/` and `/usr/share/venu/plugins/<id>/`, watches them with `notify` so a dropped folder hot-reloads without a restart, and runs `poll`/`push`/`daemon` plugins on one worker thread with a per-call timeout, keeping the last good snapshot when a plugin fails. Plugins never draw: `notch/paint/plugin.rs` paints their pill, satellite pod, panel widgets and toast in Venu's own chrome, so they match every theme and language. `POST /plugin/<id>` (Unix socket, and authenticated TCP webhook) accepts push replies, the `plugins-reload` control command re-scans on demand, and `venu --plugins list|reload|enable <id>|disable <id>|new <id>` covers the terminal. Settings → Plugins (`gui/page_plugins.rs`) lists what was found and renders each manifest's `settings_schema` as a live form. Two runnable examples (`examples/plugins/system-pulse`, `weather-demo`) are executed by `crates/venu/tests/plugin_examples.rs`, `golden_plugin_panel` / `golden_plugin_error` pin the renderer, and the contract is documented in `docs/plugins.md` (reference) and `docs/PLUGIN_GUIDE.md` (Turkish walkthrough).
- Auto-retract: full-screen apps or a window within the configured distance now fold the notch into a small tab on the screen edge (144×8 px, accent seam) instead of yanking it off screen, animated unless motion is reduced. The whole frame is squashed towards the bezel by the new `Renderer2D::compose_squash`, the content fades out before the silhouette becomes a line, and hover (or a click, or the context menu) unfolds it. A notification opens the notch for the toast's duration. `input.hover_in_fullscreen` now defaults to on; configs that already store a value keep it, and `false` means the surface empties completely once folded. Live-verified: covered → tab, hover → open, pointer 26 px below the tab passes through, silent mode leaves no pixels, 0.283 % CPU idle while folded.
- Shelf drag-and-drop: file managers can drop `text/uri-list` payloads onto the notch; the paths are pinned (deduplicated, capped at 32 per drop) and the Shelf opens. The payload is read on a short-lived non-blocking reader thread, so a slow drag source cannot freeze the frame loop. (KWin's delivery to the layer surface still needs a manual desktop pass.)
- Real Shelf icons: image files are decoded and downscaled to 64 px premultiplied BGRA; `.desktop` launchers resolve their `Icon=` through hicolor and third-party XDG icon-theme layouts instead of falling back to the vector glyph. 16 unit tests.
- Notification lifecycle: the D-Bus monitor now correlates the `Notify` reply with its call, tracks `replaces_id` in place, removes rows on `NotificationClosed`, and clears the unread dot once when the Notifications slide is opened. 9 store tests + 4 provider tests.
- Now Playing seek bar: click or drag the timeline to seek. Absolute MPRIS `SetPosition(trackid, position)` is used when the player publishes `mpris:trackid`, with the relative `Seek(offset)` as the fallback (important for browser bridges); the thumb follows the drag optimistically and a rejected seek is logged once. The clickable band is 20 px tall, hovering thickens the line and grows the thumb, and the pixel-to-second mapping is inset by the elapsed/total labels so the thumb lands under the cursor instead of drifting towards the middle. `MediaProvider::set_position_secs` has a no-op default for other backends. (Live-verified: click → 37 s, drag → 53 s with Dragon Player; see `docs/port/live-qa.md` round 7.)
- Settings backup: `Preferences › Storage` exports the config as pretty JSON, imports a validated (clamped, ≤1 MiB) file, and resets to defaults while preserving the language. 6 tests.
- Release pipeline: `.github/workflows/release.yml` builds the Fedora 44 RPM and a binary tarball on a `v*` tag, publishes `SHA256SUMS`, and signs with detached GPG signatures when the repository secrets are configured.
- CI/test infrastructure: workspace-level `version`/`license`/`rust-version` (MSRV 1.89), `rust-toolchain.toml`, `--no-default-features` build/test gates, headless clippy, AppStream validation, an i18n completeness test, a config-unknown-keys test, and `scripts/soak.sh` (CPU/RSS/thread sampler with pass/fail budgets).
- The frame painter's AI Usage slide (`notch/paint/usage.rs`), the session-lock watcher (`window/session_lock.rs`) and the frame-damage maths (`window/damage.rs`) are split out of the 5k/2.7k-line files they lived in; golden renders are byte-identical.

### Fixed
- Shelf `Copy` now puts the file on the clipboard as `text/uri-list` (a real file copy) and falls back to the path text only when `wl-copy` is unavailable.
- Shelf `Reveal` asks the desktop's file manager to select the item through `org.freedesktop.FileManager1.ShowItems`, falling back to opening the parent folder.
- The packaging icon mismatch is gone: the RPM installs the 512 px source into `hicolor/512x512/apps/` and `install.sh` installs 512→32 px; both scripts validate against the AppStream metadata.
- Folded notch left ghost pixels: over a full-screen app the media pod (and a dismissed toast) stayed on screen beside the tab. Damage now covers the un-squashed frame plus the last resting frame (which is the only place satellite pod rects exist), a fold transition forces one full repaint, and fully folded frames paint only the tab. Live-verified with a pixel diff: 0 painted pixels outside the tab in both the full-screen and the covered-window cases.
- Shelf tile context menu: open, copy, show in folder, pin/unpin and clipboard clear, with the path resolved from the live snapshot.
- Settings notification controls now go through the control socket (`notify-test`, `notify-clear`, `notify-status` with a 0600 status file), so "send a test" reaches the overlay and the D-Bus monitor shows a real status instead of a pretend toggle.
- Global shortcuts: a "Bind…" button drives `org.freedesktop.portal.GlobalShortcuts.BindShortcuts` (interactive by design), Super/Meta keys are accepted through a Linux keysym model, and status rows report Active/InUse truthfully.
- Dark mode toggle reads the `org.freedesktop.appearance color-scheme` portal and picks a counterpart by brightness, restoring the user's original scheme instead of overwriting it with BreezeDark.
- Flash overlay and edge marquee honour the output scale (`set_buffer_scale`, physical buffers) and the flash now draws text through the shared renderer.
- systemd unit: `~/.config` is writable because `plasma-apply-colorscheme`/`kwriteconfig6` must rewrite KDE config; the previous read-only home made the dark-mode toggle open a "not writable" dialog.
- Font tracking (letter spacing) and the ExtraBold weight are back: `TextStyle.tracking` is honoured by the renderer, `TRACK_LABEL` is used again on the uppercase captions, and 23 upstream ExtraBold headings render at 800.
- Calendar pod visibility is cached and refreshed by the slow poll instead of sorting events on the paint thread; the session-lock watcher pauses stats/toggles/usage probes while the screen is locked.
- Webhook settings show the token state (masked), a copy button and a working authenticated `curl` example; the server now starts even when notch notifications are off, so `/activity` and `/usage` keep working.
- Golden coverage grew from 13 to 29 states: every slide, the split pill, satellite pods, a toast with glow, the Light/Frosted themes, the expanded clock, flash, edge marquee and three fold frames (tab, midpoint, reveal bloom).
- `docs/port/live-qa.md`: the first live Plasma 6 Wayland session driven end-to-end by the agent (hover, wheel, right-click menu, notifications, toast click, pill transport, slide persistence).

### Documentation
- `docs/port/parity-ledger.md`: added an **Audit 2026-11-24** section that re-checked every previously corrected row against the tree — `NOTCH-05` (third-party wallpaper plugins), `SLIDE-03` (real `parec` peak meter), `SLIDE-08` (DRM sysfs fallback exists), `SYS-01` (tray retry/back-off), `SLIDE-04` (`NotificationClosed`/`replaces_id`/unread now wired) and `PKG-01` (release workflow present) upgraded to **Verified**, plus fresh wording for `NOTCH-03`, `SLIDE-12`, `SLIDE-13` and `CTRL-07` and a recounted status tally.
- `docs/port/known-gaps.md`: new living list of what the port does not do — file reference, user impact and workaround per entry — covering bitmap clipboard flavours, notification actions, blur-only backdrop, capture exclusion, hotkey binding, tray retry timing, `parec`/GPU limits and the unsigned-by-default release.
- `README.md`: corrected the Windows-reference crate claim (it is `#![cfg(target_os = "windows")]`, so it compiles as an empty crate on Linux and is still not covered by CI or buildable on Windows), removed the stale "equaliser wave is a placeholder" note, described what the installer and uninstaller actually write (LICENSE, AppStream metadata, six icon sizes, hook wiring), added a **Known Gaps** section with the measured 0.13–0.33 % idle CPU, and re-checked the feature counts (13 slides, 11 border effects plus Off — both already correct).
- `AGENTS.md`: same Windows-crate correction; test counts left untouched.

## [v0.6.1-linux.1] - 2026-11-20

Based on upstream Windows Venu `v0.6.1` (`imnakul/venu---Dynamic-Notch-for-Windows`).

### Added
- Native KDE Plasma 6 Wayland port (`crates/venu-platform-linux`, `crates/venu-core`, `crates/venu`) with `wlr-layer-shell` overlay, `ext_background_effect_v1` blur, `tiny-skia` + `cosmic-text` renderer, and `eframe`/`egui` Settings window.
- All 13 notch slides, 9 border effects, split pill, satellite pods, Edge Marquee border strips, and FlashScreen reminders.
- Linux desktop bridges: MPRIS2 media + PipeWire audio bars, `org.freedesktop.Notifications`, UPower battery, `sysinfo`/NVML stats, PipeWire/Plasma quick toggles, `arboard`/`wl-clipboard` clipboard history, `.ics` calendar sync, `ksni` tray icon, XDG autostart, and single-instance control IPC (`venu --toggle`, `venu --click-through`, `venu --settings`).
- Authenticated local webhook (`127.0.0.1:18923` with `0600` bearer token) + `0600` Unix agent socket, POSIX hook scripts (`scripts/notch-hooks/`), and `venu --setup-hooks [--dry-run|--remove]`.
- Multi-provider AI usage store, background `codexbar` poller (`Claude`, `Codex`, `Antigravity`, partial-error handling, 20s timeout, PII exclusion, stale retention), paginated notch cards (`paint_usage`), and Settings `AI Usage` configuration tab (`page_usage.rs`).
- Full English (`EN`) and Turkish (`TR`) localization (`crates/venu-core/src/i18n.rs`) across the notch, tray menu, right-click menu, date/reset countdowns, and all Settings pages.
- Fedora 44 RPM spec (`packaging/linux/venu.spec`), user-space installer (`packaging/linux/install.sh`, `uninstall.sh`), systemd user unit, and GitHub Actions CI + security audit workflow.
- Optional `settings-ui` Cargo feature and release LTO/strip optimizations.

### Security & Hardening
- Unified `0700` private directory enforcement (`runtime_dir`) across `venu-agent.sock`, `venu-webhook.token`, and `venu-control.sock` (including `/tmp/venu-<uid>/` fallback).
- Strict `xdg-open` target validation allowing only `http://`, `https://`, or a local path without control characters or a leading `-` (the check does not canonicalise or test existence; `window/helpers.rs` adds the path checks it needs).
- Deterministic `UPDATE_GOLDEN=1` golden render verification without modifying tracked PNGs during normal test runs.
