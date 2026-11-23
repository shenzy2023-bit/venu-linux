//! Linux system clipboard access via `arboard` with `wl-copy` / `wl-paste`
//! Wayland fallback when `arboard` cannot access the clipboard without focus.
//!
//! Two access paths share the same helpers:
//!
//! * [`Clipboard::read_text`] — synchronous, for the `Clipboard` trait. It is
//!   bounded by [`CLIPBOARD_TIMEOUT`] so an owner that stops answering cannot
//!   freeze the caller (the caller polls the clipboard from the UI thread).
//! * [`start_watch`] — one long-lived `wl-paste --watch` child on a background
//!   thread, so steady-state history capture spawns no processes per tick.

use std::io::{ErrorKind, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use venu_core::platform::Clipboard;

/// Maximum clipboard text size accepted or written (1 MiB).
pub const MAX_CLIPBOARD_BYTES: usize = 1024 * 1024;

/// Upper bound for one synchronous clipboard round trip. `arboard` blocks in a
/// compositor round trip and `wl-paste` blocks on the selection owner, so both
/// are given a deadline instead of the caller's patience.
const CLIPBOARD_TIMEOUT: Duration = Duration::from_millis(300);

/// How often the bounded helpers re-check a child process they wait on.
const CHILD_POLL: Duration = Duration::from_millis(5);

/// How long the drained stdout/stderr of an exited child may take to arrive
/// once it is reaped. A forked clipboard server can keep the pipe open after
/// the process we spawned is gone, so this must not be a blocking read.
const DRAIN_TIMEOUT: Duration = Duration::from_millis(100);

/// stderr is only ever surfaced in error messages, so it is capped hard.
const STDERR_CAP: usize = 8 * 1024;

/// Record separator emitted after every watched selection change. Clipboard
/// text cannot be relied on to end with a newline, and a chunk boundary can
/// split one change in two, so each event is delimited explicitly.
const RECORD_END: &[u8] = b"\x1eVENUEND\x1e";

/// The command `wl-paste --watch` runs for every change: copy the new selection
/// to stdout and append the separator. `wl-clipboard` 2.x requires a subcommand
/// after `--watch`; without it the option is parsed as a MIME type and fails.
const WATCH_SCRIPT: &str = r"cat; printf '\036VENUEND\036'";

/// System clipboard implementation for Linux (X11/Wayland).
#[derive(Default)]
pub struct LinuxClipboard {
    inner: Arc<ClipboardSlot>,
}

#[derive(Default)]
struct ClipboardSlot {
    /// `arboard` handle, created lazily: constructing it needs a live display.
    handle: Mutex<Option<arboard::Clipboard>>,
    /// Set while a bounded read is running. A hung clipboard owner would
    /// otherwise leave one blocked thread behind per poll tick, so a call that
    /// finds this set reports `None` instead of queueing behind the same owner.
    read_in_flight: AtomicBool,
}

impl LinuxClipboard {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(ClipboardSlot {
                handle: Mutex::new(arboard::Clipboard::new().ok()),
                read_in_flight: AtomicBool::new(false),
            }),
        }
    }

    /// Put `paths` on the clipboard as `text/uri-list`, which is what file
    /// managers and desktops read for a real file copy (paste puts the files
    /// back on disk, unlike a plain text copy of their names).
    ///
    /// Generic over `AsRef<Path>` because `Path` is unsized: `&[Path]` is not a
    /// valid slice type, so this accepts `&[&Path]`, `&[PathBuf]`, ...
    pub fn copy_files<P: AsRef<Path>>(&self, paths: &[P]) -> Result<(), String> {
        let payload = format_uri_list(paths)?;
        wl_copy_payload("wl-copy", Some("text/uri-list"), payload.as_bytes())
    }

    /// Write-path `arboard` access: never waits. A read stuck on a dead owner
    /// holds the handle mutex, and the user is waiting for the copy, so the
    /// write falls through to `wl-copy` instead of queueing behind it.
    fn with_arboard_nowait<T>(
        &self,
        f: impl FnOnce(&mut arboard::Clipboard) -> Result<T, arboard::Error>,
    ) -> Result<T, String> {
        let mut guard = match self.inner.handle.try_lock() {
            Ok(guard) => guard,
            Err(std::sync::TryLockError::WouldBlock) => {
                return Err("clipboard busy".to_owned());
            }
            Err(std::sync::TryLockError::Poisoned(_)) => {
                return Err("clipboard mutex poisoned".to_owned());
            }
        };
        if guard.is_none() {
            *guard = arboard::Clipboard::new().ok();
        }
        let cb = guard
            .as_mut()
            .ok_or_else(|| "arboard clipboard unavailable".to_owned())?;
        f(cb).map_err(|e| e.to_string())
    }
}

impl Clipboard for LinuxClipboard {
    fn read_text(&self) -> Option<String> {
        // The whole read runs on a worker thread so the 300 ms deadline also
        // covers `arboard`, not just the child processes.
        if self.inner.read_in_flight.swap(true, Ordering::SeqCst) {
            return None;
        }
        let slot = Arc::clone(&self.inner);
        let (tx, rx) = mpsc::channel();
        let spawned = thread::Builder::new()
            .name("venu-clipboard-read".to_owned())
            .spawn(move || {
                let text = read_text_now(&slot);
                slot.read_in_flight.store(false, Ordering::SeqCst);
                let _ = tx.send(text);
            });
        if spawned.is_err() {
            self.inner.read_in_flight.store(false, Ordering::SeqCst);
            return None;
        }
        // A timeout leaves the worker (and its flag) alone until the hung call
        // returns: no result is better than a frozen notch.
        rx.recv_timeout(CLIPBOARD_TIMEOUT).unwrap_or(None)
    }

    fn write_text(&mut self, text: &str) -> Result<(), String> {
        if text.len() > MAX_CLIPBOARD_BYTES {
            return Err(format!(
                "clipboard text exceeds {MAX_CLIPBOARD_BYTES} byte limit"
            ));
        }
        match self.with_arboard_nowait(|cb| cb.set_text(text.to_owned())) {
            Ok(()) => Ok(()),
            Err(arboard_err) => wl_copy_text(text).map_err(|wl_err| {
                format!("arboard failed ({arboard_err}); wl-copy failed ({wl_err})")
            }),
        }
    }
}

/// Read the current selection on a background thread.
///
/// The hint has to be checked before arboard too: a password manager marks its
/// entry with `x-kde-passwordManagerHint`, and arboard hands that text straight
/// back. Reading it into the clipboard history would park a secret in the notch.
fn read_text_now(slot: &ClipboardSlot) -> Option<String> {
    read_text_guarded(wl_paste_is_private(), || {
        if let Ok(mut guard) = slot.handle.lock() {
            if guard.is_none() {
                *guard = arboard::Clipboard::new().ok();
            }
            if let Some(cb) = guard.as_mut() {
                if let Ok(text) = cb.get_text() {
                    return sanitize_clipboard_text(text);
                }
            }
        }
        wl_paste_text().and_then(sanitize_clipboard_text)
    })
}

fn sanitize_clipboard_text(text: String) -> Option<String> {
    if text.trim().is_empty() || text.len() > MAX_CLIPBOARD_BYTES {
        return None;
    }
    Some(text)
}

/// The read guard, kept separate so the ordering is provable: when the
/// password-manager hint is up, no backend is asked for the text at all.
fn read_text_guarded(private_hint: bool, read: impl FnOnce() -> Option<String>) -> Option<String> {
    if private_hint {
        return None;
    }
    read()
}

fn is_private_mime_list(mime_list: &str) -> bool {
    mime_list.lines().any(|line| {
        line.trim()
            .eq_ignore_ascii_case("x-kde-passwordManagerHint")
    })
}

fn wl_paste_is_private() -> bool {
    wl_paste_is_private_with_bin("wl-paste")
}

fn wl_paste_is_private_with_bin(bin: &str) -> bool {
    wl_paste_types_with_bin(bin)
        .map(|types| is_private_mime_list(&types))
        .unwrap_or(false)
}

fn wl_paste_types_with_bin(bin: &str) -> Option<String> {
    let run = run_bounded(bin, &["--list-types"], None, CLIPBOARD_TIMEOUT).ok()?;
    if !run.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&run.stdout).into_owned())
}

fn wl_paste_text() -> Option<String> {
    wl_paste_text_with_bin("wl-paste")
}

fn wl_paste_text_with_bin(bin: &str) -> Option<String> {
    let run = run_bounded(bin, &["--no-newline"], None, CLIPBOARD_TIMEOUT).ok()?;
    if !run.status.success() || run.stdout.len() > MAX_CLIPBOARD_BYTES {
        return None;
    }
    String::from_utf8(run.stdout).ok()
}

fn wl_copy_text(text: &str) -> Result<(), String> {
    wl_copy_text_with_bin("wl-copy", text)
}

fn wl_copy_text_with_bin(bin: &str, text: &str) -> Result<(), String> {
    wl_copy_payload(bin, None, text.as_bytes())
}

fn wl_copy_payload(bin: &str, mime: Option<&str>, payload: &[u8]) -> Result<(), String> {
    let mut args: Vec<&str> = Vec::new();
    if let Some(mime) = mime {
        args.push("--type");
        args.push(mime);
    }
    let run = run_bounded(bin, &args, Some(payload), CLIPBOARD_TIMEOUT)
        .map_err(|err| run_error_message(bin, err))?;
    if run.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&run.stderr);
        Err(format!(
            "{bin} exited with {}: {}",
            run.status,
            stderr.trim()
        ))
    }
}

/// Outcome of a child process that finished inside its deadline.
struct BoundedRun {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

enum RunError {
    Spawn(String),
    Timeout,
}

fn run_error_message(bin: &str, err: RunError) -> String {
    match err {
        RunError::Spawn(detail) => format!("failed to spawn {bin}: {detail}"),
        RunError::Timeout => format!(
            "{bin} did not finish within {} ms",
            CLIPBOARD_TIMEOUT.as_millis()
        ),
    }
}

/// Run `bin` with a hard deadline.
///
/// The child is polled with `try_wait` while its pipes are drained on helper
/// threads, so a hung selection owner is killed instead of blocking the caller
/// and a full pipe cannot deadlock the wait.
fn run_bounded(
    bin: &str,
    args: &[&str],
    stdin_data: Option<&[u8]>,
    timeout: Duration,
) -> Result<BoundedRun, RunError> {
    let mut child = Command::new(bin)
        .args(args)
        .stdin(if stdin_data.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| RunError::Spawn(err.to_string()))?;

    if let Some(data) = stdin_data {
        if let Some(mut pipe) = child.stdin.take() {
            let data = data.to_vec();
            // Detached: a child that never reads must not stall the deadline.
            // The write fails as soon as the child is killed below.
            thread::spawn(move || {
                let _ = pipe.write_all(&data);
            });
        }
    }

    let (out_tx, out_rx) = mpsc::channel();
    if let Some(mut pipe) = child.stdout.take() {
        thread::spawn(move || {
            let _ = out_tx.send(read_capped(&mut pipe, MAX_CLIPBOARD_BYTES + 1));
        });
    }
    let (err_tx, err_rx) = mpsc::channel();
    if let Some(mut pipe) = child.stderr.take() {
        thread::spawn(move || {
            let _ = err_tx.send(read_capped(&mut pipe, STDERR_CAP));
        });
    }

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(RunError::Spawn(err.to_string()));
            }
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(RunError::Timeout);
        }
        thread::sleep(CHILD_POLL);
    };

    // Both pipes are at EOF once the child is reaped, unless a forked helper
    // inherited them; the drain is bounded for that reason.
    let stdout = out_rx.recv_timeout(DRAIN_TIMEOUT).unwrap_or_default();
    let stderr = err_rx.recv_timeout(DRAIN_TIMEOUT).unwrap_or_default();
    Ok(BoundedRun {
        status,
        stdout,
        stderr,
    })
}

fn read_capped(pipe: &mut impl Read, cap: usize) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    while buf.len() < cap {
        match pipe.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                let take = n.min(cap - buf.len());
                buf.extend_from_slice(&chunk[..take]);
                if take < n {
                    break;
                }
            }
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    buf
}

/// Handle to a running clipboard watch.
///
/// Dropping it stops the `wl-paste` child; the reader thread exits on its own
/// once the pipe closes.
pub struct WatchHandle {
    child: Arc<Mutex<Option<Child>>>,
    stop: Arc<AtomicBool>,
    available: bool,
}

impl WatchHandle {
    /// `false` when `wl-paste` could not be spawned (not installed, no Wayland
    /// session). Callers should then skip clipboard history rather than poll.
    pub fn is_available(&self) -> bool {
        self.available
    }

    /// Stop watching and kill the child. Idempotent.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let Ok(mut guard) = self.child.lock() else {
            return;
        };
        if let Some(mut child) = guard.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for WatchHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Watch the Wayland clipboard for text changes.
///
/// One `wl-paste --watch` process serves every change, so this replaces the
/// 1 Hz "spawn two `wl-paste` children per tick" polling loop. Returns a handle
/// immediately; if `wl-paste` is missing the handle reports
/// [`WatchHandle::is_available`] `false` and nothing is retried in the
/// background.
pub fn start_watch(cb: impl Fn(String) + Send + 'static) -> WatchHandle {
    start_watch_with_bin("wl-paste", cb)
}

fn start_watch_with_bin(bin: &str, cb: impl Fn(String) + Send + 'static) -> WatchHandle {
    let child_slot: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));
    let stop = Arc::new(AtomicBool::new(false));

    let unavailable = || WatchHandle {
        child: Arc::clone(&child_slot),
        stop: Arc::clone(&stop),
        available: false,
    };

    let mut served = match Command::new(bin)
        .args([
            "--type",
            "text",
            "--no-newline",
            "--watch",
            "sh",
            "-c",
            WATCH_SCRIPT,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(_) => return unavailable(),
    };
    let Some(stdout) = served.stdout.take() else {
        let _ = served.kill();
        let _ = served.wait();
        return unavailable();
    };

    // The slot is shared so `stop()` can kill the child from any thread.
    if let Ok(mut slot) = child_slot.lock() {
        *slot = Some(served);
    }

    let thread_bin = bin.to_owned();
    let thread_slot = Arc::clone(&child_slot);
    let thread_stop = Arc::clone(&stop);
    let spawned = thread::Builder::new()
        .name("venu-clipboard-watch".to_owned())
        .spawn(move || {
            watch_loop(&thread_bin, stdout, &thread_stop, cb);
            // The child is gone, or we were asked to stop: reap it so it never
            // lingers as a zombie.
            if let Ok(mut slot) = thread_slot.lock() {
                if let Some(mut child) = slot.take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        });

    if spawned.is_err() {
        if let Ok(mut slot) = child_slot.lock() {
            if let Some(mut child) = slot.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        return unavailable();
    }

    WatchHandle {
        child: child_slot,
        stop,
        available: true,
    }
}

fn watch_loop(bin: &str, mut stdout: ChildStdout, stop: &AtomicBool, cb: impl Fn(String)) {
    let mut buf = [0u8; 16 * 1024];
    let mut pending: Vec<u8> = Vec::new();
    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let n = match stdout.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        pending.extend_from_slice(&buf[..n]);
        for record in take_records(&mut pending) {
            if stop.load(Ordering::SeqCst) {
                return;
            }
            deliver_record(bin, &record, &cb);
        }
        // Defensive: if the separator never arrives (a `sh` without the octal
        // escape) the buffer would otherwise grow without bound.
        if pending.len() > MAX_CLIPBOARD_BYTES {
            pending.clear();
        }
    }
}

/// Split complete records off `pending`, leaving any partial tail behind.
fn take_records(pending: &mut Vec<u8>) -> Vec<Vec<u8>> {
    let mut records = Vec::new();
    while let Some(offset) = find_record_end(pending) {
        records.push(pending[..offset].to_vec());
        pending.drain(..offset + RECORD_END.len());
    }
    records
}

fn find_record_end(haystack: &[u8]) -> Option<usize> {
    if haystack.len() < RECORD_END.len() {
        return None;
    }
    haystack
        .windows(RECORD_END.len())
        .position(|window| window == RECORD_END)
}

fn deliver_record(bin: &str, record: &[u8], cb: &impl Fn(String)) {
    let Ok(text) = std::str::from_utf8(record) else {
        return;
    };
    let Some(text) = sanitize_clipboard_text(text.to_owned()) else {
        return;
    };
    // The watch stream carries whatever text became active, so the
    // password-manager guard has to run here as well: one short type check per
    // change is far cheaper than the old per-tick double spawn.
    if wl_paste_is_private_with_bin(bin) {
        return;
    }
    cb(text);
}

/// `text/uri-list` body for `paths`: one `file://` URI per line, CRLF
/// terminated (RFC 2483), with path bytes percent-encoded per RFC 8089/3986.
fn format_uri_list<P: AsRef<Path>>(paths: &[P]) -> Result<String, String> {
    if paths.is_empty() {
        return Err("refusing to copy an empty file list".to_owned());
    }
    let mut out = String::new();
    for path in paths {
        let path = path.as_ref();
        if !path.is_absolute() {
            return Err(format!(
                "clipboard file path must be absolute: {}",
                path.display()
            ));
        }
        use std::os::unix::ffi::OsStrExt;
        out.push_str("file://");
        percent_encode_path(path.as_os_str().as_bytes(), &mut out);
        out.push_str("\r\n");
    }
    Ok(out)
}

fn percent_encode_path(bytes: &[u8], out: &mut String) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for &byte in bytes {
        // Unreserved characters plus `/` stay readable; everything else
        // (space, `%`, `#`, `?`, non-ASCII) has to be escaped or the URI is not
        // round-trippable.
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(HEX[usize::from(byte >> 4)] as char);
            out.push(HEX[usize::from(byte & 0x0f)] as char);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn constructs_without_panicking_headless() {
        let cb = LinuxClipboard::new();
        // In headless/sandboxed environments without display, read_text returns None cleanly.
        let _ = cb.read_text();
    }

    #[test]
    fn sanitize_skips_empty_whitespace_and_oversized_entries() {
        assert_eq!(sanitize_clipboard_text(String::new()), None);
        assert_eq!(sanitize_clipboard_text("   \n\t  ".to_owned()), None);
        assert_eq!(
            sanitize_clipboard_text("a".repeat(MAX_CLIPBOARD_BYTES + 1)),
            None
        );
        let at_limit = "a".repeat(MAX_CLIPBOARD_BYTES);
        assert_eq!(sanitize_clipboard_text(at_limit.clone()), Some(at_limit));
    }

    #[test]
    fn private_hint_blocks_both_clipboard_backends() {
        // The password-manager hint wins over arboard: the reader must never
        // run, so the secret is never captured.
        let called = std::cell::Cell::new(false);
        let private = read_text_guarded(true, || {
            called.set(true);
            Some("hunter2".to_owned())
        });
        assert_eq!(private, None);
        assert!(!called.get(), "no backend may be read for a private entry");

        // Without the hint the same reader is used, so the guard is the only
        // reason a private entry is skipped.
        let public = read_text_guarded(false, || Some("public text".to_owned()));
        assert_eq!(public, Some("public text".to_owned()));
    }

    #[test]
    fn detects_private_password_manager_mime_hint() {
        assert!(is_private_mime_list(
            "text/plain;charset=utf-8\nx-kde-passwordManagerHint\n"
        ));
        assert!(is_private_mime_list("X-KDE-PASSWORDMANAGERHINT\n"));
        assert!(!is_private_mime_list(
            "text/plain;charset=utf-8\nUTF8_STRING\n"
        ));
    }

    #[test]
    fn write_text_rejects_oversized_payload() {
        let mut cb = LinuxClipboard::new();
        let oversized = "x".repeat(MAX_CLIPBOARD_BYTES + 1);
        let err = cb.write_text(&oversized).unwrap_err();
        assert!(err.contains("byte limit"));
    }

    #[test]
    fn missing_wl_clipboard_binaries_degrade_gracefully() {
        assert!(!wl_paste_is_private_with_bin("/nonexistent/venu-wl-paste"));
        assert_eq!(wl_paste_text_with_bin("/nonexistent/venu-wl-paste"), None);
        let err = wl_copy_text_with_bin("/nonexistent/venu-wl-copy", "hello").unwrap_err();
        assert!(err.contains("failed to spawn"));
    }

    #[test]
    fn formats_text_uri_list_with_percent_encoding() {
        let single = format_uri_list(&[PathBuf::from("/home/efe/My Documents/a b.png")])
            .expect("absolute path encodes");
        assert_eq!(single, "file:///home/efe/My%20Documents/a%20b.png\r\n");

        let two = format_uri_list(&[Path::new("/tmp/one.txt"), Path::new("/tmp/two.txt")])
            .expect("absolute paths encode");
        assert_eq!(two, "file:///tmp/one.txt\r\nfile:///tmp/two.txt\r\n");
    }

    #[test]
    fn percent_encodes_non_ascii_and_reserved_bytes() {
        let list = format_uri_list(&[Path::new("/tmp/çay 100%.txt")]).expect("encodes");
        assert_eq!(list, "file:///tmp/%C3%A7ay%20100%25.txt\r\n");
    }

    #[test]
    fn rejects_relative_and_empty_file_lists() {
        assert!(format_uri_list::<PathBuf>(&[]).is_err());
        let cb = LinuxClipboard::new();
        assert!(cb.copy_files(&[Path::new("relative/file.txt")]).is_err());
        assert!(cb.copy_files::<PathBuf>(&[]).is_err());
    }

    #[test]
    fn bounded_runner_returns_output_within_timeout() {
        let run = run_bounded(
            "/bin/sh",
            &["-c", "printf hi"],
            None,
            Duration::from_secs(2),
        )
        .ok()
        .expect("sh exits");
        assert!(run.status.success());
        assert_eq!(run.stdout, b"hi");

        // stdin is forwarded, which is the wl-copy path.
        let echoed = run_bounded(
            "/bin/sh",
            &["-c", "cat"],
            Some(b"payload"),
            Duration::from_secs(2),
        )
        .ok()
        .expect("cat exits");
        assert_eq!(echoed.stdout, b"payload");
    }

    #[test]
    fn bounded_runner_gives_up_on_a_hung_child() {
        let started = Instant::now();
        let outcome = run_bounded("/bin/sleep", &["30"], None, Duration::from_millis(150));
        assert!(matches!(outcome, Err(RunError::Timeout)));
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "must not wait for the child, took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn bounded_runner_reports_a_missing_binary() {
        let outcome = run_bounded(
            "/nonexistent/venu-wl-paste",
            &[],
            None,
            Duration::from_millis(50),
        );
        assert!(matches!(outcome, Err(RunError::Spawn(_))));
    }

    #[test]
    fn watch_without_wl_paste_reports_unavailable() {
        // No retry loop may be started when the binary is missing.
        let handle = start_watch_with_bin("/nonexistent/venu-wl-paste", |_| {});
        assert!(!handle.is_available());
        drop(handle);
    }

    #[test]
    fn watch_records_split_on_the_separator_across_chunks() {
        let mut pending = b"alpha".to_vec();
        assert!(take_records(&mut pending).is_empty(), "record incomplete");
        pending.extend_from_slice(RECORD_END);
        pending.extend_from_slice(b"be");
        assert_eq!(take_records(&mut pending), vec![b"alpha".to_vec()]);
        pending.extend_from_slice(b"ta");
        pending.extend_from_slice(RECORD_END);
        assert_eq!(take_records(&mut pending), vec![b"beta".to_vec()]);
        assert!(pending.is_empty());
    }
}
