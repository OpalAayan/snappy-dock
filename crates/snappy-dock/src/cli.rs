//! Command-line parsing, help/config formatting, and control subcommand dispatch.

use std::path::Path;
use std::process::ExitCode;
use std::thread;
use std::time::Duration;

use snappy_core::config::default_config_path;
use snappy_core::state::default_pinned_path;

use snappy_dock::ipc::{
    ControlCommand, default_control_socket_path, send_control_command, send_control_command_at,
};

const RESTART_WAIT_STEPS: usize = 40;
const RESTART_WAIT_STEP: Duration = Duration::from_millis(50);

/// Parsed primary execution mode for the `snappy-dock` CLI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliMode {
    RunDock,
    Restart,
    ConfigGui,
    Probe { once: bool },
    Control(ControlCommand),
    ShowConfig,
    Version,
    Help,
}

/// Parsed CLI options including effective stderr verbosity (`0..=2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CliOptions {
    pub verbosity: u8,
    pub mode: CliMode,
}

/// Parses process arguments along with `SNAPPY_DOCK_VERBOSE`.
pub fn parse_cli_args() -> Result<CliOptions, String> {
    let env_verbose = std::env::var("SNAPPY_DOCK_VERBOSE")
        .ok()
        .and_then(|v| v.trim().parse::<u8>().ok())
        .unwrap_or(0);

    parse_args_from(std::env::args().skip(1), env_verbose)
}

/// Parses an argument iterator and initial verbosity level (`0..=2`).
pub fn parse_args_from<I, S>(args: I, env_verbose: u8) -> Result<CliOptions, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut verbosity = env_verbose.min(2);
    let mut mode: Option<CliMode> = None;

    for raw in args {
        let arg = raw.as_ref();
        match arg {
            "-V" | "--verbose" => verbosity = verbosity.saturating_add(1).min(2),
            "-VV" => verbosity = 2,
            "-h" | "--help" => {
                return Ok(CliOptions {
                    verbosity,
                    mode: CliMode::Help,
                });
            }
            "-v" | "--version" => {
                return Ok(CliOptions {
                    verbosity,
                    mode: CliMode::Version,
                });
            }
            "reload" | "--reload" => {
                set_mode(&mut mode, CliMode::Control(ControlCommand::Reload), arg)?
            }
            "restart" | "--restart" | "-r" => set_mode(&mut mode, CliMode::Restart, arg)?,
            "status" | "--status" | "-s" => {
                set_mode(&mut mode, CliMode::Control(ControlCommand::Status), arg)?
            }
            "toggle" | "--toggle" | "-t" => {
                set_mode(&mut mode, CliMode::Control(ControlCommand::Toggle), arg)?
            }
            "kill" | "--kill" | "-k" => {
                set_mode(&mut mode, CliMode::Control(ControlCommand::Kill), arg)?
            }
            "config" | "--config" | "-c" => set_mode(&mut mode, CliMode::ShowConfig, arg)?,
            "--config-gui" | "-g" | "--gui" | "settings" => {
                set_mode(&mut mode, CliMode::ConfigGui, arg)?
            }
            "--dump-state" => set_mode(&mut mode, CliMode::Probe { once: false }, arg)?,
            "--once" => set_mode(&mut mode, CliMode::Probe { once: true }, arg)?,
            other => return Err(format!("unknown option '{other}'")),
        }
    }

    Ok(CliOptions {
        verbosity,
        mode: mode.unwrap_or(CliMode::RunDock),
    })
}

fn set_mode(slot: &mut Option<CliMode>, next: CliMode, raw_arg: &str) -> Result<(), String> {
    match (*slot, next) {
        (None, _) => {
            *slot = Some(next);
            Ok(())
        }
        (Some(CliMode::Probe { once: prev }), CliMode::Probe { once: cur }) => {
            *slot = Some(CliMode::Probe { once: prev || cur });
            Ok(())
        }
        (Some(_), _) => Err(format!("unexpected argument '{raw_arg}'")),
    }
}

/// Prints grouped CLI help output matching `snappy-dock` conventions.
pub fn print_help() {
    let cfg = display_or_unavailable(default_config_path().as_deref());
    let pinned = display_or_unavailable(default_pinned_path().as_deref());
    let sock = default_control_socket_path();

    println!(
        "snappy-dock {} — lightweight Wayland dock",
        env!("CARGO_PKG_VERSION")
    );
    println!();
    println!("USAGE:");
    println!("    snappy-dock [COMMAND] [OPTIONS]");
    println!();
    println!("COMMANDS:");
    println!("    (none)          Launch the Wayland wlr-layer-shell dock");
    println!("    reload          Reload config.ini and pinned apps on running instance");
    println!("    restart, -r     Restart running instance (kill + start)");
    println!("    status,  -s     Check if running and print status (exit 0 if running)");
    println!("    toggle,  -t     Toggle dock visibility (reveal/hide)");
    println!("    kill,    -k     Gracefully stop the running instance");
    println!("    config,  -c     Print resolved config.ini, pinned, and socket paths");
    println!();
    println!("OPTIONS:");
    println!("    -g, --config-gui  Open the graphical settings application");
    println!("    -V, --verbose     Enable debug logging on stderr (repeat for trace)");
    println!("    -VV               Enable trace logging on stderr (shorthand)");
    println!("    -v, --version     Print version and exit");
    println!("    -h, --help        Show this help message");
    println!();
    println!("DIAGNOSTICS:");
    println!("    --dump-state    Run CLI probe and stream Hyprland state updates");
    println!("    --once          Print initial snapshot + resolved icons and exit");
    println!();
    println!("ENVIRONMENT:");
    println!("    SNAPPY_DOCK_VERBOSE   Set verbosity (1=debug, 2=trace)");
    println!("    RUST_LOG              Override tracing filter directive");
    println!();
    println!("FILES:");
    println!("    Config:  {cfg}");
    println!("    Pinned:  {pinned}");
    println!("    Socket:  {}", sock.display());
}

fn display_or_unavailable(path: Option<&Path>) -> String {
    match path {
        Some(p) => p.display().to_string(),
        None => "<unavailable>".to_string(),
    }
}

/// Prints resolved `config.ini`, `pinned`, and control socket paths.
pub fn show_config_paths() {
    let cfg = default_config_path();
    let pinned = default_pinned_path();
    let sock = default_control_socket_path();

    match cfg {
        Some(path) => {
            println!("Config:  {}", path.display());
            if !path.is_file() {
                println!("         (config file does not exist yet — using built-in defaults)");
            }
        }
        None => println!("Config:  <unavailable>"),
    }
    match pinned {
        Some(path) => {
            let status = if path.is_file() { "exists" } else { "missing" };
            println!("Pinned:  {} ({status})", path.display());
        }
        None => println!("Pinned:  <unavailable>"),
    }
    println!("Socket:  {}", sock.display());
}

/// Dispatches a control subcommand (`status`, `reload`, `toggle`, `kill`) with user-friendly output.
pub fn run_control_command(cmd: ControlCommand) -> ExitCode {
    match send_control_command(cmd) {
        Ok(reply) => {
            match cmd {
                ControlCommand::Kill => println!("snappy-dock: stopped"),
                ControlCommand::Reload => println!("snappy-dock: reloaded"),
                ControlCommand::Toggle => println!("snappy-dock: toggled"),
                ControlCommand::Status => println!("snappy-dock: {reply}"),
            }
            ExitCode::SUCCESS
        }
        Err(err) if err.is_not_running() => match cmd {
            ControlCommand::Status => {
                println!("snappy-dock: not running");
                ExitCode::FAILURE
            }
            ControlCommand::Kill => {
                println!("snappy-dock: not running");
                ExitCode::SUCCESS
            }
            ControlCommand::Reload | ControlCommand::Toggle => {
                eprintln!("snappy-dock: not running");
                ExitCode::FAILURE
            }
        },
        Err(err) => {
            eprintln!("snappy-dock: {err}");
            ExitCode::FAILURE
        }
    }
}

/// Stops any running `snappy-dock` instance and waits briefly for its socket to close.
pub fn stop_for_restart() -> Result<(), String> {
    match send_control_command(ControlCommand::Kill) {
        Ok(_) => {
            tracing::info!("Stopping running snappy-dock instance for restart");
        }
        Err(err) if err.is_not_running() => {
            return Ok(());
        }
        Err(err) => {
            return Err(err.to_string());
        }
    }

    let sock_path = default_control_socket_path();
    for _ in 0..RESTART_WAIT_STEPS {
        match send_control_command_at(&sock_path, ControlCommand::Status) {
            Err(err) if err.is_not_running() => return Ok(()),
            _ => thread::sleep(RESTART_WAIT_STEP),
        }
    }

    Err("timed out waiting for previous instance to stop".to_string())
}

/// Launches the companion `snappy-settings` GUI application.
///
/// Prefers a sibling `snappy-settings` binary alongside the running `snappy-dock`
/// executable before searching `$PATH`.
pub fn launch_config_gui() -> ExitCode {
    let sibling = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("snappy-settings")))
        .filter(|candidate| candidate.is_file());

    let program = sibling.unwrap_or_else(|| std::path::PathBuf::from("snappy-settings"));
    match std::process::Command::new(&program).status() {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(status) => ExitCode::from(status.code().unwrap_or(1).clamp(1, 255) as u8),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            eprintln!(
                "snappy-dock: 'snappy-settings' binary not found (build with 'make' or install with 'sudo make install')"
            );
            ExitCode::FAILURE
        }
        Err(err) => {
            eprintln!(
                "snappy-dock: failed to launch '{}': {err}",
                program.display()
            );
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_verbosity_increment_behave_like_launcher() {
        let opts = parse_args_from::<[&str; 0], &str>([], 0).expect("empty args");
        assert_eq!(
            opts,
            CliOptions {
                verbosity: 0,
                mode: CliMode::RunDock,
            }
        );

        let v1 = parse_args_from(["-V"], 0).expect("-V");
        assert_eq!(v1.verbosity, 1);

        let v2 = parse_args_from(["-V", "-V"], 0).expect("-V -V");
        assert_eq!(v2.verbosity, 2);

        let v3 = parse_args_from(["--verbose", "-V", "-V"], 0).expect("clamped at 2");
        assert_eq!(v3.verbosity, 2);

        let vv = parse_args_from(["-VV"], 0).expect("-VV");
        assert_eq!(vv.verbosity, 2);

        let env_plus_v = parse_args_from(["-V"], 1).expect("env + -V");
        assert_eq!(env_plus_v.verbosity, 2);
    }

    #[test]
    fn parses_all_commands_and_aliases() {
        assert_eq!(
            parse_args_from(["restart"], 0).expect("restart").mode,
            CliMode::Restart
        );
        assert_eq!(
            parse_args_from(["--restart", "-V"], 0).expect("--restart -V"),
            CliOptions {
                verbosity: 1,
                mode: CliMode::Restart,
            }
        );
        assert_eq!(
            parse_args_from(["-r"], 0).expect("-r").mode,
            CliMode::Restart
        );
        assert_eq!(
            parse_args_from(["reload"], 0).expect("reload").mode,
            CliMode::Control(ControlCommand::Reload)
        );
        assert_eq!(
            parse_args_from(["--reload"], 0).expect("--reload").mode,
            CliMode::Control(ControlCommand::Reload)
        );
        assert_eq!(
            parse_args_from(["status"], 0).expect("status").mode,
            CliMode::Control(ControlCommand::Status)
        );
        assert_eq!(
            parse_args_from(["-s"], 0).expect("-s").mode,
            CliMode::Control(ControlCommand::Status)
        );
        assert_eq!(
            parse_args_from(["toggle"], 0).expect("toggle").mode,
            CliMode::Control(ControlCommand::Toggle)
        );
        assert_eq!(
            parse_args_from(["-t"], 0).expect("-t").mode,
            CliMode::Control(ControlCommand::Toggle)
        );
        assert_eq!(
            parse_args_from(["kill"], 0).expect("kill").mode,
            CliMode::Control(ControlCommand::Kill)
        );
        assert_eq!(
            parse_args_from(["-k"], 0).expect("-k").mode,
            CliMode::Control(ControlCommand::Kill)
        );
        assert_eq!(
            parse_args_from(["config"], 0).expect("config").mode,
            CliMode::ShowConfig
        );
        assert_eq!(
            parse_args_from(["-c"], 0).expect("-c").mode,
            CliMode::ShowConfig
        );
        assert_eq!(
            parse_args_from(["--config-gui"], 0)
                .expect("--config-gui")
                .mode,
            CliMode::ConfigGui
        );
        assert_eq!(
            parse_args_from(["-g"], 0).expect("-g").mode,
            CliMode::ConfigGui
        );
        assert_eq!(
            parse_args_from(["--gui"], 0).expect("--gui").mode,
            CliMode::ConfigGui
        );
        assert_eq!(
            parse_args_from(["settings"], 0).expect("settings").mode,
            CliMode::ConfigGui
        );
        assert_eq!(
            parse_args_from(["--dump-state"], 0).expect("dump").mode,
            CliMode::Probe { once: false }
        );
        assert_eq!(
            parse_args_from(["--once"], 0).expect("once").mode,
            CliMode::Probe { once: true }
        );
        assert_eq!(
            parse_args_from(["--dump-state", "--once"], 0)
                .expect("dump+once")
                .mode,
            CliMode::Probe { once: true }
        );
    }

    #[test]
    fn rejects_unknown_options_and_conflicting_commands() {
        let err = parse_args_from(["--"], 0).expect_err("double dash must fail");
        assert_eq!(err, "unknown option '--'");

        let conflict = parse_args_from(["reload", "kill"], 0).expect_err("conflict must fail");
        assert_eq!(conflict, "unexpected argument 'kill'");
    }
}
