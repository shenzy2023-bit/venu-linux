use venu_core::config::AppConfig;
use venu_core::launch::settings_visible_from_args;
use venu_core::startup_log;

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
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    Ok(CliRequest::Run(parsed))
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
    use super::{parse_args, usage, CliRequest, LinuxCliArgs};

    fn parsed(args: &[&str]) -> LinuxCliArgs {
        match parse_args(args) {
            Ok(CliRequest::Run(cli)) => cli,
            other => panic!("expected a runnable command line, got {other:?}"),
        }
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
}
