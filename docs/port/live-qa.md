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

## Round 2 — 2026-11-23 (after the first fix wave)

| # | Scenario | Expected | Observed | Verdict |
|---|---|---|---|---|
| N1 | `notify-test` over the control socket while the notch rests | A "Venu" test toast | "VENU — Bu bir test bildirimi…" appeared; `notify-clear` removed it and `notify-status` reported `monitor_connected=true, item_count=0` | **PASS** |
| N2 | Unlisted app notification (Thunderbird) | Toast (no allow-list filtering) | Toast appeared | **PASS** |
| N3 | Shelf tile right-click | Tile menu with open/copy/reveal/pin | Menu showed Varsayılan uygulamayla aç / Kopyala / Klasörde göster / Kaldır + global rows | **PASS** |
| N4 | Dark mode tile | Scheme flips and flips back | BreezeDark → BreezeLight → BreezeDark; no `kdialog` after the systemd `~/.config` fix | **PASS** |
| N5 | Audio wave | Moves with sound, rests when paused | Frame delta 6.1 px unmuted, 2.3 px muted, 0 px paused | **PASS** |
| N6 | Clipboard slide + `wl-copy` | The copied string appears; watch child stops when disabled | String listed under "PANO · 1"; `wl-paste --watch` gone after disabling | **PASS** |
| N7 | Fullscreen video playing | Notch suppressed, returns afterwards | Notch hidden while the video was fullscreen and expanded again when it closed | **PASS** |
| N8 | Tray | Exactly one StatusNotifierItem | One `org.kde.StatusNotifierItem-<pid>-1`; the duplicate from the platform bundle is gone | **PASS** |

Blocked in this round: hotkey "Bind…" (opens a portal consent dialog that needs a human), session lock/unlock (needs the user's password), HiDPI (single scale-1 output).

## Idle cost after the fix waves

60 s sample of the running service on the test machine (1920×1080, scale 1, one monitor):
`pid 540615 · CPU 0.333 % · RSS 91.5 MB · 44 threads` with the notch resting.
The usage poller runs `codexbar` on its interval, which dominates the average.

## Round 3 — 2026-11-23 (third fix wave)

| # | Scenario | Expected | Observed | Verdict |
|---|---|---|---|---|
| R1 | Open Settings from the control socket | egui window renders in Turkish | Sidebar (Genel, Görünüm, Slaytlar, Bildirim, Ekran/Kenar Şeridi, Kısa Yollar, Tema), checkboxes and sliders painted; closed cleanly | **PASS** |
| R2 | Enable click-through, then hover the pill | Notch must not open (input region is empty) | Frame delta 48 px ≈ noise; panel stayed collapsed | **PASS (known divergence)** |
| R3 | Disable click-through over the control socket, hover again | Panel opens | Frame delta 19.9 k px; panel expanded | **PASS** |
| R4 | Toggle click-through twice and read `config.json` | Runtime setting persisted | `true` then `false` written within the 700 ms debounce | **PASS** |
| R5 | Idle 60 s with the notch resting | Low CPU, stable memory | 0.333 % CPU, 91.5 MB RSS, 44 threads | **PASS** |
| R6 | Typography | Captions tracked, headings ExtraBold | Goldens encode the new metrics; live pill clock uses the 800 face | **PASS (golden-verified)** |

Unavailable in this round: hotkey "Bind…" (portal consent dialog needs a human), session lock/unlock (needs the password), HiDPI/multi-monitor (single scale-1 output), and a Windows reference render.

## Round 4 — 2026-11-23 (auto-retract tab)

Driven with the virtual pointer/keyboard harness (`uinput_inject`) plus one-shot KWin scripts for window
state; service was the release build of `da70269`+this feature, `hover_in_fullscreen = true`,
`near_windows = true`, margin 16 px, tab 144×8 px.

| # | Scenario | Expected | Observed | Verdict |
|---|---|---|---|---|
| A1 | A maximised editor covers the notch region | Fold to the tab | `fold=Covered amount=1.00`; the tab renders as a dark strip with an accent seam and a soft bloom | **PASS** |
| A2 | Hover the 8 px tab | Unfold and open | `fold=None amount=0.00 expand=1.00`; the panel is fully open over the window | **PASS** |
| A3 | Leave with the cursor | Close, then fold | Collapse after `collapse_delay_ms`, then `amount→1.00` | **PASS** |
| A4 | Cursor 26 px below the tab (inside the old pill) | Nothing: the tab is the whole input region | Top-strip pixels identical to the folded frame (`AE 0`), no hover | **PASS** |
| A5 | Right-click the folded tab | Reveal (not a menu squashed into the tab) | `amount=0.00 expand=1.00 menu=false` | **PASS** |
| A6 | Full-screen image (KWin script set `fullScreen`) | `Fold::Fullscreen`, reveal on hover | `fold=Fullscreen fs=true`, hover → `expand=1.00`, leave → folded again | **PASS** |
| A7 | Notification while folded | Open for the toast, then fold | Toast drawn at full size with the media pod; back to `amount=1.00` when it expired | **PASS** |
| A8 | `venu --toggle` over the control socket while folded | Opens | `expand=1.00` while `covered=true` | **PASS** |
| A9 | Silent mode (`hover_in_fullscreen=false`, full screen) | Fold, then empty the surface entirely | `hidden=true`, tab gone, no frames while idle | **PASS** |
| A10 | All windows minimised | Unfold back to the resting pill | `amount=0.00`, split pill drawn normally | **PASS** |
| A11 | Idle 60 s while folded | Low CPU | `0.283 %` CPU, `89.7 MB` RSS, 43 threads | **PASS** |
| A12 | Settings → Kontroller | EN/TR section with working controls | `KENDİNİ GERİ ÇEKME` with both triggers, distance 16 px, peek, animate, reduce-motion, tab 144×8 sliders and the explanatory note | **PASS** |

Notes: the animation itself is verified deterministically (three goldens at fold 0.15/0.5/1.0 plus the
renderer's half-squash test); frame-by-frame capture needs a screen recorder, which this session does not
have. A red "Music" strip seen at the top of the screen during testing was **not** Venu: it stayed on
screen with `venu.service` stopped.

## Round 5 — 2026-11-24 (fold damage / ghost pixels)

A user report showed the folded notch over a full-screen app with the media pod still floating at the
right of the tab and a frozen toast behind it. Reproduced with `spectacle` + a virtual pointer, then
measured against a "Venu stopped" baseline of the same desktop state (`pixels.py`: every pixel that
differs by more than 10/255 inside the top 140 rows).

| # | Scenario | Before | After |
|---|---|---|---|
| B1 | Full screen, notch folded | painted `x 887..1309`, `y 0..33` (tab + pod ghost) | painted `x 890..1031`, `y 0..9`, **0 px outside the tab** |
| B2 | A window placed over the notch (`frameGeometry 400,0,1100x600`), notch folded | pod ghost at `x 1222..1309` | painted `x 886..1033`, `y 0..10`, **0 px outside the tab** |
| B3 | Notification while folded | toast drawn, then **frozen on screen** (two frames 6 s apart byte-identical) | toast opens the notch (`diff 6579`, `4895` px outside the tab = the peek), and after 4.5 s only **12 px** differ from the pre-toast frame — the unread dot at `x 1020..1023` |
| B4 | Hover the tab | — | `diff 72713` (reveal), leaving returns to the tab (`diff 12` = the dot) |
| B5 | Folded, idle 20 s | — | `0.200 %` CPU |
| B6 | Unit/regression | 417 tests | **425 tests** (core 190, linux 187, golden 29, renderer 7, e2e 6, CLI 6), 29 goldens byte-identical |

Root cause: `draw()` damaged only the squashed silhouette. The pixmap is cleared every frame, but the
compositor keeps pixels it is not told to repaint, so anything painted before the fold (a pod, a toast)
stayed on screen. Two sub-cases: the pods leave the scene the moment the fold starts, so their rects
were gone from `frame_bounds`; and the notification store's expiry clock only advances while frames are
drawn, so a toast on a resting notch never expired (and held the notch open forever).

Fix: damage = the un-squashed frame reach ∪ the remembered resting reach (which still contains the
pods) ∪ the squashed silhouette ∪ the tab and its halo; a fold transition forces one full repaint;
fully folded frames paint only the tab; `toast_progress` is now stepped from the store (the pill grows
and shrinks, and the loop keeps drawing while a toast is up, which is what advances its clock).

## Round 6 — 2026-11-24 (feature completion pass: shelf, notifications, media, settings, packaging)

Automated gates re-run after the work landed; live interaction is called out per row.

| # | Scenario | Result |
|---|---|---|
| R6-1 | Unit/regression | **477 tests** pass (core 213, linux 216, golden 29, renderer 7, e2e 6, CLI 6); 29 golden PNGs byte-identical after the `paint/usage`, `window/damage` and `window/session_lock` splits. |
| R6-2 | Release smoke | `target/release/venu --smoke-secs 3` → `frames=162 elapsed=3.04s avg_fps=53.4`, exit 0; no `wl_data_device_manager` warning (KWin offers the global). |
| R6-3 | Idle soak (`scripts/soak.sh`, 20 s) | CPU min 0.00 / avg 0.17 / max 0.50 %, RSS growth 44 KiB, 44 threads → PASS. |
| R6-4 | Shelf drop delivery | **Not driven live**: the handler is registered and the URI parser has 6 tests, but a real Dolphin→layer-surface drag needs a manual pass. |
| R6-5 | Notification lifecycle | Verified against a stand-in D-Bus notification server: `Shown(id:500)` → replace with `replaces_id:500` updates one row → `Closed(500)` removes it. The machine's real `org.freedesktop.Notifications` was in a failed state during the session. |
| R6-6 | Media seek | Compile/unit/golden verified; the click-drag feel on a real Plasma session is still unverified. |
| R6-7 | Config export/import/reset | Unit-tested (round-trip, unknown keys, >1 MiB refusal, invalid JSON leaves config intact, reset keeps language); the rfd dialogs were not clicked by a human. |
| R6-8 | Packaging | `rpmspec -P`, `appstreamcli validate --no-net`, `desktop-file-validate`, `systemd-analyze verify`, `install.sh`/`uninstall.sh --dry-run` all exit 0. |

## Round 7 — 2026-11-24 (Now Playing seek bar, live)

Driven against the **installed** build (`~/.local/bin/venu`, service restarted by
`packaging/linux/install.sh --enable-service`), with Dragon Player playing a generated 60 s H.264-free
MP4 (`ffmpeg testsrc`, mpeg4) and the virtual pointer from `/tmp/opencode/inject`.

| # | Scenario | Observed |
|---|---|---|
| S7-1 | Expanded Now Playing, video playing | Timeline drawn with elapsed/total and a thumb; duration 60 s reported by MPRIS. |
| S7-2 | Click at 62 % of the track (global 1000, 220) | Playback jumped to ~37 s; `mpris:trackid` + `SetPosition` path used (`Position 37.3 s` after 1.3 s of playback). |
| S7-3 | Drag from 800 to 1100 on the track | Position followed the drag continuously (49 → 52 → 53 s), final `53.4 s`; no snap-back. |
| S7-4 | Hover the line | Track thickens from 3 px to 4.5 px and the thumb grows (hover state uses the same hit target). |
| S7-5 | Play/pause at the transport row (global 960, 250) | `Playing → Paused`; the earlier failed attempt used y = 229, which is outside the button's hit circle. |
| S7-6 | Track ends, timeline still visible | Seek target correctly disappears when MPRIS reports no length; clicking does nothing instead of guessing. |

Notes:
- The **previously installed binary predated the seek feature**, so testing through `~/.local/bin/venu` before
  this pass showed a drawn-but-dead timeline. `install.sh --enable-service` replaced it with the current build.
- `SetPosition` is preferred when the player publishes `mpris:trackid`; the relative `Seek` call remains the
  fallback. Rejections are logged as `[venu-media] seek rejected by <bus>`.
- Not tested in this round: Firefox/Chrome MPRIS bridges, HiDPI scale ≠ 1, and a player that reports a length
  but advertises `CanSeek = false`.
