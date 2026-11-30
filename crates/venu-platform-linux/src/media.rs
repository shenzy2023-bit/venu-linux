//! Linux MPRIS2 media session provider (`org.mpris.MediaPlayer2.*`).
//!
//! Runs a dedicated background thread polling D-Bus for active MPRIS2 players,
//! prioritizes `Playing` players over `Paused` ones, decodes and caches album
//! artwork (`file://`, `http(s)://`, `data:image/...;base64,`), and dispatches
//! transport controls (`PlayPause`, `Next`, `Previous`) without blocking the
//! Wayland UI thread.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use image::imageops::FilterType;
use image::GenericImageView;
use venu_core::platform::{ImageData, MediaProvider, MediaSnapshot};
use zbus::zvariant::{Dict, OwnedValue, Value};

const POLL_INTERVAL: Duration = Duration::from_millis(900);
const HTTP_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_ART_BYTES: usize = 8 * 1024 * 1024;
const MAX_ART_DIM: u32 = 512;

const DBUS_DEST: &str = "org.freedesktop.DBus";
const DBUS_PATH: &str = "/org/freedesktop/DBus";
const DBUS_IFACE: &str = "org.freedesktop.DBus";
const DBUS_PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";

const MPRIS_PREFIX: &str = "org.mpris.MediaPlayer2.";
const MPRIS_PATH: &str = "/org/mpris/MediaPlayer2";
const MPRIS_PLAYER_IFACE: &str = "org.mpris.MediaPlayer2.Player";

#[derive(Debug, Clone)]
enum MediaCommand {
    PlayPause,
    Next,
    Previous,
    Stop,
    /// Jump to an absolute position in the current track, in seconds.
    ///
    /// MPRIS has both an absolute `SetPosition(trackid, position)` and a
    /// relative `Seek(offset)`. The absolute call is preferred when the player
    /// published a track id (it cannot drift while playing); the relative one
    /// is the fallback for players that only implement `Seek`.
    SeekTo {
        track_id: Option<String>,
        position_micros: i64,
        offset_micros: i64,
    },
}

#[derive(Debug, Clone, Default)]
struct MediaState {
    snapshot: MediaSnapshot,
    artwork: Option<ImageData>,
    art_generation: u64,
    active_bus: Option<String>,
    /// `mpris:trackid` of the active track, needed for `SetPosition`.
    track_id: Option<String>,
}

/// Linux MPRIS2 implementation of [`MediaProvider`].
pub struct LinuxMediaProvider {
    state: Arc<RwLock<MediaState>>,
    tx: Sender<MediaCommand>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl LinuxMediaProvider {
    /// Spawns the background MPRIS2 D-Bus poller thread.
    pub fn new() -> Self {
        let state = Arc::new(RwLock::new(MediaState::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();

        let state_bg = Arc::clone(&state);
        let stop_bg = Arc::clone(&stop);

        let handle = thread::Builder::new()
            .name("venu-mpris".to_string())
            .spawn(move || run_mpris_loop(state_bg, stop_bg, rx))
            .ok();

        Self {
            state,
            tx,
            stop,
            handle,
        }
    }

    /// Returns the decoded RGBA8 album artwork for the active track, if any.
    pub fn artwork(&self) -> Option<ImageData> {
        self.state.read().ok().and_then(|s| s.artwork.clone())
    }

    /// Returns a monotonic counter incremented whenever the cached artwork changes.
    pub fn art_generation(&self) -> u64 {
        self.state.read().map(|s| s.art_generation).unwrap_or(0)
    }
}

impl Default for LinuxMediaProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for LinuxMediaProvider {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.tx.send(MediaCommand::Stop);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl MediaProvider for LinuxMediaProvider {
    fn snapshot(&self) -> MediaSnapshot {
        self.state
            .read()
            .map(|s| s.snapshot.clone())
            .unwrap_or_default()
    }

    fn play_pause(&mut self) {
        let _ = self.tx.send(MediaCommand::PlayPause);
    }

    fn next_track(&mut self) {
        let _ = self.tx.send(MediaCommand::Next);
    }

    fn prev_track(&mut self) {
        let _ = self.tx.send(MediaCommand::Previous);
    }

    fn set_position_secs(&mut self, secs: u64) {
        // The offset has to be measured before the snapshot moves, or a drag
        // would keep asking for the same "distance from where we already are".
        let Ok(mut guard) = self.state.write() else {
            return;
        };
        let target = seek_target_secs(secs, guard.snapshot.duration_secs);
        let Some(offset) = seek_offset_micros(target, guard.snapshot.position_secs) else {
            return;
        };
        let track_id = guard.track_id.clone().filter(|id| !id.is_empty());
        // Move the snapshot too: the poll only catches up every ~0.9 s, and a
        // thumb that snaps back to where it was reads as a failed seek. The
        // next poll overwrites this with the player's real position.
        guard.snapshot.position_secs = target;
        drop(guard);
        let _ = self.tx.send(MediaCommand::SeekTo {
            track_id,
            position_micros: seconds_to_micros(target),
            offset_micros: offset,
        });
    }
}

fn run_mpris_loop(
    state: Arc<RwLock<MediaState>>,
    stop: Arc<AtomicBool>,
    rx: Receiver<MediaCommand>,
) {
    let Ok(conn) = zbus::blocking::Connection::session() else {
        return;
    };

    let mut art_cache = ArtCache::default();

    while !stop.load(Ordering::Relaxed) {
        poll_once(&conn, &state, &mut art_cache);

        match rx.recv_timeout(POLL_INTERVAL) {
            Ok(MediaCommand::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(cmd) => handle_command(&conn, &state, cmd),
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

/// Run one queued command against the active player, if there is one.
fn handle_command(
    conn: &zbus::blocking::Connection,
    state: &Arc<RwLock<MediaState>>,
    cmd: MediaCommand,
) {
    let Some(bus_name) = state.read().ok().and_then(|guard| guard.active_bus.clone()) else {
        return;
    };

    match cmd {
        MediaCommand::SeekTo {
            track_id,
            position_micros,
            offset_micros,
        } => seek(
            conn,
            bus_name.as_str(),
            track_id.as_deref(),
            position_micros,
            offset_micros,
        ),
        other => send_transport_command(conn, &bus_name, other),
    }
}

/// Seek the active player.
///
/// `SetPosition` is absolute and therefore immune to the position drifting
/// between the click and the call; it needs the track id the player published
/// in `mpris:trackid`. Players that do not implement it (some browser MPRIS
/// bridges) still get the relative `Seek` fallback. Failures are logged once
/// rather than swallowed, so a player that advertises `CanSeek` but rejects
/// both calls is diagnosable in the journal.
fn seek(
    conn: &zbus::blocking::Connection,
    bus_name: &str,
    track_id: Option<&str>,
    position_micros: i64,
    offset_micros: i64,
) {
    let Ok(proxy) = zbus::blocking::Proxy::new(conn, bus_name, MPRIS_PATH, MPRIS_PLAYER_IFACE)
    else {
        return;
    };
    let mut set_position_error = None;
    if let Some(track_id) = track_id {
        if let Ok(path) = zbus::zvariant::ObjectPath::try_from(track_id) {
            let result: zbus::Result<()> = proxy.call("SetPosition", &(path, position_micros));
            match result {
                Ok(()) => return,
                Err(err) => set_position_error = Some(err.to_string()),
            }
        }
    }
    let result: zbus::Result<()> = proxy.call("Seek", &(offset_micros,));
    if let Err(err) = result {
        match set_position_error {
            Some(first) => eprintln!(
                "[venu-media] seek rejected by {bus_name}: SetPosition: {first}; Seek: {err}"
            ),
            None => eprintln!("[venu-media] seek rejected by {bus_name}: {err}"),
        }
    }
}

/// Seconds to MPRIS microseconds, saturating instead of wrapping.
fn seconds_to_micros(secs: u64) -> i64 {
    i64::try_from(secs)
        .unwrap_or(i64::MAX)
        .saturating_mul(1_000_000)
}

/// Where a seek request lands: clamped to the track when its length is known,
/// left alone when the player never reported one.
fn seek_target_secs(target_secs: u64, duration_secs: u64) -> u64 {
    if duration_secs > 0 {
        target_secs.min(duration_secs)
    } else {
        target_secs
    }
}

/// The offset that takes the player from `position_secs` to `target_secs`, in
/// microseconds.
///
/// `None` means the target is where the track already is, so a drag that ends
/// on the spot it started costs no D-Bus round trip.
fn seek_offset_micros(target_secs: u64, position_secs: u64) -> Option<i64> {
    let target = i64::try_from(target_secs).unwrap_or(i64::MAX);
    let position = i64::try_from(position_secs).unwrap_or(i64::MAX);
    let offset = target.saturating_sub(position);
    (offset != 0).then(|| offset.saturating_mul(1_000_000))
}

fn send_transport_command(conn: &zbus::blocking::Connection, bus_name: &str, cmd: MediaCommand) {
    let method = match cmd {
        MediaCommand::PlayPause => "PlayPause",
        MediaCommand::Next => "Next",
        MediaCommand::Previous => "Previous",
        // Seeking carries an offset measured at request time, so it never
        // reaches this direct-call path.
        MediaCommand::Stop | MediaCommand::SeekTo { .. } => return,
    };

    if let Ok(proxy) = zbus::blocking::Proxy::new(conn, bus_name, MPRIS_PATH, MPRIS_PLAYER_IFACE) {
        let _: zbus::Result<()> = proxy.call(method, &());
    }
}

fn poll_once(
    conn: &zbus::blocking::Connection,
    state: &Arc<RwLock<MediaState>>,
    art_cache: &mut ArtCache,
) {
    let players = collect_players(conn);
    let Some(best) = select_best_player(players) else {
        art_cache.clear();
        if let Ok(mut guard) = state.write() {
            guard.snapshot = MediaSnapshot::default();
            guard.artwork = None;
            guard.active_bus = None;
            guard.track_id = None;
        }
        return;
    };

    let art_changed = art_cache.last_url != best.art_url;
    let artwork = art_cache.get_or_load(&best.art_url);

    let snapshot = MediaSnapshot {
        title: best.title,
        artist: best.artist,
        album: best.album,
        is_playing: best.status == "Playing",
        has_session: true,
        position_secs: best.position_secs,
        duration_secs: best.duration_secs,
    };

    if let Ok(mut guard) = state.write() {
        guard.snapshot = snapshot;
        guard.artwork = artwork;
        if art_changed {
            guard.art_generation = guard.art_generation.wrapping_add(1);
        }
        guard.track_id = (!best.track_id.is_empty()).then(|| best.track_id.clone());
        guard.active_bus = Some(best.bus_name);
    }
}

fn collect_players(conn: &zbus::blocking::Connection) -> Vec<PlayerInfo> {
    let Ok(dbus) = zbus::blocking::Proxy::new(conn, DBUS_DEST, DBUS_PATH, DBUS_IFACE) else {
        return Vec::new();
    };
    let Ok(names) = dbus.call::<_, _, Vec<String>>("ListNames", &()) else {
        return Vec::new();
    };

    let mut players = Vec::new();
    for name in names {
        if !name.starts_with(MPRIS_PREFIX) {
            continue;
        }
        if let Some(info) = query_player(conn, &name) {
            players.push(info);
        }
    }
    players
}

fn query_player(conn: &zbus::blocking::Connection, bus_name: &str) -> Option<PlayerInfo> {
    let proxy = zbus::blocking::Proxy::new(conn, bus_name, MPRIS_PATH, DBUS_PROPS_IFACE).ok()?;
    let mut props: HashMap<String, OwnedValue> =
        proxy.call("GetAll", &(MPRIS_PLAYER_IFACE,)).ok()?;

    // Some players omit Position from GetAll or only serve it via Get.
    if !props.contains_key("Position") {
        if let Ok(pos) = proxy.call::<_, _, OwnedValue>("Get", &(MPRIS_PLAYER_IFACE, "Position")) {
            props.insert("Position".to_string(), pos);
        }
    }

    Some(parse_player_properties(bus_name, &props))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PlayerInfo {
    bus_name: String,
    status: String,
    title: String,
    artist: String,
    album: String,
    art_url: String,
    track_id: String,
    position_secs: u64,
    duration_secs: u64,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct ParsedMetadata {
    title: String,
    artist: String,
    album: String,
    art_url: String,
    track_id: String,
    duration_secs: u64,
}

fn parse_player_properties(bus_name: &str, props: &HashMap<String, OwnedValue>) -> PlayerInfo {
    let status = props
        .get("PlaybackStatus")
        .and_then(|v| value_as_str(v))
        .unwrap_or_default()
        .to_string();

    let meta = props
        .get("Metadata")
        .and_then(|v| value_as_dict(v))
        .map(parse_metadata)
        .unwrap_or_default();

    let raw_pos_micros = props
        .get("Position")
        .and_then(|v| value_as_i64(v))
        .unwrap_or(0)
        .max(0) as u64;
    let mut position_secs = raw_pos_micros / 1_000_000;
    if meta.duration_secs > 0 && position_secs > meta.duration_secs {
        position_secs = meta.duration_secs;
    }

    PlayerInfo {
        bus_name: bus_name.to_string(),
        status,
        title: meta.title,
        artist: meta.artist,
        album: meta.album,
        art_url: meta.art_url,
        track_id: meta.track_id,
        position_secs,
        duration_secs: meta.duration_secs,
    }
}

fn parse_metadata(dict: &Dict<'_, '_>) -> ParsedMetadata {
    let mut meta = ParsedMetadata::default();
    for (k, v) in dict.iter() {
        let Some(key) = value_as_str(k) else {
            continue;
        };
        match key {
            "xesam:title" => {
                if let Some(s) = value_as_str(v) {
                    meta.title = s.to_string();
                }
            }
            "xesam:artist" => {
                let artists = value_as_string_list(v);
                if !artists.is_empty() {
                    meta.artist = artists.join(", ");
                }
            }
            "xesam:album" => {
                if let Some(s) = value_as_str(v) {
                    meta.album = s.to_string();
                }
            }
            "mpris:artUrl" => {
                if let Some(s) = value_as_str(v) {
                    meta.art_url = s.to_string();
                }
            }
            "mpris:length" => {
                if let Some(micros) = value_as_i64(v) {
                    meta.duration_secs = (micros.max(0) as u64) / 1_000_000;
                }
            }
            "mpris:trackid" => {
                if let Value::ObjectPath(path) = unwrap_value(v) {
                    meta.track_id = path.as_str().to_owned();
                }
            }
            _ => {}
        }
    }
    meta
}

fn status_priority(status: &str) -> u8 {
    match status {
        "Playing" => 3,
        "Paused" => 2,
        "Stopped" => 1,
        _ => 0,
    }
}

fn select_best_player(players: Vec<PlayerInfo>) -> Option<PlayerInfo> {
    let best = players
        .into_iter()
        .max_by_key(|p| (status_priority(&p.status), !p.title.is_empty()))?;

    if status_priority(&best.status) <= 1 && best.title.is_empty() {
        return None;
    }

    Some(best)
}

fn unwrap_value<'a>(mut v: &'a Value<'a>) -> &'a Value<'a> {
    while let Value::Value(inner) = v {
        v = inner.as_ref();
    }
    v
}

fn value_as_str<'a>(v: &'a Value<'a>) -> Option<&'a str> {
    match unwrap_value(v) {
        Value::Str(s) => Some(s.as_str()),
        _ => None,
    }
}

fn value_as_i64(v: &Value<'_>) -> Option<i64> {
    match unwrap_value(v) {
        Value::I64(n) => Some(*n),
        Value::U64(n) => Some((*n).min(i64::MAX as u64) as i64),
        Value::I32(n) => Some(*n as i64),
        Value::U32(n) => Some(*n as i64),
        _ => None,
    }
}

fn value_as_dict<'a>(v: &'a Value<'a>) -> Option<&'a Dict<'a, 'a>> {
    match unwrap_value(v) {
        Value::Dict(d) => Some(d),
        _ => None,
    }
}

fn value_as_string_list(v: &Value<'_>) -> Vec<String> {
    match unwrap_value(v) {
        Value::Array(arr) => arr
            .iter()
            .filter_map(|item| value_as_str(item).map(str::to_string))
            .filter(|s| !s.is_empty())
            .collect(),
        Value::Str(s) if !s.is_empty() => vec![s.to_string()],
        _ => Vec::new(),
    }
}

#[derive(Default)]
struct ArtCache {
    last_url: String,
    last_image: Option<ImageData>,
}

impl ArtCache {
    fn clear(&mut self) {
        self.last_url.clear();
        self.last_image = None;
    }

    fn get_or_load(&mut self, url: &str) -> Option<ImageData> {
        if url.is_empty() {
            self.clear();
            return None;
        }
        if url == self.last_url {
            return self.last_image.clone();
        }

        let decoded = load_art_bytes(url).and_then(|bytes| decode_and_cap_image(&bytes));
        self.last_url = url.to_string();
        self.last_image = decoded.clone();
        decoded
    }
}

fn load_art_bytes(url: &str) -> Option<Vec<u8>> {
    if let Some(rest) = url.strip_prefix("file://") {
        let path_str = percent_decode(rest);
        let path = PathBuf::from(path_str);
        let meta = fs::metadata(&path).ok()?;
        if meta.len() > MAX_ART_BYTES as u64 {
            return None;
        }
        return fs::read(&path).ok();
    }

    if url.starts_with("http://") || url.starts_with("https://") {
        let resp = ureq::get(url).timeout(HTTP_TIMEOUT).call().ok()?;
        let mut reader = resp.into_reader().take((MAX_ART_BYTES + 1) as u64);
        let mut buf = Vec::new();
        reader.read_to_end(&mut buf).ok()?;
        if buf.len() > MAX_ART_BYTES {
            return None;
        }
        return Some(buf);
    }

    if let Some(rest) = url.strip_prefix("data:") {
        let (header, payload) = rest.split_once(',')?;
        if !header.starts_with("image/") || !header.ends_with(";base64") {
            return None;
        }
        let decoded = decode_base64(payload)?;
        if decoded.len() > MAX_ART_BYTES {
            return None;
        }
        return Some(decoded);
    }

    None
}

fn decode_and_cap_image(bytes: &[u8]) -> Option<ImageData> {
    let img = image::load_from_memory(bytes).ok()?;
    let (w, h) = img.dimensions();
    let img = if w > MAX_ART_DIM || h > MAX_ART_DIM {
        img.resize(MAX_ART_DIM, MAX_ART_DIM, FilterType::Triangle)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    Some(ImageData {
        width,
        height,
        rgba: rgba.into_raw(),
    })
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;

    for b in input.bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            break;
        }
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }

    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::{Array, Signature};

    fn make_string_array<'a>(items: &[&'a str]) -> Value<'a> {
        let mut arr = Array::new(&Signature::Str);
        for &item in items {
            arr.append(Value::from(item)).expect("append str");
        }
        Value::Array(arr)
    }

    fn make_metadata_dict(
        title: &str,
        artists: &[&str],
        album: &str,
        art_url: &str,
        length_micros: i64,
    ) -> OwnedValue {
        let mut dict = Dict::new(&Signature::Str, &Signature::Variant);
        dict.append(
            Value::from("xesam:title"),
            Value::Value(Box::new(Value::from(title))),
        )
        .unwrap();
        dict.append(
            Value::from("xesam:artist"),
            Value::Value(Box::new(make_string_array(artists))),
        )
        .unwrap();
        dict.append(
            Value::from("xesam:album"),
            Value::Value(Box::new(Value::from(album))),
        )
        .unwrap();
        dict.append(
            Value::from("mpris:artUrl"),
            Value::Value(Box::new(Value::from(art_url))),
        )
        .unwrap();
        dict.append(
            Value::from("mpris:length"),
            Value::Value(Box::new(Value::from(length_micros))),
        )
        .unwrap();
        let track = zbus::zvariant::ObjectPath::try_from("/org/venu/test/track_1").unwrap();
        dict.append(
            Value::from("mpris:trackid"),
            Value::Value(Box::new(Value::ObjectPath(track))),
        )
        .unwrap();
        Value::Dict(dict).try_to_owned().expect("owned dict")
    }

    #[test]
    fn metadata_parsing_extracts_all_fields() {
        let mut props = HashMap::new();
        props.insert(
            "PlaybackStatus".to_string(),
            Value::from("Playing").try_to_owned().unwrap(),
        );
        props.insert(
            "Position".to_string(),
            Value::from(45_500_000_i64).try_to_owned().unwrap(),
        );
        props.insert(
            "Metadata".to_string(),
            make_metadata_dict(
                "Midnight City",
                &["M83", "Anthony Gonzalez"],
                "Hurry Up, We're Dreaming",
                "file:///tmp/cover.png",
                243_000_000_i64,
            ),
        );

        let info = parse_player_properties("org.mpris.MediaPlayer2.spotify", &props);
        assert_eq!(info.status, "Playing");
        assert_eq!(info.title, "Midnight City");
        assert_eq!(info.artist, "M83, Anthony Gonzalez");
        assert_eq!(info.album, "Hurry Up, We're Dreaming");
        assert_eq!(info.art_url, "file:///tmp/cover.png");
        assert_eq!(info.track_id, "/org/venu/test/track_1");
        assert_eq!(info.position_secs, 45);
        assert_eq!(info.duration_secs, 243);
    }

    #[test]
    fn player_priority_prefers_playing_over_paused() {
        let paused = PlayerInfo {
            bus_name: "org.mpris.MediaPlayer2.vlc".to_string(),
            status: "Paused".to_string(),
            title: "Paused Track".to_string(),
            artist: "A".to_string(),
            album: String::new(),
            art_url: String::new(),
            track_id: String::new(),
            position_secs: 10,
            duration_secs: 100,
        };
        let playing = PlayerInfo {
            bus_name: "org.mpris.MediaPlayer2.spotify".to_string(),
            status: "Playing".to_string(),
            title: "Playing Track".to_string(),
            artist: "B".to_string(),
            album: String::new(),
            art_url: String::new(),
            track_id: String::new(),
            position_secs: 20,
            duration_secs: 200,
        };
        let stopped_empty = PlayerInfo {
            bus_name: "org.mpris.MediaPlayer2.chromium".to_string(),
            status: "Stopped".to_string(),
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            art_url: String::new(),
            track_id: String::new(),
            position_secs: 0,
            duration_secs: 0,
        };

        let best = select_best_player(vec![paused.clone(), playing.clone(), stopped_empty.clone()])
            .expect("should pick playing");
        assert_eq!(best.bus_name, "org.mpris.MediaPlayer2.spotify");

        let best_reversed = select_best_player(vec![playing, paused.clone()])
            .expect("should pick playing regardless of order");
        assert_eq!(best_reversed.bus_name, "org.mpris.MediaPlayer2.spotify");

        let best_paused = select_best_player(vec![stopped_empty.clone(), paused])
            .expect("should pick paused over stopped");
        assert_eq!(best_paused.bus_name, "org.mpris.MediaPlayer2.vlc");

        assert!(select_best_player(vec![stopped_empty]).is_none());
    }

    #[test]
    fn seek_offset_is_relative_to_the_believed_position() {
        // Forward: 30 s in, asked for 90 s, in a 210 s track.
        assert_eq!(
            seek_target_secs(90, 210),
            90,
            "a target inside the track is taken as given"
        );
        // Clamped, so a drag past the end cannot overrun it.
        assert_eq!(seek_target_secs(300, 210), 210);
        // No length reported: nothing to clamp against.
        assert_eq!(seek_target_secs(300, 0), 300);

        assert_eq!(
            seek_offset_micros(90, 30),
            Some(60_000_000),
            "MPRIS Seek takes an offset, not a position"
        );
        // Backward.
        assert_eq!(seek_offset_micros(10, 45), Some(-35_000_000));
        // Already there: no round trip.
        assert_eq!(seek_offset_micros(45, 45), None);
    }

    #[test]
    fn a_drag_moves_the_believed_position_so_offsets_do_not_repeat() {
        // Two drags in a row must not send the same offset twice: the second
        // one is measured from where the first asked the player to go.
        let mut position = 30;
        let target = seek_target_secs(90, 210);
        let first = seek_offset_micros(target, position).expect("first move");
        position = target;

        let next_target = seek_target_secs(120, 210);
        let second = seek_offset_micros(next_target, position).expect("second move");

        assert_eq!(first, 60_000_000);
        assert_eq!(second, 30_000_000);
    }

    #[test]
    fn file_url_artwork_loads_and_caches_png() {
        let path = format!("/tmp/venu_media_test_{}.png", std::process::id());
        let img = image::RgbaImage::from_fn(4, 4, |x, y| {
            image::Rgba([(x * 40) as u8, (y * 40) as u8, 200, 255])
        });
        image::DynamicImage::ImageRgba8(img)
            .save_with_format(&path, image::ImageFormat::Png)
            .expect("write test png");

        let url = format!("file://{path}");
        let mut cache = ArtCache::default();

        let loaded = cache.get_or_load(&url).expect("load file:// png");
        assert_eq!(loaded.width, 4);
        assert_eq!(loaded.height, 4);
        assert_eq!(loaded.rgba.len(), 4 * 4 * 4);
        assert_eq!(&loaded.rgba[0..4], &[0, 0, 200, 255]);

        // Remove file and verify cache hit returns the same ImageData without re-reading disk.
        let _ = fs::remove_file(&path);
        let cached = cache.get_or_load(&url).expect("cache hit");
        assert_eq!(cached, loaded);
    }

    #[test]
    fn data_url_and_resize_work() {
        let img = image::RgbaImage::from_pixel(600, 300, image::Rgba([10, 20, 30, 255]));
        let mut png_bytes = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(
                &mut std::io::Cursor::new(&mut png_bytes),
                image::ImageFormat::Png,
            )
            .expect("encode png");

        let resized = decode_and_cap_image(&png_bytes).expect("decode oversized");
        assert_eq!(resized.width, 512);
        assert_eq!(resized.height, 256);

        // Minimal 1x1 red PNG as base64 data URL.
        let tiny = image::RgbaImage::from_pixel(1, 1, image::Rgba([255, 0, 0, 255]));
        let mut tiny_png = Vec::new();
        image::DynamicImage::ImageRgba8(tiny)
            .write_to(
                &mut std::io::Cursor::new(&mut tiny_png),
                image::ImageFormat::Png,
            )
            .expect("encode tiny png");
        let b64 = encode_base64_for_test(&tiny_png);
        let data_url = format!("data:image/png;base64,{b64}");

        let mut cache = ArtCache::default();
        let decoded = cache.get_or_load(&data_url).expect("decode data url");
        assert_eq!(decoded.width, 1);
        assert_eq!(decoded.height, 1);
        assert_eq!(decoded.rgba, vec![255, 0, 0, 255]);
    }

    fn encode_base64_for_test(data: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in data.chunks(3) {
            let b0 = chunk[0] as u32;
            let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
            let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
            let n = (b0 << 16) | (b1 << 8) | b2;
            out.push(TABLE[((n >> 18) & 63) as usize] as char);
            out.push(TABLE[((n >> 12) & 63) as usize] as char);
            out.push(if chunk.len() > 1 {
                TABLE[((n >> 6) & 63) as usize] as char
            } else {
                '='
            });
            out.push(if chunk.len() > 2 {
                TABLE[(n & 63) as usize] as char
            } else {
                '='
            });
        }
        out
    }
}
