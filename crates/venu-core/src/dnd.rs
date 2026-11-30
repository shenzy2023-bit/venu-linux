//! Drag-and-drop payload parsing.
//!
//! Wayland drag-and-drop delivers a byte stream through a `wl_data_offer`.
//! File managers advertise `text/uri-list`, which is the same format every
//! Freedesktop client uses: one URI per line, `#` starts a comment line, and
//! lines end with CRLF. This module turns that payload into the local paths
//! the Shelf can pin. It is platform-independent so the parser is unit-tested
//! without a compositor.

use std::path::PathBuf;

/// The MIME type file managers use for a dragged set of files.
pub const URI_LIST_MIME: &str = "text/uri-list";

/// Upper bound on the number of paths a single drop may pin.
///
/// A drop is a user gesture, not a bulk import; a file manager dragging a
/// directory's worth of items should not be able to fill the shelf in one go.
pub const MAX_DROPPED_PATHS: usize = 32;

/// Parse a `text/uri-list` payload into absolute local paths.
///
/// Rules:
/// - `#` starts a comment line and is ignored.
/// - Empty lines are ignored.
/// - Only `file://` URIs are accepted; other schemes (`http:`, `trash:`, …)
///   are skipped rather than guessed at.
/// - A `file://localhost/path` authority is accepted; any other authority is
///   skipped (it would name another machine, not a local file).
/// - Percent escapes are decoded as UTF-8.
/// - The result is de-duplicated and capped at [`MAX_DROPPED_PATHS`].
pub fn parse_uri_list(payload: &str) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = Vec::new();
    for line in payload.lines() {
        let line = line.trim_end_matches('\r').trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(path) = file_uri_to_path(line) else {
            continue;
        };
        if !paths.iter().any(|existing| existing == &path) {
            paths.push(path);
            if paths.len() >= MAX_DROPPED_PATHS {
                break;
            }
        }
    }
    paths
}

/// Convert one `file://` URI into a local path.
///
/// Returns `None` for non-file schemes, remote authorities, empty paths, and
/// relative results. Existence is deliberately not checked here: the caller
/// decides whether a missing path is a reason to skip it.
pub fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, ""),
    };
    if !authority.is_empty() && !authority.eq_ignore_ascii_case("localhost") {
        return None;
    }
    if path.is_empty() {
        return None;
    }
    let decoded = percent_decode(path);
    if !decoded.starts_with('/') || decoded == "/" {
        return None;
    }
    Some(PathBuf::from(decoded))
}

/// Decode `%XX` escapes as UTF-8. Invalid escapes are kept literally, which is
/// what other Freedesktop implementations do rather than dropping the path.
pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
            {
                out.push((high << 4) | low);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_crlf_uri_lists_and_skips_comments() {
        let payload = "# comment\r\nfile:///home/efe/a.txt\r\n\r\nfile:///tmp/b.png\r\n";
        assert_eq!(
            parse_uri_list(payload),
            vec![
                PathBuf::from("/home/efe/a.txt"),
                PathBuf::from("/tmp/b.png"),
            ]
        );
    }

    #[test]
    fn decodes_percent_escapes_and_spaces() {
        let paths = parse_uri_list("file:///tmp/%C3%A7ay%20100%25.txt");
        assert_eq!(paths, vec![PathBuf::from("/tmp/çay 100%.txt")]);
    }

    #[test]
    fn accepts_localhost_and_rejects_remote_authorities() {
        assert_eq!(
            parse_uri_list("file://localhost/tmp/x"),
            vec![PathBuf::from("/tmp/x")]
        );
        assert!(parse_uri_list("file://server/share/x").is_empty());
    }

    #[test]
    fn ignores_other_schemes_and_empty_paths() {
        let payload = "https://example.com/x\ntrash:///x\nfile://\nfile:///\nnot-a-uri\n";
        assert!(parse_uri_list(payload).is_empty());
    }

    #[test]
    fn de_duplicates_and_caps_the_result() {
        let mut payload = String::new();
        for _ in 0..3 {
            payload.push_str("file:///tmp/same\n");
        }
        assert_eq!(parse_uri_list(&payload).len(), 1);

        let mut many = String::new();
        for i in 0..(MAX_DROPPED_PATHS + 5) {
            many.push_str(&format!("file:///tmp/f{i}\n"));
        }
        assert_eq!(parse_uri_list(&many).len(), MAX_DROPPED_PATHS);
    }

    #[test]
    fn invalid_escape_is_kept_literally() {
        assert_eq!(percent_decode("/tmp/100%zz"), "/tmp/100%zz");
    }
}
