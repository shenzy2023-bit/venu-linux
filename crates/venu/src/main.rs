use venu_core::config::AppConfig;
use venu_core::launch::settings_visible_from_args;
use venu_core::platform::Platform;
use venu_core::startup_log;

#[cfg(target_os = "linux")]
struct LinuxCliArgs {
    smoke_secs: Option<u64>,
    monitor_name: Option<String>,
    setup_hooks: bool,
    dry_run: bool,
    remove_hooks: bool,
    toggle: bool,
    click_through: bool,
}

#[cfg(target_os = "linux")]
fn parse_linux_args() -> LinuxCliArgs {
    let mut parsed = LinuxCliArgs {
        smoke_secs: None,
        monitor_name: None,
        setup_hooks: false,
        dry_run: false,
        remove_hooks: false,
        toggle: false,
        click_through: false,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--smoke-secs" => {
                if let Some(val) = args.next() {
                    parsed.smoke_secs = val.parse::<u64>().ok();
                }
            }
            "--output" => {
                parsed.monitor_name = args.next();
            }
            "--setup-hooks" => {
                parsed.setup_hooks = true;
            }
            "--dry-run" => {
                parsed.dry_run = true;
            }
            "--remove" => {
                parsed.remove_hooks = true;
            }
            "--toggle" => {
                parsed.toggle = true;
            }
            "--click-through" => {
                parsed.click_through = true;
            }
            _ => {}
        }
    }
    parsed
}

fn main() {
    startup_log::install_panic_hook();
    startup_log::record_event("venu_boot");

    let show_settings = settings_visible_from_args(std::env::args());
    let config = AppConfig::load();

    #[cfg(target_os = "linux")]
    {
        let cli = parse_linux_args();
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

        let platform = venu_platform_linux::LinuxPlatform::new();
        println!(
            "venu {} (platform: {})",
            env!("CARGO_PKG_VERSION"),
            platform.name()
        );

        if show_settings {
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
