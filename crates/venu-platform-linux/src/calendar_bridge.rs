//! Linux platform bridge for `venu_core::notch::calendar`.
//!
//! Registers an `ureq`-based HTTP(S) `.ics` feed fetcher and a local UTC
//! offset provider backed by libc's `localtime_r` (cached for 60 seconds so DST
//! changes are picked up without a syscall on every frame).

use std::io::Read;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use venu_core::notch::calendar;

const MAX_ICS_BYTES: usize = 2 * 1024 * 1024;
const HTTP_TIMEOUT: Duration = Duration::from_secs(10);
const OFFSET_CACHE_TTL: Duration = Duration::from_secs(60);

/// Wire Linux calendar HTTP fetching and local UTC offset into `venu_core`.
pub fn init() {
    calendar::set_http_fetcher(fetch_ics_http);
    calendar::set_utc_offset_provider(local_utc_offset_mins);
}

/// Download an `.ics` calendar feed over `http://` or `https://`, capped at 2 MiB.
pub fn fetch_ics_http(url: &str) -> Result<String, String> {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err(format!(
            "unsupported calendar URL scheme (expected http:// or https://): {trimmed}"
        ));
    }

    let agent = ureq::AgentBuilder::new().timeout(HTTP_TIMEOUT).build();
    let resp = agent
        .get(trimmed)
        .call()
        .map_err(|e| format!("calendar HTTP request failed: {e}"))?;

    let mut body = Vec::new();
    let mut reader = resp.into_reader().take((MAX_ICS_BYTES + 1) as u64);
    reader
        .read_to_end(&mut body)
        .map_err(|e| format!("failed reading calendar response: {e}"))?;

    if body.len() > MAX_ICS_BYTES {
        return Err(format!(
            "calendar response exceeds maximum size of {MAX_ICS_BYTES} bytes"
        ));
    }

    String::from_utf8(body).map_err(|e| format!("calendar response is not valid UTF-8: {e}"))
}

/// Parse an RFC 822 / ISO 8601 numeric UTC offset such as `+0300`, `-0530`, `+0000`, or `+03:00`.
pub fn parse_tz_offset(raw: &str) -> Option<i64> {
    let s = raw.trim();
    let (sign, rest) = match s.as_bytes().first().copied()? {
        b'+' => (1_i64, &s[1..]),
        b'-' => (-1_i64, &s[1..]),
        _ => return None,
    };

    let (hh_str, mm_str) = if let Some((hh, mm)) = rest.split_once(':') {
        (hh, mm)
    } else {
        if rest.len() != 4 || !rest.is_ascii() {
            return None;
        }
        (&rest[..2], &rest[2..])
    };

    if hh_str.len() != 2
        || mm_str.len() != 2
        || !hh_str.bytes().all(|b| b.is_ascii_digit())
        || !mm_str.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }

    let hours: i64 = hh_str.parse().ok()?;
    let mins: i64 = mm_str.parse().ok()?;
    if hours > 23 || mins >= 60 {
        return None;
    }

    Some(sign * (hours * 60 + mins))
}

/// Return the current local UTC offset in minutes, cached for 60 seconds.
pub fn local_utc_offset_mins() -> i64 {
    static CACHE: Mutex<Option<(Instant, i64)>> = Mutex::new(None);
    {
        let guard = CACHE.lock();
        if let Some((captured_at, offset)) = *guard {
            if captured_at.elapsed() < OFFSET_CACHE_TTL {
                return offset;
            }
        }
    }

    let fresh = query_system_utc_offset_mins().unwrap_or(0);
    *CACHE.lock() = Some((Instant::now(), fresh));
    fresh
}

fn query_system_utc_offset_mins() -> Option<i64> {
    // `date +%z` silently yields UTC when the binary is missing or PATH is
    // empty (Flatpak, hardened services), shifting every meeting by hours.
    // libc reads the same timezone database the process already uses.
    #[cfg(unix)]
    {
        // SAFETY: `time` and `localtime_r` write into a stack `tm` and are
        // safe to call with a null `time_t` output pointer.
        unsafe {
            let now = libc::time(std::ptr::null_mut());
            if now == -1 {
                return None;
            }
            let mut tm: libc::tm = std::mem::zeroed();
            if libc::localtime_r(&now, &mut tm).is_null() {
                return None;
            }
            Some(tm.tm_gmtoff / 60)
        }
    }
    #[cfg(not(unix))]
    {
        None
    }
}

/// Return `true` if any of `events` is a non-all-day meeting running now or starting within `lead_mins`.
pub fn any_imminent_meeting(events: &[calendar::Event], now: i64, lead_mins: u32) -> bool {
    let deadline = now.saturating_add(i64::from(lead_mins));
    events
        .iter()
        .any(|e| !e.all_day && e.start <= deadline && e.end > now)
}

/// Return `true` if a non-all-day calendar event is running now or starts within `lead_mins`.
pub fn has_upcoming_meeting(lead_mins: u32) -> bool {
    let now = calendar::now_local();
    // Fetch enough events so multiple active all-day entries at 00:00 cannot hide timed meetings.
    let upcoming = calendar::upcoming(now, 32);
    any_imminent_meeting(&upcoming, now, lead_mins)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::{Shutdown, TcpListener, TcpStream};

    fn read_http_request(stream: &mut TcpStream) {
        let mut buf = [0u8; 2048];
        let mut collected = Vec::new();
        while let Ok(n) = stream.read(&mut buf) {
            if n == 0 {
                break;
            }
            collected.extend_from_slice(&buf[..n]);
            if collected.windows(4).any(|w| w == b"\r\n\r\n") || collected.len() >= 8192 {
                break;
            }
        }
    }

    fn serve_once(body: Vec<u8>) -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral localhost port");
        let addr = listener.local_addr().expect("local addr");
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept http test connection");
            read_http_request(&mut stream);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/calendar; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&body);
            let _ = stream.flush();
            let _ = stream.shutdown(Shutdown::Write);
        });
        (format!("http://{addr}/calendar.ics"), handle)
    }

    #[test]
    fn parse_tz_offset_handles_positive_negative_and_colon() {
        assert_eq!(parse_tz_offset("+0300"), Some(180));
        assert_eq!(parse_tz_offset("-0530"), Some(-330));
        assert_eq!(parse_tz_offset("+0000"), Some(0));
        assert_eq!(parse_tz_offset("+03:00"), Some(180));
        assert_eq!(parse_tz_offset("-05:30\n"), Some(-330));
        assert_eq!(parse_tz_offset("0300"), None);
        assert_eq!(parse_tz_offset("+03:0"), None);
        assert_eq!(parse_tz_offset("+2400"), None);
        assert_eq!(parse_tz_offset("+0360"), None);
    }

    #[test]
    fn fetch_ics_http_reads_from_local_http_server() {
        let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nSUMMARY:Sync\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let (url, server) = serve_once(ics.as_bytes().to_vec());
        let fetched = fetch_ics_http(&url).expect("fetch local ICS feed");
        let _ = server.join();
        assert_eq!(fetched, ics);
    }

    #[test]
    fn fetch_ics_http_rejects_oversized_payload() {
        let payload = vec![b'A'; MAX_ICS_BYTES + 1];
        let (url, server) = serve_once(payload);
        let err = fetch_ics_http(&url).unwrap_err();
        let _ = server.join();
        assert!(
            err.contains("exceeds maximum size"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn fetch_ics_http_rejects_unsupported_scheme() {
        let err = fetch_ics_http("file:///tmp/calendar.ics").unwrap_err();
        assert!(err.contains("http://"), "unexpected error: {err}");
    }

    #[test]
    fn local_utc_offset_mins_is_within_valid_timezone_bounds() {
        let offset = local_utc_offset_mins();
        assert!(
            (-12 * 60..=14 * 60).contains(&offset),
            "offset {offset} outside valid UTC range"
        );
    }

    #[test]
    fn imminent_meeting_not_hidden_behind_all_day_events() {
        let now = 20_000 * 1440 + 9 * 60;
        let day_start = 20_000 * 1440;
        let mut events = Vec::new();
        for i in 0..5 {
            events.push(calendar::Event {
                start: day_start,
                end: day_start + 1440,
                all_day: true,
                title: format!("All day {i}"),
                location: String::new(),
            });
        }
        events.push(calendar::Event {
            start: now + 10,
            end: now + 40,
            all_day: false,
            title: "Standup".to_owned(),
            location: String::new(),
        });
        assert!(any_imminent_meeting(&events, now, 15));
        assert!(!any_imminent_meeting(&events, now, 5));
    }
}
