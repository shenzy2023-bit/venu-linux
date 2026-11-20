# Spike 3 Report – Click-Through, Fullscreen Suppression, Multi-Monitor, and Idle Cost

**Environment:** Fedora 44, KDE Plasma 6.8.2 (KWin Wayland), `layer-notch` (`smithay-client-toolkit 0.21.1`, `tiny-skia 0.12.0`, `wayland-protocols 0.32.13`, `zbus 5.19.0`).

## Summary of Code Changes (`spikes/layer-notch`)
- [`src/outputs.rs`](../../../spikes/layer-notch/src/outputs.rs): Added `list_outputs` and `find_output` using `OutputState` (`wl_output` / `zxdg_output_manager_v1`) to report output name, logical position, logical size, and scale, and to select a target `WlOutput` by name.
- [`src/fullscreen.rs`](../../../spikes/layer-notch/src/fullscreen.rs): Added `fullscreen_active(output: &str) -> bool` using `org.kde.kwin.Scripting` D-Bus (`loadScript` -> `run` -> `callDBus` callback to a temporary `zbus` object on our unique bus name -> `unloadScript`).
- [`src/main.rs`](../../../spikes/layer-notch/src/main.rs): Added `--static` (single draw on configure, no animation, no `wl_surface.frame` callbacks), `--list-outputs`, `--output <NAME>`, and `--watch-fullscreen <SECS>` flags.
- [`src/bin/backdrop.rs`](../../../spikes/layer-notch/src/bin/backdrop.rs): Added `PointerHandler` event logging (`Enter`, `Leave`, `Press`, `Release`), `--windowed` flag, `f` key fullscreen toggle (`set_fullscreen` / `unset_fullscreen`), and `window.commit()` on non-resizing `configure` events.

---

## 1. Click-Through
- **Method:**
  1. Checked KWin D-Bus (`org.kde.KWin /KWin`, `/Scripting`): no unprivileged fake-input D-Bus method is exposed (`org_kde_kwin_fake_input` is a restricted Wayland global).
  2. Checked `/dev/uinput`: `ydotool` is not installed, but `/dev/uinput` is writable without `sudo` for the active seat user (`crw-rw----+ 1 root root`). Used a virtual `EV_ABS` + `BTN_LEFT` `uinput` device to inject real clicks at `(960, 17)` (inside the `188x34` pill) and `(960, 60)` (inside the `420x120` layer surface, outside the pill) while `backdrop` (fullscreen) and `layer-notch --output HDMI-A-1 --static` were running.
- **Result:** **Verified.** Click at `(960, 17)` hit `layer-notch` (`(209.5, 16.984375)` in surface-local coords) and did not reach `backdrop`. Click at `(960, 60)` passed through `layer-notch`'s transparent surface area and was received by `backdrop` (`(959.5, 59.9453125)`).
- **Evidence:**
  ```text
  === NOTCH LOG ===
  input_region applied: 14 rects, surface=420x120, pill=(116,0)..(304,34) flare=16 r_bot=17
  Pointer entered @(209.5, 16.984375)
  Press 110 @ (209.5, 16.984375)
  Release 110 @ (209.5, 16.984375)
  Pointer left
  === BACKDROP LOG ===
  backdrop drawn 1920x1080
  backdrop pointer Enter @(1345.5390625, 608.4765625)
  backdrop pointer Leave
  backdrop pointer Enter @(959.5, 59.9453125)
  backdrop pointer Press 110 @(959.5, 59.9453125)
  backdrop pointer Release 110 @(959.5, 59.9453125)
  ```
- **Limitation:** Tested with a single `EV_ABS` virtual pointer on a 1920x1080 single-monitor layout; boundary clicks within 1px of the 14-rect scanline edge were not swept.

---

## 2. Fullscreen Detection
- **Method:** `org.kde.kwin.Scripting` D-Bus (`workspace.activeWindow.fullScreen` and `workspace.activeWindow.output.name`) with `callDBus` reporting back to a temporary `org.venu.FsProbe` D-Bus object on the client's unique connection name (`fullscreen_active(output: &str) -> bool`). (Note: `ext_foreign_toplevel_list_v1` is not advertised by KWin 6.8.2; `org_kde_plasma_window_management` v21 is advertised but is KDE-specific and typically restricted without `.desktop` privileges.)
- **Result:** **Verified.** `fullscreen_active("HDMI-A-1")` flipped `true -> false -> true` as `backdrop` toggled between fullscreen and windowed via `KEY_F`.
- **Evidence:**
  ```text
  === WATCH LOG ===
  watching fullscreen_active("HDMI-A-1") for 7s...
  t=0.00s fullscreen_active("HDMI-A-1") = true
  t=1.51s fullscreen_active("HDMI-A-1") = false
  t=3.62s fullscreen_active("HDMI-A-1") = true
  === BACKDROP LOG ===
  backdrop drawn 1920x1080
  backdrop pointer Enter @(1227.2890625, 573.14453125)
  backdrop: unset_fullscreen
  backdrop: set_fullscreen
  ```
- **Limitation:** Loading/running/unloading a temporary KWin script per poll has noticeable D-Bus + JS overhead; in production, a persistent KWin script listening to `workspace.windowActivated` / `fullScreenChanged` signals and pushing D-Bus signals would avoid per-poll script loading. Also depends on `DBUS_SESSION_BUS_ADDRESS` and KDE Plasma/KWin.

---

## 3. Multi-Monitor
- **Method:** Enumerated outputs after Wayland registry roundtrips via `OutputState` (`wl_output` + `zxdg_output_manager_v1`) in `outputs::list_outputs` and selected the target `WlOutput` by name in `outputs::find_output` passed to `layer_shell.create_layer_surface`.
- **Result:** Machine has **1 output** (`HDMI-A-1`, `0,0`, `1920x1080`, `scale=1`). Placement on `"HDMI-A-1"` by name succeeded.
- **Evidence:**
  ```text
  outputs (1):
    name="HDMI-A-1" pos=Some((0, 0)) size=Some((1920, 1080)) scale=1
  placing notch on output "HDMI-A-1"
  ```
- **Limitation:** This machine has only 1 connected output, so **multi-output placement (2+ monitors, differing scales/positions) is untested**.

---

## 4. Idle Cost
- **Method:** Ran `layer-notch --output HDMI-A-1 --static` (renders once on initial `configure`, no animation dot, no `wl_surface.frame` callbacks). Sampled `utime` + `stime` from `/proc/<pid>/stat` over 20.002 s (`pidstat` is not installed).
- **Result:** **0.0000% CPU** (`0` user ticks, `0` kernel ticks over `20.002s` at `CLK_TCK=100`).
- **Evidence:**
  ```text
  elapsed=20.002s clk_tck=100 utime_ticks=0 stime_ticks=0 cpu_time=0.0000s cpu_pct=0.0000%
  ```
- **Limitation:** Measures only the `layer-notch` client process CPU time while idle in `blocking_dispatch`; compositor (`kwin_wayland`) blur/compositing cost is not included (though no new frames are submitted while static).

---

## NOT Verified
- **Multi-output placement on 2+ monitors:** Only 1 output (`HDMI-A-1`) is present on this machine; placing the notch on a secondary monitor or across differing `scale` factors is untested.
- **HiDPI (`scale > 1`) input/blur coordinates:** Only `scale=1` was available on `HDMI-A-1`.
- **Subpixel/1px boundary sweep of the pill `wl_region`:** Click-through was tested at `(960, 17)` (pill center) and `(960, 60)` (26px below pill), not along every curved shoulder/corner edge.
- **Unprivileged `org_kde_plasma_window_management` binding:** Not tested, as `org.kde.kwin.Scripting` D-Bus already worked cleanly for `fullscreen_active`.
