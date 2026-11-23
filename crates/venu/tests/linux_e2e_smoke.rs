#![cfg(target_os = "linux")]

use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use venu_platform_linux::ipc::{ControlCommand, ControlServer};

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

struct TempEnv {
    root: PathBuf,
    home: PathBuf,
    runtime_dir: PathBuf,
    config_home: PathBuf,
    cache_home: PathBuf,
    data_home: PathBuf,
}

impl TempEnv {
    fn new() -> Self {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("venu-e2e-{}-{id}", std::process::id()));
        let env = Self {
            home: root.join("home"),
            runtime_dir: root.join("run"),
            config_home: root.join("cfg"),
            cache_home: root.join("cache"),
            data_home: root.join("data"),
            root,
        };
        fs::create_dir_all(&env.home).expect("create isolated home");
        fs::create_dir_all(&env.runtime_dir).expect("create isolated runtime directory");
        fs::set_permissions(&env.runtime_dir, fs::Permissions::from_mode(0o700))
            .expect("secure isolated runtime directory");
        fs::create_dir_all(&env.config_home).expect("create isolated config directory");
        fs::create_dir_all(&env.cache_home).expect("create isolated cache directory");
        fs::create_dir_all(&env.data_home).expect("create isolated data directory");
        env
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_venu"));
        command
            .env("HOME", &self.home)
            .env("XDG_RUNTIME_DIR", &self.runtime_dir)
            .env("XDG_CONFIG_HOME", &self.config_home)
            .env("XDG_CACHE_HOME", &self.cache_home)
            .env("XDG_DATA_HOME", &self.data_home)
            .env_remove("VENU_SETTINGS_CHILD")
            .env_remove("LOCALAPPDATA")
            .env_remove("APPDATA");
        command
    }
}

impl Drop for TempEnv {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn output(command: &mut Command) -> Output {
    command.output().expect("run Venu command")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn assert_success(result: &Output) {
    assert!(
        result.status.success(),
        "expected success; stdout: {}\nstderr: {}",
        text(&result.stdout),
        text(&result.stderr)
    );
}

#[test]
fn setup_hooks_dry_run_apply_and_remove_roundtrip() {
    let env = TempEnv::new();
    let hooks = env.home.join(".local/share/venu/hooks");
    fs::create_dir_all(&hooks).expect("create hook scripts directory");
    for name in [
        "claude-activity.sh",
        "claude-notify.sh",
        "claude-usage.sh",
        "codex-notify.sh",
        "antigravity-notify.sh",
    ] {
        let script = hooks.join(name);
        fs::write(&script, "#!/bin/sh\nexit 0\n").expect("write dummy hook script");
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755))
            .expect("make dummy hook executable");
    }

    let claude_dir = env.home.join(".claude");
    let codex_dir = env.home.join(".codex");
    let gemini_dir = env.home.join(".gemini");
    let claude = claude_dir.join("settings.json");
    let codex = codex_dir.join("config.toml");
    let gemini = gemini_dir.join("config/hooks.json");

    let dry_run = output(env.command().args(["--setup-hooks", "--dry-run"]));
    assert_success(&dry_run);
    assert!(text(&dry_run.stdout).contains("Venu hook dry-run setup"));
    assert!(!claude_dir.exists() && !claude.exists());
    assert!(!codex_dir.exists() && !codex.exists());
    assert!(!gemini_dir.exists() && !gemini.exists());

    let setup = output(env.command().arg("--setup-hooks"));
    assert_success(&setup);
    let claude_content = fs::read_to_string(&claude).expect("read Claude settings");
    let codex_content = fs::read_to_string(&codex).expect("read Codex config");
    let gemini_content = fs::read_to_string(&gemini).expect("read Antigravity hooks");
    for name in ["claude-activity.sh", "claude-notify.sh", "claude-usage.sh"] {
        assert!(
            claude_content.contains(name),
            "Claude config missing {name}"
        );
    }
    assert!(codex_content.contains("codex-notify.sh"));
    assert!(gemini_content.contains("antigravity-notify.sh"));

    let remove = output(env.command().args(["--setup-hooks", "--remove"]));
    assert_success(&remove);
    for content in [
        fs::read_to_string(&claude).expect("read removed Claude settings"),
        fs::read_to_string(&codex).expect("read removed Codex config"),
        fs::read_to_string(&gemini).expect("read removed Antigravity hooks"),
    ] {
        for name in [
            "claude-activity.sh",
            "claude-notify.sh",
            "claude-usage.sh",
            "codex-notify.sh",
            "antigravity-notify.sh",
        ] {
            assert!(
                !content.contains(name),
                "removed config still contains {name}"
            );
        }
    }
    let claude_backup =
        fs::read_to_string(claude.with_extension("json.venu-bak")).expect("read Claude backup");
    let codex_backup =
        fs::read_to_string(codex.with_extension("toml.venu-bak")).expect("read Codex backup");
    let gemini_backup =
        fs::read_to_string(gemini.with_extension("json.venu-bak")).expect("read Gemini backup");
    for name in ["claude-activity.sh", "claude-notify.sh", "claude-usage.sh"] {
        assert!(claude_backup.contains(name), "Claude backup missing {name}");
    }
    assert!(codex_backup.contains("codex-notify.sh"));
    assert!(gemini_backup.contains("antigravity-notify.sh"));

    let remove_again = output(env.command().args(["--setup-hooks", "--remove"]));
    assert_success(&remove_again);
    assert!(text(&remove_again.stdout).contains("No changes needed."));
}

#[test]
fn setup_hooks_preserves_existing_configs_and_backups_roundtrip() {
    let env = TempEnv::new();
    let hooks = env.home.join(".local/share/venu/hooks");
    fs::create_dir_all(&hooks).expect("create hook scripts directory");
    for name in [
        "claude-activity.sh",
        "claude-notify.sh",
        "claude-usage.sh",
        "codex-notify.sh",
        "antigravity-notify.sh",
    ] {
        let script = hooks.join(name);
        fs::write(&script, "#!/bin/sh\nexit 0\n").expect("write dummy hook script");
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755))
            .expect("make dummy hook executable");
    }

    let claude = env.home.join(".claude/settings.json");
    let codex = env.home.join(".codex/config.toml");
    let gemini = env.home.join(".gemini/config/hooks.json");
    fs::create_dir_all(claude.parent().unwrap()).unwrap();
    fs::create_dir_all(codex.parent().unwrap()).unwrap();
    fs::create_dir_all(gemini.parent().unwrap()).unwrap();

    let orig_claude = r#"{
  "theme": "dark",
  "hooks": {
    "Stop": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "/usr/local/bin/user-stop.sh"
          }
        ]
      }
    ]
  }
}
"#;
    let orig_codex = "model = \"gpt-5\"\n\n[profiles.work]\napproval_policy = \"on-request\"\n";
    let orig_gemini = r#"{
  "hooks": {
    "Stop": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "/usr/local/bin/custom-gemini-hook.sh"
          }
        ]
      }
    ]
  }
}
"#;

    fs::write(&claude, orig_claude).unwrap();
    fs::write(&codex, orig_codex).unwrap();
    fs::write(&gemini, orig_gemini).unwrap();

    // 1. Apply hooks and verify pre-existing settings + backups.
    let setup = output(env.command().arg("--setup-hooks"));
    assert_success(&setup);

    let claude_after = fs::read_to_string(&claude).unwrap();
    assert!(claude_after.contains(r#""theme": "dark""#));
    assert!(claude_after.contains("/usr/local/bin/user-stop.sh"));
    assert!(claude_after.contains("claude-usage.sh"));

    let codex_after = fs::read_to_string(&codex).unwrap();
    assert!(codex_after.contains("codex-notify.sh"));
    assert!(codex_after.contains("[profiles.work]"));
    assert!(codex_after.contains(r#"model = "gpt-5""#));

    let gemini_after = fs::read_to_string(&gemini).unwrap();
    assert!(gemini_after.contains("/usr/local/bin/custom-gemini-hook.sh"));
    assert!(gemini_after.contains("antigravity-notify.sh"));

    assert_eq!(
        fs::read_to_string(claude.with_extension("json.venu-bak")).unwrap(),
        orig_claude
    );
    assert_eq!(
        fs::read_to_string(codex.with_extension("toml.venu-bak")).unwrap(),
        orig_codex
    );
    assert_eq!(
        fs::read_to_string(gemini.with_extension("json.venu-bak")).unwrap(),
        orig_gemini
    );

    // 2. Idempotent second run makes no changes.
    let setup_again = output(env.command().arg("--setup-hooks"));
    assert_success(&setup_again);
    assert!(text(&setup_again.stdout).contains("No changes needed."));

    // 3. Remove strips only Venu hooks and keeps user settings intact.
    let remove = output(env.command().args(["--setup-hooks", "--remove"]));
    assert_success(&remove);

    let claude_removed = fs::read_to_string(&claude).unwrap();
    assert!(claude_removed.contains(r#""theme": "dark""#));
    assert!(claude_removed.contains("/usr/local/bin/user-stop.sh"));
    assert!(!claude_removed.contains("claude-usage.sh"));
    assert!(!claude_removed.contains("claude-notify.sh"));

    let codex_removed = fs::read_to_string(&codex).unwrap();
    assert!(codex_removed.contains("[profiles.work]"));
    assert!(codex_removed.contains(r#"model = "gpt-5""#));
    assert!(!codex_removed.contains("codex-notify.sh"));

    let gemini_removed = fs::read_to_string(&gemini).unwrap();
    assert!(gemini_removed.contains("/usr/local/bin/custom-gemini-hook.sh"));
    assert!(!gemini_removed.contains("antigravity-notify.sh"));

    // 4. Backup restoration returns exact byte-for-byte original configs.
    fs::copy(claude.with_extension("json.venu-bak"), &claude).unwrap();
    fs::copy(codex.with_extension("toml.venu-bak"), &codex).unwrap();
    fs::copy(gemini.with_extension("json.venu-bak"), &gemini).unwrap();
    assert_eq!(fs::read_to_string(&claude).unwrap(), orig_claude);
    assert_eq!(fs::read_to_string(&codex).unwrap(), orig_codex);
    assert_eq!(fs::read_to_string(&gemini).unwrap(), orig_gemini);
}

#[test]
fn help_version_and_unknown_arguments_are_reported() {
    let env = TempEnv::new();

    for flag in ["--help", "-h"] {
        let help = output(env.command().arg(flag));
        assert_success(&help);
        assert!(
            text(&help.stdout).contains("Usage: venu [OPTIONS]"),
            "{flag}"
        );
    }
    let help_text = text(&output(env.command().arg("--help")).stdout);
    for flag in [
        "--settings",
        "--toggle",
        "--click-through",
        "--output",
        "--smoke-secs",
        "--setup-hooks",
        "--dry-run",
        "--remove",
        "-V, --version",
    ] {
        assert!(help_text.contains(flag), "--help does not mention {flag}");
    }

    for flag in ["--version", "-V"] {
        let version = output(env.command().arg(flag));
        assert_success(&version);
        assert_eq!(
            text(&version.stdout).trim(),
            format!("venu {}", env!("CARGO_PKG_VERSION")),
            "{flag}"
        );
    }

    for args in [
        vec!["--not-a-flag"],
        vec!["--smoke-secs"],
        vec!["--smoke-secs", "soon"],
        vec!["--output"],
    ] {
        let result = output(env.command().args(&args));
        assert_eq!(
            result.status.code(),
            Some(2),
            "{args:?} should exit with code 2; stdout: {}\nstderr: {}",
            text(&result.stdout),
            text(&result.stderr)
        );
        assert!(
            text(&result.stderr).contains("--help"),
            "{args:?} stderr should point at --help: {}",
            text(&result.stderr)
        );
    }
}

#[test]
fn toggle_and_click_through_fail_cleanly_without_running_instance() {
    let env = TempEnv::new();
    for flag in ["--toggle", "--click-through"] {
        let result = output(env.command().arg(flag));
        assert!(!result.status.success(), "{flag} unexpectedly succeeded");
        assert!(
            text(&result.stderr).contains("no running instance found"),
            "{flag} stderr: {}",
            text(&result.stderr)
        );
    }
}

#[test]
fn control_ipc_single_instance_commands_roundtrip() {
    let env = TempEnv::new();
    let mut server = ControlServer::bind_at(env.runtime_dir.join("venu-control.sock"), None)
        .expect("bind test control server");

    let toggle = output(env.command().arg("--toggle"));
    assert_success(&toggle);
    assert!(text(&toggle.stdout).contains("toggled notch"));
    assert_eq!(server.poll_command(), Some(ControlCommand::Toggle));

    let click_through = output(env.command().arg("--click-through"));
    assert_success(&click_through);
    assert!(text(&click_through.stdout).contains("toggled click-through"));
    assert_eq!(server.poll_command(), Some(ControlCommand::ClickThrough));

    let settings = output(&mut env.command());
    assert_success(&settings);
    assert!(text(&settings.stdout).contains("already running; forwarded settings request"));
    assert_eq!(server.poll_command(), Some(ControlCommand::Settings));
    assert_eq!(server.poll_command(), None);
}

#[test]
fn smoke_secs_exits_cleanly_when_wayland_available() {
    let wayland_display = match std::env::var_os("WAYLAND_DISPLAY") {
        Some(v) if !v.is_empty() => v,
        _ => {
            eprintln!("skipping Wayland smoke test: WAYLAND_DISPLAY is not set");
            return;
        }
    };
    let env = TempEnv::new();
    let display_path = PathBuf::from(&wayland_display);
    if !display_path.is_absolute() {
        if let Some(real_runtime_dir) = std::env::var_os("XDG_RUNTIME_DIR") {
            let real_socket = PathBuf::from(real_runtime_dir).join(&display_path);
            if real_socket.exists() {
                symlink(real_socket, env.runtime_dir.join(&display_path))
                    .expect("link Wayland socket into isolated runtime directory");
            }
        }
    }

    let result = output(env.command().args(["--smoke-secs", "2"]));
    assert!(
        result.status.success(),
        "smoke run failed; stdout: {}\nstderr: {}",
        text(&result.stdout),
        text(&result.stderr)
    );
    assert!(text(&result.stdout).contains("venu exited cleanly"));
    assert!(!text(&result.stderr).contains("Address already in use"));
}
