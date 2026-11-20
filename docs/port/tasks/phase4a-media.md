# Task: Phase 4a – Linux MPRIS2 Media Provider (`media.rs`)

Working directory: `/home/efe/project/deneme`
Reference files:
- `crates/venu-core/src/platform.rs` (`MediaProvider`, `MediaSnapshot`, `ImageData`)
- `venu-src/src/notch/media.rs` (for exact snapshot semantics, album art handling, track change behavior)

## Environment rules
- Always use `--offline` for `cargo` commands.
- **IMPORTANT (parallel workers):** Do NOT modify `Cargo.toml`, `lib.rs`, or `window.rs`! Only create/edit `crates/venu-platform-linux/src/media.rs` (with `#[cfg(test)] mod tests` inside it). A merge step will wire `mod media;` and dependencies afterwards.
- Available crates (all cached): `zbus = "5.19.0"`, `image = "0.25"`, `ureq = "2"`.

## Steps
1. Read `venu-src/src/notch/media.rs` and `crates/venu-core/src/platform.rs`.
2. Create `crates/venu-platform-linux/src/media.rs` implementing `LinuxMediaProvider` (`impl MediaProvider`):
   - Background thread polling/listening on D-Bus (`zbus::blocking::Connection::session()`) for active `org.mpris.MediaPlayer2.*` players.
   - Prioritize `Playing` players over `Paused` ones, extracting `Metadata` (`xesam:title`, `xesam:artist`, `xesam:album`, `mpris:artUrl`, `mpris:length`), `PlaybackStatus`, `Position`.
   - Decode `mpris:artUrl` (`file://` path, `http(s)://` via `ureq`, or `data:image/...;base64,`) into `Option<ImageData>` (capped/resized cleanly if huge) and cache by URL so artwork is not re-decoded every tick.
   - Implement `play_pause()`, `next_track()`, `prev_track()` calling `org.mpris.MediaPlayer2.Player.{PlayPause,Next,Previous}` on the active bus name.
   - Expose `pub fn artwork(&self) -> Option<ImageData>` so `window.rs` can pass it into `Painter`.
3. Include unit tests in `media.rs` testing metadata parsing, player priority (`Playing` > `Paused`), and `file://` artwork loading (using a tiny generated PNG in `/tmp`).
4. Write a short note in `docs/port/phase4a-media-report.md` listing the exact `Cargo.toml` deps needed (if any beyond `zbus`, `image`, `ureq`) and what was verified.
