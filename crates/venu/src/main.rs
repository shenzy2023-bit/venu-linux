use venu_core::config::AppConfig;
use venu_core::launch::settings_visible_from_args;
use venu_core::startup_log;

#[cfg(target_os = "linux")]
use std::fs;
#[cfg(target_os = "linux")]
use std::path::{Path, PathBuf};
#[cfg(target_os = "linux")]
use venu_core::plugin::PluginId;

/// Everything the Linux binary understands on its command line.
#[cfg(target_os = "linux")]
#[derive(Debug, Default, PartialEq, Eq)]
struct LinuxCliArgs {
    settings: bool,
    smoke_secs: Option<u64>,
    monitor_name: Option<String>,
    setup_hooks: bool,
    dry_run: bool,
    remove_hooks: bool,
    toggle: bool,
    click_through: bool,
    plugins: Option<PluginsCommand>,
}

/// What `--plugins <subcommand>` asks for.
#[cfg(target_os = "linux")]
#[derive(Debug, Clone, PartialEq, Eq)]
enum PluginsCommand {
    List,
    Reload,
    Enable(PluginId),
    Disable(PluginId),
    New(PluginId),
}

/// What a command line asks the binary to do.
#[cfg(target_os = "linux")]
#[derive(Debug, PartialEq, Eq)]
enum CliRequest {
    Run(LinuxCliArgs),
    Help,
    Version,
}

#[cfg(target_os = "linux")]
fn usage() -> String {
    format!(
        "venu {} — dynamic notch for KDE Plasma Wayland

Usage: venu [OPTIONS]

Options:
      --settings          Open or focus the Settings window
      --toggle            Toggle the notch open/closed on the running instance
      --click-through     Toggle click-through mode on the running instance
      --output <name>     Bind the notch to a specific Wayland output (e.g. DP-1)
      --smoke-secs <n>    Run for n seconds with isolated sockets, then exit
      --setup-hooks       Wire Claude Code, Codex, and Antigravity hooks
          --dry-run       With --setup-hooks: preview changes without writing
          --remove        With --setup-hooks: remove Venu's hook entries

  Plugins:
      --plugins list              List installed plugins and where they live
      --plugins reload            Ask the running instance to re-scan the plugin folders
      --plugins enable <id>       Switch an installed plugin on
      --plugins disable <id>      Switch an installed plugin off
      --plugins new <id>          Scaffold a plugin in ~/.config/venu/plugins

  Other:
  -h, --help              Print this help and exit
  -V, --version           Print the version and exit",
        env!("CARGO_PKG_VERSION")
    )
}

/// Parse the command line, or explain why it cannot be honoured.
///
/// `--startup` and `--minimized` are quiet-launch markers written by the
/// autostart entry and the desktop shell; they are accepted and ignored.
#[cfg(target_os = "linux")]
fn parse_args<I, S>(args: I) -> Result<CliRequest, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut parsed = LinuxCliArgs::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let arg = arg.as_ref();
        match arg {
            "-h" | "--help" => return Ok(CliRequest::Help),
            "-V" | "--version" => return Ok(CliRequest::Version),
            "--settings" => parsed.settings = true,
            "--toggle" => parsed.toggle = true,
            "--click-through" => parsed.click_through = true,
            "--setup-hooks" => parsed.setup_hooks = true,
            "--dry-run" => parsed.dry_run = true,
            "--remove" => parsed.remove_hooks = true,
            "--startup" | "--minimized" => {}
            "--output" => {
                let value = next_value(&mut args, "--output", "an output name, e.g. DP-1")?;
                parsed.monitor_name = Some(value);
            }
            "--smoke-secs" => {
                let value = next_value(&mut args, "--smoke-secs", "a number of seconds")?;
                parsed.smoke_secs = Some(value.parse::<u64>().map_err(|_| {
                    format!("--smoke-secs needs a whole number of seconds, got {value:?}")
                })?);
            }
            "--plugins" => {
                let subcommand = next_value(
                    &mut args,
                    "--plugins",
                    "a subcommand: list, reload, enable <id>, disable <id> or new <id>",
                )?;
                parsed.plugins = Some(parse_plugins_command(&mut args, &subcommand)?);
            }
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    Ok(CliRequest::Run(parsed))
}

/// Turn the word after `--plugins` into a [`PluginsCommand`], consuming the
/// plugin id where the subcommand takes one.
#[cfg(target_os = "linux")]
fn parse_plugins_command<I, S>(args: &mut I, subcommand: &str) -> Result<PluginsCommand, String>
where
    I: Iterator<Item = S>,
    S: AsRef<str>,
{
    match subcommand {
        "list" => Ok(PluginsCommand::List),
        "reload" => Ok(PluginsCommand::Reload),
        "enable" => Ok(PluginsCommand::Enable(plugin_id_arg(args, "enable")?)),
        "disable" => Ok(PluginsCommand::Disable(plugin_id_arg(args, "disable")?)),
        "new" => Ok(PluginsCommand::New(plugin_id_arg(args, "new")?)),
        other => Err(format!(
            "unknown --plugins subcommand {other:?}; expected list, reload, enable <id>, disable <id> or new <id>"
        )),
    }
}

/// The plugin id that follows `--plugins <subcommand>`, validated before it can
/// ever be joined onto a path.
#[cfg(target_os = "linux")]
fn plugin_id_arg<I, S>(args: &mut I, subcommand: &str) -> Result<PluginId, String>
where
    I: Iterator<Item = S>,
    S: AsRef<str>,
{
    let flag = format!("--plugins {subcommand}");
    let raw = next_value(args, &flag, "a plugin id, e.g. weather")?;
    PluginId::parse(&raw).map_err(|err| format!("{flag}: {err}"))
}

/// Consume the value that follows a flag, rejecting a missing or flag-like one.
#[cfg(target_os = "linux")]
fn next_value<I, S>(args: &mut I, flag: &str, what: &str) -> Result<String, String>
where
    I: Iterator<Item = S>,
    S: AsRef<str>,
{
    let value = args
        .next()
        .map(|v| v.as_ref().trim().to_string())
        .filter(|v| !v.is_empty() && !v.starts_with('-'))
        .ok_or_else(|| format!("{flag} needs {what}"))?;
    Ok(value)
}

// -- plugins CLI ---------------------------------------------------------
//
// The plugin rules and the plugin state live in `venu_core`; discovery, the
// directories and the control socket live in `venu-platform-linux`. This
// section is only the thin command-line skin over both: it never parses a
// manifest by hand and never spawns a plugin.

/// Where Venu looks for plugins, in shadowing order: the user's own folder
/// first, then the distribution folder.
#[cfg(target_os = "linux")]
fn plugin_search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(user) = venu_platform_linux::plugin_host::user_plugins_dir() {
        dirs.push(user);
    }
    dirs.push(venu_platform_linux::plugin_host::system_plugins_dir());
    dirs
}

/// Run one `--plugins` subcommand.
#[cfg(target_os = "linux")]
fn run_plugins_command(command: PluginsCommand) -> Result<(), String> {
    match command {
        PluginsCommand::List => list_plugins(),
        PluginsCommand::Reload => reload_plugins(),
        PluginsCommand::Enable(id) => set_plugin_enabled(&id, true),
        PluginsCommand::Disable(id) => set_plugin_enabled(&id, false),
        PluginsCommand::New(id) => new_plugin(&id),
    }
}

/// `--plugins list`: what discovery finds right now, using the same scan the
/// overlay uses, so the list and the notch can never disagree.
#[cfg(target_os = "linux")]
fn list_plugins() -> Result<(), String> {
    let cfg = AppConfig::load();
    let records = venu_platform_linux::plugin_host::discover_plugins(
        &plugin_search_dirs(),
        &cfg.plugins.disabled_ids,
    );

    if records.is_empty() {
        println!("venu: no plugins installed.");
        match venu_platform_linux::plugin_host::user_plugins_dir() {
            Some(dir) => println!(
                "Install one by dropping a folder holding a plugin.json into\n  {}",
                dir.display()
            ),
            None => {
                println!("Set XDG_CONFIG_HOME or HOME so Venu has a user plugins folder to read.")
            }
        }
        println!("`venu --plugins new <id>` scaffolds a starter plugin for you.");
        return Ok(());
    }

    println!(
        "venu: {} plugin{} installed",
        records.len(),
        if records.len() == 1 { "" } else { "s" }
    );
    println!(
        "  {:<22} {:<10} {:<7} {:<9} DIRECTORY",
        "ID", "VERSION", "MODE", "STATE"
    );
    for record in &records {
        let manifest = &record.manifest;
        let version = match manifest.version.trim() {
            "" => "-",
            version => version,
        };
        println!(
            "  {:<22} {:<10} {:<7} {:<9} {}",
            record.id().as_str(),
            version,
            manifest.mode.label().to_lowercase(),
            if record.enabled {
                "enabled"
            } else {
                "disabled"
            },
            record.root_dir.display()
        );
    }
    if !cfg.plugins.enabled {
        println!("note: plugins are switched off entirely (config `plugins.enabled` is false).");
    }
    Ok(())
}

/// `--plugins reload`: ask the running overlay to re-scan the plugin folders.
#[cfg(target_os = "linux")]
fn reload_plugins() -> Result<(), String> {
    let command = venu_platform_linux::ipc::ControlCommand::PluginsReload.wire();
    if venu_platform_linux::ipc::send_control_command(command)? {
        println!("venu: asked the running instance to re-scan plugins");
        Ok(())
    } else {
        Err("no running Venu instance to reload".to_string())
    }
}

/// `--plugins enable|disable <id>`: rewrite the config's disabled list and let
/// a running overlay pick the change up. The config edit is the source of
/// truth, so a stopped overlay simply applies it on next start.
#[cfg(target_os = "linux")]
fn set_plugin_enabled(id: &PluginId, enabled: bool) -> Result<(), String> {
    let mut cfg = AppConfig::load();
    let wanted_off = !enabled;
    let currently_off = cfg
        .plugins
        .disabled_ids
        .iter()
        .any(|off| off == id.as_str());
    let action = if enabled { "enabled" } else { "disabled" };

    if currently_off == wanted_off {
        println!("venu: plugin `{id}` is already {action}");
        return Ok(());
    }

    cfg.plugins.disabled_ids.retain(|off| off != id.as_str());
    if wanted_off {
        cfg.plugins.disabled_ids.push(id.as_str().to_string());
    }
    cfg.save();

    let installed = venu_platform_linux::plugin_host::discover_plugins(&plugin_search_dirs(), &[])
        .iter()
        .any(|record| record.id() == id);
    if installed {
        println!("venu: plugin `{id}` {action}");
    } else {
        println!(
            "venu: plugin `{id}` {action} in the config, but nothing installed has that id yet"
        );
    }
    if !cfg.plugins.enabled {
        println!("note: plugins are switched off entirely (config `plugins.enabled` is false).");
    }

    // Best effort: a stopped overlay is not a failure, it will read the config
    // when it starts.
    let command = venu_platform_linux::ipc::ControlCommand::PluginsReload.wire();
    if let Ok(true) = venu_platform_linux::ipc::send_control_command(command) {
        println!("venu: asked the running instance to re-scan plugins");
    }
    Ok(())
}

/// `--plugins new <id>`: scaffold a starter plugin in the user's own folder.
#[cfg(target_os = "linux")]
fn new_plugin(id: &PluginId) -> Result<(), String> {
    let base_dir = venu_platform_linux::plugin_host::user_plugins_dir().ok_or_else(|| {
        "cannot find a user plugins directory; set XDG_CONFIG_HOME or HOME".to_string()
    })?;
    let dir = scaffold_plugin_in(&base_dir, id)?;
    println!("venu: created plugin `{id}` in {}", dir.display());
    println!(
        "Edit {} and run `venu --plugins reload`.",
        dir.join("run.sh").display()
    );
    Ok(())
}

/// Write `<base_dir>/<id>/plugin.json` plus an executable `run.sh`.
///
/// Split out from [`new_plugin`] so it can be tested against a temp directory
/// instead of the user's real `~/.config/venu/plugins`. An existing directory is
/// never overwritten, and a half-written scaffold is removed again.
#[cfg(target_os = "linux")]
fn scaffold_plugin_in(base_dir: &Path, id: &PluginId) -> Result<PathBuf, String> {
    let dir = base_dir.join(id.as_str());
    if dir.exists() {
        return Err(format!(
            "{} already exists; refusing to overwrite it",
            dir.display()
        ));
    }
    fs::create_dir_all(base_dir)
        .map_err(|err| format!("cannot create {}: {err}", base_dir.display()))?;
    fs::create_dir(&dir).map_err(|err| format!("cannot create {}: {err}", dir.display()))?;

    if let Err(err) = write_scaffold_files(&dir, id) {
        let _ = fs::remove_dir_all(&dir);
        return Err(err);
    }
    Ok(dir)
}

/// The two files a scaffolded plugin starts life with.
#[cfg(target_os = "linux")]
fn write_scaffold_files(dir: &Path, id: &PluginId) -> Result<(), String> {
    let manifest_path = dir.join("plugin.json");
    fs::write(&manifest_path, plugin_manifest_template(id))
        .map_err(|err| format!("cannot write {}: {err}", manifest_path.display()))?;

    let entry_path = dir.join("run.sh");
    fs::write(&entry_path, plugin_entry_template(id))
        .map_err(|err| format!("cannot write {}: {err}", entry_path.display()))?;

    use std::os::unix::fs::PermissionsExt;
    let mut permissions = fs::metadata(&entry_path)
        .map_err(|err| format!("cannot read {}: {err}", entry_path.display()))?
        .permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&entry_path, permissions)
        .map_err(|err| format!("cannot make {} executable: {err}", entry_path.display()))?;
    Ok(())
}

/// A manifest every field of which `PluginManifest::validate` accepts.
#[cfg(target_os = "linux")]
fn plugin_manifest_template(id: &PluginId) -> String {
    const TEMPLATE: &str = r#"{
  "api_version": 1,
  "id": "__ID__",
  "name": "__ID__",
  "version": "0.1.0",
  "description": "A Venu plugin scaffolded by `venu --plugins new`.",
  "icon": "sparkle",
  "entry": "run.sh",
  "mode": "poll",
  "interval_secs": 60,
  "timeout_ms": 3000,
  "capabilities": ["slide", "pod", "actions"]
}
"#;
    TEMPLATE.replace("__ID__", id.as_str())
}

/// A starter entry script that already answers with a valid `PluginResponse`.
#[cfg(target_os = "linux")]
fn plugin_entry_template(id: &PluginId) -> String {
    const TEMPLATE: &str = r#"#!/bin/sh
# __ID__ — a Venu plugin.
#
# Venu runs this file with one PluginRequest JSON object on stdin and reads one
# PluginResponse object from stdout. Write nothing but that JSON to stdout and
# keep stderr for real errors: stderr is only shown when the plugin fails.
# Edit the panel below, then run `venu --plugins reload`.
set -eu

# Drain the request. This starter ignores it; a real plugin reads `event`,
# `action_id`, `settings`, `lang` and `theme` out of the same JSON.
cat >/dev/null 2>&1 || true

cat <<'JSON'
{
  "api_version": 1,
  "status": "ok",
  "pill": { "title": "__ID__", "icon": "sparkle" },
  "pod": { "label": "Ready", "icon": "sparkle" },
  "panel": [
    { "type": "heading", "text": "__ID__" },
    { "type": "text", "text": "Edit run.sh to build your own panel.", "muted": true },
    { "type": "button", "id": "refresh", "label": "Refresh", "icon": "refresh" }
  ]
}
JSON
"#;
    TEMPLATE.replace("__ID__", id.as_str())
}

fn main() {
    startup_log::install_panic_hook();
    startup_log::record_event("venu_boot");

    let show_settings = settings_visible_from_args(std::env::args());
    let config = AppConfig::load();

    #[cfg(target_os = "linux")]
    {
        let cli = match parse_args(std::env::args().skip(1)) {
            Ok(CliRequest::Run(cli)) => cli,
            Ok(CliRequest::Help) => {
                println!("{}", usage());
                return;
            }
            Ok(CliRequest::Version) => {
                println!("venu {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            Err(err) => {
                eprintln!("venu: {err}");
                eprintln!("Try 'venu --help' for the list of supported options.");
                std::process::exit(2);
            }
        };

        if let Some(command) = cli.plugins {
            match run_plugins_command(command) {
                Ok(()) => return,
                Err(err) => {
                    eprintln!("venu --plugins error: {err}");
                    std::process::exit(1);
                }
            }
        }

        if cli.setup_hooks {
            let opts = venu_platform_linux::hooks_setup::SetupHooksOptions {
                dry_run: cli.dry_run,
                remove: cli.remove_hooks,
                home_override: None,
                hooks_dir_override: None,
            };
            match venu_platform_linux::hooks_setup::run_setup_hooks(&opts) {
                Ok(report) => {
                    print!("{}", report.format_summary());
                    return;
                }
                Err(err) => {
                    eprintln!("venu --setup-hooks error: {err}");
                    std::process::exit(1);
                }
            }
        }

        if cli.toggle {
            match venu_platform_linux::ipc::send_control_command("toggle") {
                Ok(true) => {
                    println!("venu: toggled notch");
                    return;
                }
                Ok(false) => {
                    eprintln!("venu: no running instance found");
                    std::process::exit(1);
                }
                Err(err) => {
                    eprintln!("venu --toggle error: {err}");
                    std::process::exit(1);
                }
            }
        }

        if cli.click_through {
            match venu_platform_linux::ipc::send_control_command("click-through") {
                Ok(true) => {
                    println!("venu: toggled click-through");
                    return;
                }
                Ok(false) => {
                    eprintln!("venu: no running instance found");
                    std::process::exit(1);
                }
                Err(err) => {
                    eprintln!("venu --click-through error: {err}");
                    std::process::exit(1);
                }
            }
        }

        let is_settings_child = std::env::var_os("VENU_SETTINGS_CHILD").is_some();
        if cli.smoke_secs.is_none() && !is_settings_child {
            if let Ok(true) = venu_platform_linux::ipc::send_control_command("settings") {
                println!("venu: already running; forwarded settings request");
                return;
            }
        }

        // Do not construct the whole `LinuxPlatform` bundle just to print its
        // name: it builds every provider (including a second StatusNotifierItem
        // tray registration) and the window loop builds its own.
        println!(
            "venu {} (platform: {})",
            env!("CARGO_PKG_VERSION"),
            venu_platform_linux::PLATFORM_NAME
        );

        if show_settings || cli.settings {
            #[cfg(feature = "settings-ui")]
            {
                if let Some(secs) = cli.smoke_secs {
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_secs(secs));
                        std::process::exit(0);
                    });
                }
                venu_platform_linux::gui::open_settings_standalone(config);
                return;
            }
            #[cfg(not(feature = "settings-ui"))]
            {
                eprintln!(
                    "venu error: built without the `settings-ui` feature; rebuild with `--features settings-ui` or edit ~/.config/venu/config.json directly."
                );
                std::process::exit(1);
            }
        }
        let options = venu_platform_linux::window::RunOptions {
            smoke_secs: cli.smoke_secs,
            monitor_name: cli.monitor_name,
        };
        match venu_platform_linux::window::run(config, options) {
            Ok(stats) => {
                println!(
                    "venu exited cleanly: frames={} elapsed={:.2}s avg_fps={:.1}",
                    stats.frames, stats.elapsed_secs, stats.avg_fps
                );
            }
            Err(err) => {
                eprintln!("venu error: {err}");
                std::process::exit(1);
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        let _ = config;
        let _ = venu_platform_win::tray::request_settings_window;
        println!("venu {} (platform: windows)", env!("CARGO_PKG_VERSION"));
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::{parse_args, scaffold_plugin_in, usage, CliRequest, LinuxCliArgs, PluginsCommand};
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use venu_core::plugin::PluginId;

    fn parsed(args: &[&str]) -> LinuxCliArgs {
        match parse_args(args) {
            Ok(CliRequest::Run(cli)) => cli,
            other => panic!("expected a runnable command line, got {other:?}"),
        }
    }

    fn plugins_command(args: &[&str]) -> PluginsCommand {
        parsed(args).plugins.expect("expected a --plugins command")
    }

    fn id(raw: &str) -> PluginId {
        PluginId::parse(raw).unwrap()
    }

    /// A throwaway directory under the system temp dir, removed by the caller.
    fn temp_dir(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "venu-cli-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn help_and_version_short_and_long() {
        for arg in ["--help", "-h"] {
            assert_eq!(parse_args([arg]), Ok(CliRequest::Help), "{arg}");
        }
        for arg in ["--version", "-V"] {
            assert_eq!(parse_args([arg]), Ok(CliRequest::Version), "{arg}");
        }
    }

    #[test]
    fn usage_lists_every_supported_flag() {
        let text = usage();
        for flag in [
            "--settings",
            "--toggle",
            "--click-through",
            "--output",
            "--smoke-secs",
            "--setup-hooks",
            "--dry-run",
            "--remove",
            "--plugins list",
            "--plugins reload",
            "--plugins enable <id>",
            "--plugins disable <id>",
            "--plugins new <id>",
            "-h, --help",
            "-V, --version",
        ] {
            assert!(text.contains(flag), "usage is missing {flag}:\n{text}");
        }
    }

    #[test]
    fn unknown_arguments_are_rejected() {
        for arg in ["--nope", "--smoke-seconds", "-x", "extra"] {
            let err = parse_args([arg]).expect_err(arg);
            assert!(err.contains("unknown argument"), "{arg}: {err}");
        }
    }

    #[test]
    fn missing_or_malformed_values_are_rejected() {
        assert!(parse_args(["--smoke-secs"]).is_err());
        assert!(parse_args(["--smoke-secs", "abc"]).is_err());
        assert!(parse_args(["--smoke-secs", "-1"]).is_err());
        assert!(parse_args(["--output"]).is_err());
        assert!(parse_args(["--output", "--toggle"]).is_err());
        assert_eq!(parsed(&["--smoke-secs", "3"]).smoke_secs, Some(3));
        assert_eq!(
            parsed(&["--output", "DP-1"]).monitor_name.as_deref(),
            Some("DP-1")
        );
    }

    #[test]
    fn settings_flag_is_understood_and_matches_launch_selection() {
        let cli = parsed(&["--settings"]);
        assert!(cli.settings);
        assert!(venu_core::launch::settings_visible_from_args([
            "--settings"
        ]));

        let cli = parsed(&["--toggle", "--click-through", "--startup"]);
        assert!(cli.toggle && cli.click_through);
        assert!(!cli.settings);
    }

    #[test]
    fn hook_flags_are_collected() {
        let cli = parsed(&["--setup-hooks", "--dry-run"]);
        assert!(cli.setup_hooks && cli.dry_run && !cli.remove_hooks);
        let cli = parsed(&["--setup-hooks", "--remove"]);
        assert!(cli.setup_hooks && cli.remove_hooks);
    }

    #[test]
    fn plugins_subcommands_are_parsed() {
        assert_eq!(
            plugins_command(&["--plugins", "list"]),
            PluginsCommand::List
        );
        assert_eq!(
            plugins_command(&["--plugins", "reload"]),
            PluginsCommand::Reload
        );
        assert_eq!(
            plugins_command(&["--plugins", "enable", "weather"]),
            PluginsCommand::Enable(id("weather"))
        );
        assert_eq!(
            plugins_command(&["--plugins", "disable", "weather"]),
            PluginsCommand::Disable(id("weather"))
        );
        assert_eq!(
            plugins_command(&["--plugins", "new", "my-plug"]),
            PluginsCommand::New(id("my-plug"))
        );

        // A plain launch asks for no plugin command at all.
        assert_eq!(parsed(&["--settings"]).plugins, None);
    }

    #[test]
    fn plugins_reject_missing_or_invalid_subcommands_and_ids() {
        // No subcommand at all.
        let err = parse_args(["--plugins"]).expect_err("bare --plugins");
        assert!(err.contains("--plugins needs"), "{err}");

        // A flag cannot stand in for the subcommand.
        let err = parse_args(["--plugins", "--toggle"]).expect_err("flag as subcommand");
        assert!(err.contains("--plugins needs"), "{err}");

        // Unknown subcommand.
        let err = parse_args(["--plugins", "install"]).expect_err("unknown subcommand");
        assert!(err.contains("unknown --plugins subcommand"), "{err}");

        // Missing id.
        for sub in ["enable", "disable", "new"] {
            let err = parse_args(["--plugins", sub]).expect_err(sub);
            assert!(err.contains("needs a plugin id"), "{sub}: {err}");
            let err = parse_args(["--plugins", sub, "--toggle"]).expect_err(sub);
            assert!(err.contains("needs a plugin id"), "{sub}: {err}");
        }

        // Invalid ids never reach the filesystem.
        for bad in ["Weather", "../escape", "a/b", "weather plugin", ""] {
            let err = parse_args(["--plugins", "new", bad]).expect_err(bad);
            assert!(err.contains("--plugins new"), "{bad:?}: {err}");
            assert!(
                parse_args(["--plugins", "enable", bad]).is_err(),
                "{bad:?} should not be a valid id"
            );
        }

        // Extra words are still unknown arguments.
        let err = parse_args(["--plugins", "list", "extra"]).expect_err("extra");
        assert!(err.contains("unknown argument"), "{err}");
    }

    #[test]
    fn scaffold_writes_a_loadable_plugin_and_refuses_to_overwrite() {
        let base = temp_dir("scaffold");
        let plugin_id = id("my-plug");

        let dir = scaffold_plugin_in(&base, &plugin_id).unwrap();
        assert_eq!(dir, base.join("my-plug"));
        assert!(dir.join("plugin.json").is_file());

        let entry = dir.join("run.sh");
        assert!(entry.is_file());
        let mode = std::fs::metadata(&entry).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755, "the entry script must be executable");

        // Discovery is the real gate: it parses the manifest with
        // `PluginManifest`, validates it, and resolves the entry point.
        let records =
            venu_platform_linux::plugin_host::discover_plugins(std::slice::from_ref(&base), &[]);
        assert_eq!(records.len(), 1, "the scaffold must be discoverable");
        let record = &records[0];
        assert_eq!(record.id(), &plugin_id);
        assert_eq!(record.manifest.api_version, 1);
        assert_eq!(record.manifest.mode, venu_core::plugin::PluginMode::Poll);
        assert!(record
            .manifest
            .supports(venu_core::plugin::PluginCapability::Slide));
        assert!(record.enabled);
        assert_eq!(record.root_dir, dir);
        assert_eq!(record.entry_path, std::fs::canonicalize(&entry).unwrap());

        // Disabled ids are still discovered, just marked off.
        let disabled = venu_platform_linux::plugin_host::discover_plugins(
            std::slice::from_ref(&base),
            &["my-plug".to_string()],
        );
        assert_eq!(disabled.len(), 1);
        assert!(!disabled[0].enabled);

        // A second scaffold of the same id is refused and changes nothing.
        let manifest_before = std::fs::read_to_string(dir.join("plugin.json")).unwrap();
        let entry_before = std::fs::read_to_string(&entry).unwrap();
        let err = scaffold_plugin_in(&base, &plugin_id).expect_err("second scaffold");
        assert!(err.contains("already exists"), "{err}");
        assert_eq!(
            std::fs::read_to_string(dir.join("plugin.json")).unwrap(),
            manifest_before
        );
        assert_eq!(std::fs::read_to_string(&entry).unwrap(), entry_before);

        std::fs::remove_dir_all(&base).unwrap();
    }
}
