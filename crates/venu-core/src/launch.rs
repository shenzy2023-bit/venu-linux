//! Pure launch-mode selection so startup behavior can be checked without
//! starting a Windows window or tray thread.

pub fn settings_visible_from_args<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    args.into_iter().any(|arg| arg.as_ref() == "--settings")
}

/// Validates a URI or local filesystem path before passing it to an OS launcher.
///
/// Allows only `http://` / `https://` URLs with a non-empty host and no whitespace,
/// or local path syntax (no control characters, NUL bytes, leading `-`, or other URI schemes).
pub fn validate_open_target(target: &str) -> Result<String, &'static str> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Err("target is empty");
    }
    if trimmed.chars().any(char::is_control) {
        return Err("target contains control characters");
    }
    if trimmed.starts_with('-') {
        return Err("target must not start with '-'");
    }

    let first_slash = trimmed.find('/');
    let first_colon = trimmed.find(':');
    let has_scheme_prefix = match (first_colon, first_slash) {
        (Some(c), Some(s)) => c < s,
        (Some(_), None) => true,
        (None, _) => false,
    };

    if has_scheme_prefix {
        let lower = trimmed.to_ascii_lowercase();
        let rest = if lower.starts_with("http://") {
            &trimmed["http://".len()..]
        } else if lower.starts_with("https://") {
            &trimmed["https://".len()..]
        } else {
            return Err("only http and https URL schemes are allowed");
        };
        if trimmed.chars().any(char::is_whitespace) {
            return Err("URL must not contain whitespace");
        }
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        let host_port = authority
            .rsplit_once('@')
            .map_or(authority, |(_, host)| host);
        let host = host_port
            .strip_prefix('[')
            .and_then(|s| s.split(']').next())
            .unwrap_or_else(|| host_port.split(':').next().unwrap_or(""));
        if host.is_empty() {
            return Err("URL must contain a non-empty host");
        }
        return Ok(trimmed.to_owned());
    }

    Ok(trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::{settings_visible_from_args, validate_open_target};

    #[test]
    fn ordinary_launch_starts_quiet_and_settings_flag_opens_window() {
        assert!(!settings_visible_from_args(std::iter::empty::<&str>()));
        assert!(settings_visible_from_args(["--settings"]));
    }

    #[test]
    fn startup_and_minimized_keep_the_quiet_behavior() {
        assert!(!settings_visible_from_args(["--startup"]));
        assert!(!settings_visible_from_args(["--minimized"]));
    }

    #[test]
    fn explicit_settings_flag_wins_when_quiet_flags_are_also_present() {
        assert!(settings_visible_from_args(["--startup", "--settings"]));
        assert!(settings_visible_from_args(["--minimized", "--settings"]));
    }

    #[test]
    fn unrelated_arguments_do_not_open_settings() {
        assert!(!settings_visible_from_args(["--something-else"]));
    }

    #[test]
    fn validate_open_target_accepts_http_https_and_paths_and_rejects_unsafe_schemes() {
        assert_eq!(
            validate_open_target("  https://example.com/a?b=1  "),
            Ok("https://example.com/a?b=1".to_owned())
        );
        assert_eq!(
            validate_open_target("HTTP://localhost:8080/health"),
            Ok("HTTP://localhost:8080/health".to_owned())
        );
        assert_eq!(
            validate_open_target("/tmp/my:file.txt"),
            Ok("/tmp/my:file.txt".to_owned())
        );

        assert!(validate_open_target("").is_err());
        assert!(validate_open_target("   ").is_err());
        assert!(validate_open_target("--help").is_err());
        assert!(validate_open_target("-o").is_err());
        assert!(validate_open_target("javascript:alert(1)").is_err());
        assert!(validate_open_target("file:///etc/passwd").is_err());
        assert!(validate_open_target("ssh://user@host").is_err());
        assert!(validate_open_target("smb://server/share").is_err());
        assert!(validate_open_target("data:text/html,hi").is_err());
        assert!(validate_open_target("https://").is_err());
        assert!(validate_open_target("https:///path").is_err());
        assert!(validate_open_target("https://example.com/with space").is_err());
        assert!(validate_open_target("bad\0path").is_err());
        assert!(validate_open_target("bad\npath").is_err());
    }
}
