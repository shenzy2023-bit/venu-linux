//! Idempotent, reversible CLI hook wiring for Claude Code, Codex CLI, and Antigravity.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Map, Value};

/// Monotonic suffix keeping sibling temp files unique within a process.
static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(1);

const VENU_HOOK_SCRIPTS: &[&str] = &[
    "claude-activity.sh",
    "claude-notify.sh",
    "claude-usage.sh",
    "codex-notify.sh",
    "antigravity-notify.sh",
];

/// Options controlling [`run_setup_hooks`].
#[derive(Debug, Clone, Default)]
pub struct SetupHooksOptions {
    pub dry_run: bool,
    pub remove: bool,
    pub home_override: Option<PathBuf>,
    pub hooks_dir_override: Option<PathBuf>,
}

/// Summary of planned or executed hook wiring actions.
#[derive(Debug, Clone, Default)]
pub struct SetupHooksReport {
    pub hooks_dir: PathBuf,
    pub dry_run: bool,
    pub remove: bool,
    pub actions: Vec<String>,
    pub warnings: Vec<String>,
    pub backups: Vec<PathBuf>,
}

impl SetupHooksReport {
    /// Formats a human-readable summary for CLI output.
    pub fn format_summary(&self) -> String {
        let mut out = String::new();
        let mode = match (self.dry_run, self.remove) {
            (true, true) => "dry-run remove",
            (true, false) => "dry-run setup",
            (false, true) => "remove",
            (false, false) => "setup",
        };
        out.push_str(&format!(
            "Venu hook {mode} (hooks_dir: {})\n",
            self.hooks_dir.display()
        ));
        if self.actions.is_empty() {
            out.push_str("  No changes needed.\n");
        } else {
            for action in &self.actions {
                out.push_str(&format!("  - {action}\n"));
            }
        }
        for backup in &self.backups {
            out.push_str(&format!("  backup: {}\n", backup.display()));
        }
        for warning in &self.warnings {
            out.push_str(&format!("  warning: {warning}\n"));
        }
        out
    }
}

/// Wires or removes Venu hooks for Claude Code, Codex CLI, and Antigravity.
pub fn run_setup_hooks(opts: &SetupHooksOptions) -> Result<SetupHooksReport, String> {
    let home = resolve_home(opts.home_override.as_deref())?;
    let hooks_dir = resolve_hooks_dir(opts.hooks_dir_override.as_deref(), &home);

    let mut report = SetupHooksReport {
        hooks_dir: hooks_dir.clone(),
        dry_run: opts.dry_run,
        remove: opts.remove,
        ..Default::default()
    };

    configure_claude_code(&home, &hooks_dir, opts, &mut report)?;
    configure_codex_cli(&home, &hooks_dir, opts, &mut report)?;
    configure_antigravity(&home, &hooks_dir, opts, &mut report)?;

    Ok(report)
}

fn resolve_home(home_override: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(home) = home_override {
        return Ok(home.to_path_buf());
    }
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| "HOME environment variable is not set".to_string())
}

fn resolve_hooks_dir(override_dir: Option<&Path>, home: &Path) -> PathBuf {
    if let Some(dir) = override_dir {
        return dir.to_path_buf();
    }

    let installed_dir = home.join(".local/share/venu/hooks");
    if all_expected_scripts_exist(&installed_dir) {
        return installed_dir;
    }

    let manifest_repo_dir =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/notch-hooks");
    if manifest_repo_dir.is_dir() {
        return fs::canonicalize(&manifest_repo_dir).unwrap_or(manifest_repo_dir);
    }

    if let Ok(cwd) = std::env::current_dir() {
        let cwd_hooks = cwd.join("scripts/notch-hooks");
        if cwd_hooks.is_dir() {
            return fs::canonicalize(&cwd_hooks).unwrap_or(cwd_hooks);
        }
    }

    installed_dir
}

fn all_expected_scripts_exist(dir: &Path) -> bool {
    VENU_HOOK_SCRIPTS
        .iter()
        .all(|script| dir.join(script).is_file())
}

fn is_venu_command(cmd: &str) -> bool {
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return false;
    }
    let file_name = Path::new(trimmed)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(trimmed);
    VENU_HOOK_SCRIPTS.contains(&file_name)
}

fn script_path(hooks_dir: &Path, script: &str) -> String {
    hooks_dir.join(script).to_string_lossy().into_owned()
}

fn write_with_backup(
    path: &Path,
    new_content: &str,
    dry_run: bool,
    report: &mut SetupHooksReport,
) -> Result<(), String> {
    let existing = match fs::read_to_string(path) {
        Ok(s) => Some(s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("failed to read {}: {e}", path.display())),
    };

    if existing.as_deref() == Some(new_content) {
        return Ok(());
    }

    let verb = if dry_run { "would update" } else { "updated" };
    let verb_create = if dry_run { "would create" } else { "created" };

    if existing.is_some() {
        let backup_path = backup_path_for(path);
        if !backup_path.exists() {
            if !dry_run {
                fs::copy(path, &backup_path).map_err(|e| {
                    format!("failed to create backup {}: {e}", backup_path.display())
                })?;
            }
            report.backups.push(backup_path);
        }
        report.actions.push(format!("{verb} {}", path.display()));
    } else {
        report
            .actions
            .push(format!("{verb_create} {}", path.display()));
    }

    if !dry_run {
        write_file_atomically(path, new_content)?;
    }

    Ok(())
}

/// Writes `content` to `path` through a sibling temp file plus `fs::rename`,
/// so an interrupted run never leaves a truncated `settings.json`, `config.toml`
/// or hook script. Existing permissions are carried over to the new file.
fn write_file_atomically(path: &Path, content: &str) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .map_err(|e| format!("failed to create directory {}: {e}", parent.display()))?;

    let existing_permissions = fs::metadata(path).ok().map(|m| m.permissions());
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("venu-file");

    for _ in 0..8 {
        let unique = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let tmp_path = parent.join(format!(
            ".{file_name}.venu-tmp.{}.{unique}",
            std::process::id()
        ));
        let mut file = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
        {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(format!("failed to write {}: {err}", path.display()));
            }
        };

        let result = file
            .write_all(content.as_bytes())
            .and_then(|()| file.sync_all())
            .and_then(|()| {
                if let Some(permissions) = existing_permissions.clone() {
                    fs::set_permissions(&tmp_path, permissions)?;
                }
                fs::rename(&tmp_path, path)
            });
        if let Err(err) = result {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!("failed to write {}: {err}", path.display()));
        }
        return Ok(());
    }

    Err(format!(
        "failed to write {}: could not create a temp file",
        path.display()
    ))
}

fn backup_path_for(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".venu-bak");
    PathBuf::from(os)
}

fn read_json_object_or_empty(path: &Path) -> Result<(Map<String, Value>, bool), String> {
    match fs::read_to_string(path) {
        Ok(raw) => {
            if raw.trim().is_empty() {
                return Ok((Map::new(), true));
            }
            let val: Value = serde_json::from_str(&raw)
                .map_err(|e| format!("invalid JSON in {}: {e}", path.display()))?;
            match val {
                Value::Object(map) => Ok((map, true)),
                _ => Err(format!(
                    "expected JSON object at root of {}",
                    path.display()
                )),
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((Map::new(), false)),
        Err(e) => Err(format!("failed to read {}: {e}", path.display())),
    }
}

fn ensure_command_hook(
    hooks_obj: &mut Map<String, Value>,
    event: &str,
    desired_cmd: &str,
    warnings: &mut Vec<String>,
) {
    let event_entry = hooks_obj
        .entry(event.to_string())
        .or_insert_with(|| Value::Array(Vec::new()));

    let Some(matchers) = event_entry.as_array_mut() else {
        warnings.push(format!(
            "hooks.{event} is not an array; skipping Venu hook registration"
        ));
        return;
    };

    let mut found = false;
    for matcher in matchers.iter_mut() {
        let Some(matcher_obj) = matcher.as_object_mut() else {
            continue;
        };
        let Some(inner_hooks) = matcher_obj.get_mut("hooks").and_then(Value::as_array_mut) else {
            continue;
        };
        for hook in inner_hooks.iter_mut() {
            let Some(hook_obj) = hook.as_object_mut() else {
                continue;
            };
            let is_cmd = hook_obj
                .get("type")
                .and_then(Value::as_str)
                .map(|t| t == "command")
                .unwrap_or(false);
            let cmd = hook_obj
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or("");
            if is_cmd && is_venu_command(cmd) && !found {
                hook_obj.insert(
                    "command".to_string(),
                    Value::String(desired_cmd.to_string()),
                );
                found = true;
            }
        }
    }

    if !found {
        matchers.push(json!({
            "hooks": [
                {
                    "type": "command",
                    "command": desired_cmd
                }
            ]
        }));
    }
}

fn remove_venu_hooks_for_event(hooks_obj: &mut Map<String, Value>, event: &str) {
    let Some(Value::Array(matchers)) = hooks_obj.get_mut(event) else {
        return;
    };

    matchers.retain_mut(|matcher| {
        let Some(matcher_obj) = matcher.as_object_mut() else {
            return true;
        };
        let Some(inner_hooks) = matcher_obj.get_mut("hooks").and_then(Value::as_array_mut) else {
            return true;
        };
        inner_hooks.retain(|hook| {
            let cmd = hook
                .as_object()
                .and_then(|o| o.get("command"))
                .and_then(Value::as_str)
                .unwrap_or("");
            !is_venu_command(cmd)
        });
        !inner_hooks.is_empty()
    });

    if matchers.is_empty() {
        hooks_obj.remove(event);
    }
}

fn configure_claude_code(
    home: &Path,
    hooks_dir: &Path,
    opts: &SetupHooksOptions,
    report: &mut SetupHooksReport,
) -> Result<(), String> {
    let path = home.join(".claude/settings.json");
    let (mut root, existed) = read_json_object_or_empty(&path)?;
    if opts.remove && !existed {
        return Ok(());
    }

    let original_json = serde_json::to_string_pretty(&Value::Object(root.clone()))
        .map_err(|e| format!("failed to serialize JSON: {e}"))?;

    let activity_cmd = script_path(hooks_dir, "claude-activity.sh");
    let notify_cmd = script_path(hooks_dir, "claude-notify.sh");
    let usage_cmd = script_path(hooks_dir, "claude-usage.sh");

    if opts.remove {
        if let Some(Value::Object(hooks_obj)) = root.get_mut("hooks") {
            remove_venu_hooks_for_event(hooks_obj, "UserPromptSubmit");
            remove_venu_hooks_for_event(hooks_obj, "Notification");
            remove_venu_hooks_for_event(hooks_obj, "Stop");
            if hooks_obj.is_empty() {
                root.remove("hooks");
            }
        }
        if let Some(status_line) = root.get("statusLine").and_then(Value::as_object) {
            let cmd = status_line
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or("");
            if is_venu_command(cmd) {
                root.remove("statusLine");
            }
        }
    } else {
        if !root.contains_key("hooks") {
            root.insert("hooks".to_string(), Value::Object(Map::new()));
        }
        match root.get_mut("hooks") {
            Some(Value::Object(hooks_obj)) => {
                ensure_command_hook(
                    hooks_obj,
                    "UserPromptSubmit",
                    &activity_cmd,
                    &mut report.warnings,
                );
                ensure_command_hook(hooks_obj, "Notification", &notify_cmd, &mut report.warnings);
                ensure_command_hook(hooks_obj, "Stop", &notify_cmd, &mut report.warnings);
            }
            _ => {
                report.warnings.push(format!(
                    "{}: `hooks` is not a JSON object; skipping Claude Code hooks",
                    path.display()
                ));
            }
        }

        match root.get("statusLine") {
            None => {
                root.insert(
                    "statusLine".to_string(),
                    json!({
                        "type": "command",
                        "command": usage_cmd
                    }),
                );
            }
            Some(Value::Object(obj))
                if obj
                    .get("command")
                    .and_then(Value::as_str)
                    .map(is_venu_command)
                    .unwrap_or(false) =>
            {
                root.insert(
                    "statusLine".to_string(),
                    json!({
                        "type": "command",
                        "command": usage_cmd
                    }),
                );
            }
            Some(_) => {
                report.warnings.push(format!(
                    "{}: existing non-Venu `statusLine` preserved",
                    path.display()
                ));
            }
        }
    }

    let updated_json = serde_json::to_string_pretty(&Value::Object(root))
        .map_err(|e| format!("failed to serialize JSON: {e}"))?;
    if existed && updated_json == original_json {
        return Ok(());
    }

    let formatted = format!("{updated_json}\n");
    write_with_backup(&path, &formatted, opts.dry_run, report)
}

fn configure_antigravity(
    home: &Path,
    hooks_dir: &Path,
    opts: &SetupHooksOptions,
    report: &mut SetupHooksReport,
) -> Result<(), String> {
    let path = home.join(".gemini/config/hooks.json");
    let (mut root, existed) = read_json_object_or_empty(&path)?;
    if opts.remove && !existed {
        return Ok(());
    }

    let original_json = serde_json::to_string_pretty(&Value::Object(root.clone()))
        .map_err(|e| format!("failed to serialize JSON: {e}"))?;
    let notify_cmd = script_path(hooks_dir, "antigravity-notify.sh");

    if opts.remove {
        if let Some(Value::Object(hooks_obj)) = root.get_mut("hooks") {
            remove_venu_hooks_for_event(hooks_obj, "Stop");
            if hooks_obj.is_empty() {
                root.remove("hooks");
            }
        }
    } else {
        if !root.contains_key("hooks") {
            root.insert("hooks".to_string(), Value::Object(Map::new()));
        }
        match root.get_mut("hooks") {
            Some(Value::Object(hooks_obj)) => {
                ensure_command_hook(hooks_obj, "Stop", &notify_cmd, &mut report.warnings);
            }
            _ => {
                report.warnings.push(format!(
                    "{}: `hooks` is not a JSON object; skipping Antigravity hooks",
                    path.display()
                ));
            }
        }
    }

    let updated_json = serde_json::to_string_pretty(&Value::Object(root))
        .map_err(|e| format!("failed to serialize JSON: {e}"))?;
    if existed && updated_json == original_json {
        return Ok(());
    }

    let formatted = format!("{updated_json}\n");
    write_with_backup(&path, &formatted, opts.dry_run, report)
}

fn configure_codex_cli(
    home: &Path,
    hooks_dir: &Path,
    opts: &SetupHooksOptions,
    report: &mut SetupHooksReport,
) -> Result<(), String> {
    let path = home.join(".codex/config.toml");
    let existing = match fs::read_to_string(&path) {
        Ok(s) => Some(s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("failed to read {}: {e}", path.display())),
    };

    if opts.remove && existing.is_none() {
        return Ok(());
    }

    let codex_cmd = script_path(hooks_dir, "codex-notify.sh");
    let serialized_cmd = serde_json::to_string(&codex_cmd)
        .map_err(|e| format!("failed to serialize codex hook path: {e}"))?;
    let desired_line = format!("notify = [{serialized_cmd}]");
    let content = existing.unwrap_or_default();

    let updated = update_codex_toml(&content, &desired_line, opts.remove, &path, report);
    if updated == content && path.exists() {
        return Ok(());
    }
    if opts.remove && updated == content {
        return Ok(());
    }

    write_with_backup(&path, &updated, opts.dry_run, report)
}

fn is_toml_section_header(trimmed: &str) -> bool {
    trimmed.starts_with('[') && !trimmed.starts_with("[[") || trimmed.starts_with("[[")
}

fn is_top_level_notify_line(trimmed: &str) -> bool {
    if let Some(rest) = trimmed.strip_prefix("notify") {
        let rest = rest.trim_start();
        return rest.starts_with('=');
    }
    false
}

fn find_top_level_notify_span(lines: &[&str]) -> Option<(usize, usize)> {
    let mut first_section = lines.len();
    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if is_toml_section_header(trimmed) {
            first_section = idx;
            break;
        }
    }

    for (idx, line) in lines[..first_section].iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if is_top_level_notify_line(trimmed) {
            // Handle single-line or multi-line array values.
            let mut end = idx;
            let after_eq = trimmed
                .split_once('=')
                .map(|(_, rhs)| rhs.trim())
                .unwrap_or("");
            if after_eq.starts_with('[') && !after_eq.contains(']') {
                for (j, next_line) in lines[idx + 1..first_section].iter().enumerate() {
                    end = idx + 1 + j;
                    if next_line.contains(']') {
                        break;
                    }
                }
            }
            return Some((idx, end));
        }
    }
    None
}

fn update_codex_toml(
    content: &str,
    desired_line: &str,
    remove: bool,
    path: &Path,
    report: &mut SetupHooksReport,
) -> String {
    let had_trailing_newline = content.ends_with('\n');
    let mut lines: Vec<String> = if content.is_empty() {
        Vec::new()
    } else {
        content.lines().map(ToString::to_string).collect()
    };

    let line_refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    if let Some((start, end)) = find_top_level_notify_span(&line_refs) {
        let existing_block = lines[start..=end].join("\n");
        let is_venu = existing_block.contains("codex-notify.sh");
        if is_venu {
            if remove {
                lines.drain(start..=end);
            } else {
                if existing_block == desired_line {
                    return content.to_string();
                }
                lines.splice(start..=end, std::iter::once(desired_line.to_string()));
            }
        } else {
            if !remove {
                report.warnings.push(format!(
                    "{}: existing non-Venu `notify` preserved",
                    path.display()
                ));
            }
            return content.to_string();
        }
    } else if !remove {
        let insert_idx = lines
            .iter()
            .position(|line| {
                let t = line.trim();
                !t.is_empty() && !t.starts_with('#') && is_toml_section_header(t)
            })
            .unwrap_or(lines.len());
        lines.insert(insert_idx, desired_line.to_string());
    }

    if lines.is_empty() {
        return String::new();
    }

    let mut out = lines.join("\n");
    if had_trailing_newline || !content.is_empty() || !remove {
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_ID: AtomicU64 = AtomicU64::new(1);

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new(label: &str) -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "venu-hooks-test-{}-{}-{}",
                label,
                std::process::id(),
                id
            ));
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn create_dummy_hooks(dir: &Path) {
        fs::create_dir_all(dir).unwrap();
        for script in VENU_HOOK_SCRIPTS {
            fs::write(dir.join(script), "#!/usr/bin/env bash\nexit 0\n").unwrap();
        }
    }

    #[test]
    fn fresh_setup_creates_valid_json_and_toml_entries() {
        let temp = TestDir::new("fresh");
        let home = temp.path().join("home");
        let hooks = temp.path().join("hooks");
        fs::create_dir_all(&home).unwrap();
        create_dummy_hooks(&hooks);

        let opts = SetupHooksOptions {
            dry_run: false,
            remove: false,
            home_override: Some(home.clone()),
            hooks_dir_override: Some(hooks.clone()),
        };

        let report = run_setup_hooks(&opts).unwrap();
        assert!(
            report.warnings.is_empty(),
            "warnings: {:?}",
            report.warnings
        );
        assert_eq!(report.actions.len(), 3);

        let claude_raw = fs::read_to_string(home.join(".claude/settings.json")).unwrap();
        let claude: Value = serde_json::from_str(&claude_raw).unwrap();
        assert_eq!(
            claude["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"],
            hooks.join("claude-activity.sh").to_string_lossy().as_ref()
        );
        assert_eq!(
            claude["hooks"]["Notification"][0]["hooks"][0]["command"],
            hooks.join("claude-notify.sh").to_string_lossy().as_ref()
        );
        assert_eq!(
            claude["hooks"]["Stop"][0]["hooks"][0]["command"],
            hooks.join("claude-notify.sh").to_string_lossy().as_ref()
        );
        assert_eq!(
            claude["statusLine"]["command"],
            hooks.join("claude-usage.sh").to_string_lossy().as_ref()
        );

        let codex_raw = fs::read_to_string(home.join(".codex/config.toml")).unwrap();
        let expected_codex = format!(
            "notify = [{}]",
            serde_json::to_string(&hooks.join("codex-notify.sh").to_string_lossy().as_ref())
                .unwrap()
        );
        assert!(codex_raw.contains(&expected_codex));

        let agy_raw = fs::read_to_string(home.join(".gemini/config/hooks.json")).unwrap();
        let agy: Value = serde_json::from_str(&agy_raw).unwrap();
        assert_eq!(
            agy["hooks"]["Stop"][0]["hooks"][0]["command"],
            hooks
                .join("antigravity-notify.sh")
                .to_string_lossy()
                .as_ref()
        );
    }

    #[test]
    fn running_twice_is_idempotent() {
        let temp = TestDir::new("idempotent");
        let home = temp.path().join("home");
        let hooks = temp.path().join("hooks");
        fs::create_dir_all(&home).unwrap();
        create_dummy_hooks(&hooks);

        let opts = SetupHooksOptions {
            dry_run: false,
            remove: false,
            home_override: Some(home.clone()),
            hooks_dir_override: Some(hooks),
        };

        let first = run_setup_hooks(&opts).unwrap();
        assert_eq!(first.actions.len(), 3);

        let second = run_setup_hooks(&opts).unwrap();
        assert!(second.actions.is_empty(), "actions: {:?}", second.actions);
        assert!(second.backups.is_empty());

        let claude: Value =
            serde_json::from_str(&fs::read_to_string(home.join(".claude/settings.json")).unwrap())
                .unwrap();
        assert_eq!(
            claude["hooks"]["UserPromptSubmit"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(claude["hooks"]["Notification"].as_array().unwrap().len(), 1);
        assert_eq!(claude["hooks"]["Stop"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn preserves_existing_keys_and_warns_without_clobbering_custom_statusline_or_notify() {
        let temp = TestDir::new("preserve");
        let home = temp.path().join("home");
        let hooks = temp.path().join("hooks");
        fs::create_dir_all(home.join(".claude")).unwrap();
        fs::create_dir_all(home.join(".codex")).unwrap();
        fs::create_dir_all(home.join(".gemini/config")).unwrap();
        create_dummy_hooks(&hooks);

        fs::write(
            home.join(".claude/settings.json"),
            r#"{
  "theme": "dark",
  "statusLine": {
    "type": "command",
    "command": "/usr/local/bin/my-statusline.sh"
  },
  "hooks": {
    "Stop": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "/usr/local/bin/other-stop.sh"
          }
        ]
      }
    ]
  }
}
"#,
        )
        .unwrap();

        fs::write(
            home.join(".codex/config.toml"),
            "model = \"gpt-6-luna\"\nnotify = [\"/usr/local/bin/custom-notify.sh\"]\n[tui]\nscreen_reader_detection_done = true\n",
        )
        .unwrap();

        fs::write(
            home.join(".gemini/config/hooks.json"),
            r#"{"customKey": 42}"#,
        )
        .unwrap();

        let opts = SetupHooksOptions {
            dry_run: false,
            remove: false,
            home_override: Some(home.clone()),
            hooks_dir_override: Some(hooks),
        };

        let report = run_setup_hooks(&opts).unwrap();
        assert_eq!(report.warnings.len(), 2, "warnings: {:?}", report.warnings);

        let claude: Value =
            serde_json::from_str(&fs::read_to_string(home.join(".claude/settings.json")).unwrap())
                .unwrap();
        assert_eq!(claude["theme"], "dark");
        assert_eq!(
            claude["statusLine"]["command"],
            "/usr/local/bin/my-statusline.sh"
        );
        let stop_hooks = claude["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop_hooks.len(), 2);
        assert_eq!(
            stop_hooks[0]["hooks"][0]["command"],
            "/usr/local/bin/other-stop.sh"
        );

        let codex = fs::read_to_string(home.join(".codex/config.toml")).unwrap();
        assert!(codex.contains("/usr/local/bin/custom-notify.sh"));
        assert!(!codex.contains("codex-notify.sh"));

        let agy: Value = serde_json::from_str(
            &fs::read_to_string(home.join(".gemini/config/hooks.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(agy["customKey"], 42);
        assert!(home.join(".claude/settings.json.venu-bak").exists());
    }

    #[test]
    fn settings_written_atomically_keep_permissions_and_leave_no_temp_files() {
        let temp = TestDir::new("atomic");
        let home = temp.path().join("home");
        let hooks = temp.path().join("hooks");
        let claude_dir = home.join(".claude");
        fs::create_dir_all(&claude_dir).unwrap();
        create_dummy_hooks(&hooks);

        let settings = claude_dir.join("settings.json");
        fs::write(&settings, r#"{"theme":"dark"}"#).unwrap();
        fs::set_permissions(&settings, fs::Permissions::from_mode(0o600)).unwrap();

        let opts = SetupHooksOptions {
            dry_run: false,
            remove: false,
            home_override: Some(home.clone()),
            hooks_dir_override: Some(hooks),
        };
        run_setup_hooks(&opts).unwrap();

        let mode = fs::metadata(&settings).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "existing permissions must be preserved");
        let rewritten: Value = serde_json::from_str(&fs::read_to_string(&settings).unwrap())
            .expect("settings.json must stay valid JSON");
        assert_eq!(rewritten["theme"], "dark");
        assert!(rewritten["hooks"]["Stop"].is_array());

        let leftovers: Vec<String> = fs::read_dir(&claude_dir)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".venu-tmp."))
            .collect();
        assert!(leftovers.is_empty(), "temp leftovers: {leftovers:?}");
    }

    #[test]
    fn dry_run_writes_nothing() {
        let temp = TestDir::new("dryrun");
        let home = temp.path().join("home");
        let hooks = temp.path().join("hooks");
        fs::create_dir_all(&home).unwrap();
        create_dummy_hooks(&hooks);

        let opts = SetupHooksOptions {
            dry_run: true,
            remove: false,
            home_override: Some(home.clone()),
            hooks_dir_override: Some(hooks),
        };

        let report = run_setup_hooks(&opts).unwrap();
        assert_eq!(report.actions.len(), 3);
        assert!(!home.join(".claude").exists());
        assert!(!home.join(".codex").exists());
        assert!(!home.join(".gemini").exists());
    }

    #[test]
    fn remove_removes_only_venu_hooks_cleanly() {
        let temp = TestDir::new("remove");
        let home = temp.path().join("home");
        let hooks = temp.path().join("hooks");
        fs::create_dir_all(home.join(".claude")).unwrap();
        fs::create_dir_all(home.join(".codex")).unwrap();
        create_dummy_hooks(&hooks);

        fs::write(
            home.join(".claude/settings.json"),
            r#"{
  "theme": "dark",
  "hooks": {
    "Stop": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "/usr/local/bin/other-stop.sh"
          }
        ]
      }
    ]
  }
}
"#,
        )
        .unwrap();

        fs::write(
            home.join(".codex/config.toml"),
            "model = \"gpt-6-luna\"\n[tui]\nscreen_reader_detection_done = true\n",
        )
        .unwrap();

        let setup_opts = SetupHooksOptions {
            dry_run: false,
            remove: false,
            home_override: Some(home.clone()),
            hooks_dir_override: Some(hooks.clone()),
        };
        run_setup_hooks(&setup_opts).unwrap();

        // Verify Codex notify was placed before [tui]
        let codex_after_setup = fs::read_to_string(home.join(".codex/config.toml")).unwrap();
        let notify_pos = codex_after_setup.find("notify =").unwrap();
        let tui_pos = codex_after_setup.find("[tui]").unwrap();
        assert!(notify_pos < tui_pos);

        let remove_opts = SetupHooksOptions {
            dry_run: false,
            remove: true,
            home_override: Some(home.clone()),
            hooks_dir_override: Some(hooks),
        };
        run_setup_hooks(&remove_opts).unwrap();

        let claude: Value =
            serde_json::from_str(&fs::read_to_string(home.join(".claude/settings.json")).unwrap())
                .unwrap();
        assert_eq!(claude["theme"], "dark");
        assert!(claude.get("statusLine").is_none());
        assert!(claude["hooks"].get("UserPromptSubmit").is_none());
        assert!(claude["hooks"].get("Notification").is_none());
        assert_eq!(claude["hooks"]["Stop"].as_array().unwrap().len(), 1);
        assert_eq!(
            claude["hooks"]["Stop"][0]["hooks"][0]["command"],
            "/usr/local/bin/other-stop.sh"
        );

        let codex_after_remove = fs::read_to_string(home.join(".codex/config.toml")).unwrap();
        assert!(!codex_after_remove.contains("codex-notify.sh"));
        assert!(codex_after_remove.contains("model = \"gpt-6-luna\""));
        assert!(codex_after_remove.contains("[tui]"));

        let agy: Value = serde_json::from_str(
            &fs::read_to_string(home.join(".gemini/config/hooks.json")).unwrap(),
        )
        .unwrap();
        assert!(agy.get("hooks").is_none());
    }
}
