# Known gaps

Living list of behaviour the Linux port does **not** implement, or implements differently from the
Windows build. It is the companion to [`parity-ledger.md`](parity-ledger.md): the ledger says how much
of upstream is covered, this file says exactly what a user (or a reviewer) should not expect.

**Last checked:** 2026-11-29, after the wallpaper video-preview resolver, the idle tray-registration wake and the multi-size RPM icon install. Every entry names the file that proves it, so a stale entry is falsifiable. When you fix one, delete the row and update the ledger; when you find a new one, add it with the same three columns.

How to read the columns:

- **Gap** — what is missing or different, with the code reference that proves it.
- **Impact** — what a user actually experiences.
- **Workaround** — the closest thing that exists today; "none" means there is no substitute.

## Wayland / protocol limits

| Area | Gap | Impact | Workaround |
|---|---|---|---|
| Screen-capture exclusion | `PlatformWindow::set_exclude_from_capture` is an empty body on Linux (`crates/venu-platform-linux/src/lib.rs:59`); the Windows build calls `SetWindowDisplayAffinity` (`venu-src/src/notch/backdrop.rs:268`). | Screenshots and screen recordings made by other apps include the notch. | None on Wayland. Hiding the notch (`--click-through` plus folding it, or quitting) is the only way to keep it out of a capture. |
| Global hotkeys | Binding requires an explicit Settings **Bind…** press: startup only creates a portal session and lists existing bindings (`crates/venu-platform-linux/src/hotkeys.rs:1-18`), and `BindShortcuts` is only called from `service_bind_request` (`:343`, call at `:398`). `KGlobalAccel.doRegister` does not exist on Plasma 6.8. | A fresh install has no global shortcuts until the user either presses Bind or configures them by hand. A headless/automation setup cannot bind at all without a human at the dialog. | KDE System Settings → Keyboard → Shortcuts → Custom Shortcuts pointing at `venu --toggle` / `venu --click-through` (or the `.desktop` actions), which signal the running instance over `$XDG_RUNTIME_DIR/venu-control.sock`. |
| Closed-surface modifier triggers | While the notch is closed the surface uses `KeyboardInteractivity::None`, so `wl_keyboard.modifiers` never arrives (`crates/venu-platform-linux/src/window/keyboard.rs`, annotated in `gui/control_pages.rs`). | `Ctrl+Click`, `Alt+Click` and `Shift+Click` cannot open the notch from the closed pill. | Use `MiddleClick` / `BackButton` / `ForwardButton` (they arrive over `wl_pointer`), or a Global Shortcut. |
| Click outside to close | A layer-shell surface never receives the outside click; there is no protocol for it. | The panel stays open until `Esc`, the pointer leaves (if `close_on_leave` is on), or another dismissal trigger fires. | `Esc`, the leave delay, or clicking the notch's own close affordance. |
| Drag-ignore while dragging a foreign window | Only local button presses can be tracked (`CTRL-03` in the ledger). | The notch can open under the cursor during another app's drag-and-drop or window drag. | None; this is the accepted Wayland boundary. |
| Compositor-dependent backdrop | Blur is a request to KWin through `ext_background_effect_v1`, gated on the theme (`crates/venu-platform-linux/src/window/layer.rs:325`). There is no desktop capture: no `ext_image_copy_capture`, no portal Screenshot, and `blur_downscale` (`crates/venu-core/src/notch/theme.rs`) is a config value nothing reads. | On a compositor without `ext_background_effect_v1` the glass themes are flat translucency, not blur. Blur strength is not tunable. | Choose `Dark`/`Light`/`Transparent` if the flat look is preferred; nothing else changes the blur. |

## Shelf and clipboard

| Area | Gap | Impact | Workaround |
|---|---|---|---|
| Shelf `reveal` needs a FileManager1 service | `reveal` calls `org.freedesktop.FileManager1.ShowItems` and falls back to opening the parent folder when the service is absent (`crates/venu-platform-linux/src/window/helpers.rs:118`). | On a desktop without a FileManager1 implementation the file is not preselected. | Look for the file in the opened folder. |
| No bitmap / PNG clipboard flavours | Upstream writes `CF_HDROP` plus `CF_DIB` and a registered `PNG` format when copying a file (`venu-src/src/notch/clipboard.rs:430-460`); the port writes `text/uri-list` for a file copy and text for the history, with no bitmap flavour. | Copying an image file pastes as a file, not as an image, into an editor or chat app. | Copy the image from the app that owns it. |
| Clipboard depends on `wl-clipboard` | `arboard` has no Wayland backend, so reads and writes fall back to the `wl-paste` / `wl-copy` binaries (a `Recommends:`, polled at 1 Hz on the UI thread). | Without `wl-clipboard` the Clipboard slide is inert. | `sudo dnf install wl-clipboard`. |

## Notifications

| Area | Gap | Impact | Workaround |
|---|---|---|---|
| Notification actions are ignored | The `Notify` signature binds `_actions` and nothing else in the tree reads it (`crates/venu-platform-linux/src/notifications.rs:227`). | Action buttons on a Freedesktop notification can never be pressed from inside the notch; the detail view only acknowledges and dismisses. | Act in the source application. Upstream's Windows toasts have no actions either, so this is an unwired Linux extra rather than a parity regression. |
| Settings "test / clear" act on the overlay process | They go through the control socket (`notify-test`, `notify-clear`, `notify-status`), not on in-process state. | A test toast appears only when the overlay is running and reachable; the Settings window cannot clear its own copy of anything. | Start the overlay (`venu`) first; the status row reports whether the monitor is connected. |

Closed notifications and replacements are handled: `NotificationClosed` withdraws the row
(`crates/venu-platform-linux/src/notifications.rs:36`, applied through
`crates/venu-core/src/notch/notify.rs:433`), `replaces_id` updates the existing row, and opening the
Notifications slide clears the unread dot (`crates/venu-platform-linux/src/window/mod.rs:967-981`).

## Media, stats, wallpaper

| Area | Gap | Impact | Workaround |
|---|---|---|---|
| Audio meter needs `parec` | The wave is backed by a long-lived `parec` capture (`crates/venu-platform-linux/src/audio.rs:108`); a missing binary, unsupported device or refused thread yields `None`. | Without `parec` (pipewire-pulse / pulseaudio-utils) the bars rest at zero even with sound playing. | Install `pipewire-pulse` (or `pulseaudio-utils`). |
| GPU is one whole-device figure | NVML first, then `/sys/class/drm/*/device/gpu_busy_percent` (`crates/venu-platform-linux/src/stats.rs:16`, `:63`). Intel iGPUs expose no such file. | The Stats slide shows device utilisation, not upstream's "busiest engine"; Intel-only machines show no GPU row. | None for Intel; NVIDIA and AMD report correctly. |
| Video wallpapers without a still preview yield no accent | `LastVideo=` still resolves to a video file, but `resolve_wallpaper_path` (`crates/venu-platform-linux/src/wallpaper.rs:264`) no longer passes it to `image::open`: an extension in `VIDEO_EXTENSIONS` (`:18`, case-insensitive) goes through `video_preview_image` (`:377`), which returns the sibling image with the same stem (`clip.mp4` → `clip.png`, preference order `PREVIEW_IMAGE_EXTENSIONS` at `:21`, matched case-insensitively by `sibling_preview` at `:387`) or else the largest image in the same directory (`largest_image_in_dir` at `:338`), and `None` cleanly when that directory holds no image. Decoding a frame from the raw video remains unsupported. Tests: `resolves_video_wallpaper_to_matching_stem_preview`, `resolves_video_wallpaper_to_largest_directory_image_without_stem_match`, `video_wallpaper_without_any_preview_resolves_to_none`, `last_video_entry_never_resolves_to_the_video_file`. | A video desktop that ships no preview image keeps the previous accent colour; when a preview exists the accent follows that still, not a moving frame. | Ship a PNG/JPG preview next to the video (same stem preferred), or use a static or slideshow wallpaper. |

## Session and tray

| Area | Gap | Impact | Workaround |
|---|---|---|---|
| Tray late registration is not live-verified | The mechanism exists: `LinuxTrayIcon::ensure_registered` (`crates/venu-platform-linux/src/tray.rs:261`) retries with 2 s → 30 s backoff, driven by `poll_action` (`:321`); `needs_registration` (`:313`) reports the missing handle, and `sync_wake_enabled` (`crates/venu-platform-linux/src/window/mod.rs:971`) keeps the 1 s wake thread armed while the tray has no handle (at startup, after every platform poll `:1189-1192`, and on config reload `:1344`). What is missing is a live observation: nobody has yet started venu before plasmashell on a real session and watched the icon appear late. Tests: `needs_registration_is_true_before_the_first_registration`, `retry_schedule_gates_attempts_and_resets_after_success`, `retry_delay_doubles_and_caps`. | Nothing visible if the mechanism works; if a given plasmashell version defeats it, the icon stays absent with no other symptom. | Restart `venu.service` if the icon never appears, and keep the session log so the retry timing can be checked. |
| Silent mode hides the notch completely | With `input.hover_in_fullscreen = false`, a full-screen app folds the notch and then empties the surface entirely (`window/mod.rs:1625`: `hidden = fold.hidden && view.amount >= 0.995`). | The notch is invisible and cannot be hovered back while the full-screen app keeps the screen; this is intentional ("silent screen"), matching the documented `hover_in_fullscreen = false` behaviour. | Hover cannot help here by design. Leave the setting on (the default) if the tab should stay reachable, or use a Global Shortcut / `venu --toggle` from a terminal. |

## Packaging and release

| Area | Gap | Impact | Workaround |
|---|---|---|---|
| Releases are unsigned by default | `.github/workflows/release.yml` builds the RPM and a binary tarball and publishes `SHA256SUMS`, and it only signs the assets when the repository secrets `GPG_PRIVATE_KEY` (and optionally `GPG_PASSPHRASE`) are set; its own comment says so. | Without those secrets a downloaded RPM or tarball has no detached signature to verify, only the checksum file. | Verify with `sha256sum -c SHA256SUMS`, or build locally from a reviewed commit (`cargo build --release -p venu` + `packaging/linux/install.sh`, or `rpmbuild -bb packaging/linux/venu.spec`). |

The single-icon RPM gap closed on 2026-11-29: `packaging/linux/venu.spec:69` installs the 512 px source,
`venu.spec:76-91` derives 256/128/64/48/32 whenever `magick` or `convert` is on the build host, and a host
without ImageMagick still builds with the single 512x512 icon; `%files` globs
`hicolor/*/apps/venu.png` (`:128`) so both branches package. ImageMagick is deliberately not a
`BuildRequires`.

## Documentation

| Area | Gap | Impact | Workaround |
|---|---|---|---|
| Live-QA round 1 W-06 | `live-qa.md` records the startup log at `~/.local/share/Venu/startup.log` (capital V) as a known gap. It now writes `~/.local/share/venu/startup.log` (`crates/venu-core/src/startup_log.rs:59`). | Only a stale line in a dated report; no user impact. | The round-1 table is left as the historical record. |
