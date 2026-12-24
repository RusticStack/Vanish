//! The command line: `vanish serve` and `vanish --version`.

use std::ffi::OsString;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;

use crate::server::{self, Options};
use crate::{VERSION, signals};

/// Where clients look for a server when no port is named.
pub const DEFAULT_PORT: u16 = 8264;

const HELP: &str = "\
Vanish runs coding agents on this computer.

Usage:
  vanish serve [options]   Run the server until it is told to stop
  vanish --version         Print the version

Options of serve:
  --base-dir FOLDER    Where Vanish keeps its data (default: VANISH_HOME or ~/.vanish)
  --port PORT          The port on 127.0.0.1 and the Tailscale address (default: 8264, 0 for any)
  --socket PATH        Listen on this socket file only (Linux)
  --stop-with-parent   Also stop when standard input closes
";

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Serve { options: Options, with_parent: bool },
    /// Connects one agent to a server behind a socket file.
    #[cfg(unix)]
    McpBridge,
    /// Part of reading the login shell's environment, see `login`.
    #[cfg(unix)]
    InSession(Vec<OsString>),
    /// Puts what Claude needs beside this program: the archive with this SHA-256, from standard
    /// input. `vanish-ssh` runs it.
    InstallClaude(String),
    Version,
    Help,
}

fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Command, String> {
    let mut args = args.into_iter();
    let Some(command) = args.next() else {
        return Ok(Command::Help);
    };
    match command.to_str() {
        Some("--version" | "-V" | "version") => return Ok(Command::Version),
        Some("--help" | "-h" | "help") => return Ok(Command::Help),
        #[cfg(unix)]
        Some("mcp-bridge") => return Ok(Command::McpBridge),
        Some("install-claude") => {
            let sha256 = args.next().and_then(|sha256| sha256.into_string().ok());
            return sha256.map(Command::InstallClaude).ok_or("install-claude needs a SHA-256.".to_owned());
        }
        #[cfg(unix)]
        Some(crate::login::COMMAND) => return Ok(Command::InSession(args.collect())),
        Some("serve") => {}
        _ => return Err(format!("Unknown command: {}", command.to_string_lossy())),
    }
    let mut options = Options::new(DEFAULT_PORT);
    let mut with_parent = false;
    while let Some(argument) = args.next() {
        let text = argument.to_string_lossy().into_owned();
        let (name, inline) = match text.split_once('=') {
            Some((name, value)) if name.starts_with("--") => {
                (name.to_owned(), Some(OsString::from(value)))
            }
            _ => (text, None),
        };
        let mut value = || {
            inline
                .clone()
                .or_else(|| args.next())
                .filter(|value| !value.is_empty())
                .ok_or_else(|| format!("{name} needs a value."))
        };
        match name.as_str() {
            "--base-dir" => options.base_dir = Some(PathBuf::from(value()?)),
            "--port" => {
                let port = value()?;
                options.port = port
                    .to_str()
                    .and_then(|port| port.parse().ok())
                    .ok_or_else(|| format!("{} is not a port.", port.to_string_lossy()))?;
            }
            "--socket" if cfg!(unix) => options.socket = Some(PathBuf::from(value()?)),
            "--socket" => return Err("--socket works on Linux only.".to_owned()),
            "--stop-with-parent" => with_parent = true,
            "--help" | "-h" => return Ok(Command::Help),
            _ => return Err(format!("Unknown option: {name}")),
        }
    }
    Ok(Command::Serve {
        options,
        with_parent,
    })
}

#[must_use]
pub fn main() -> ExitCode {
    match parse(std::env::args_os().skip(1)) {
        Ok(Command::Version) => {
            println!("{VERSION}");
            ExitCode::SUCCESS
        }
        Ok(Command::Help) => {
            print!("{HELP}");
            ExitCode::SUCCESS
        }
        #[cfg(unix)]
        Ok(Command::McpBridge) => mcp_bridge(),
        #[cfg(unix)]
        Ok(Command::InSession(arguments)) => {
            eprintln!("{}", crate::login::run(&arguments));
            ExitCode::FAILURE
        }
        Ok(Command::InstallClaude(sha256)) => install_claude(&sha256),
        Ok(Command::Serve {
            options,
            with_parent,
        }) => {
            #[cfg(unix)]
            crate::login::take_environment();
            serve(options, with_parent)
        }
        Err(message) => {
            eprintln!("{message}\n\n{HELP}");
            ExitCode::from(2)
        }
    }
}

#[cfg(unix)]
fn mcp_bridge() -> ExitCode {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
    match runtime.and_then(|runtime| runtime.block_on(vanish_mcp::bridge::run())) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn install_claude(sha256: &str) -> ExitCode {
    let installed = std::env::current_exe().and_then(|program| {
        let folder = program.with_file_name("claude");
        vanish_claude::runtime::install(std::io::stdin().lock(), sha256, &folder)
    });
    match installed {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn serve(options: Options, with_parent: bool) -> ExitCode {
    // Requests wait for disks, programs and networks, not for processors.
    let workers = std::thread::available_parallelism().map_or(2, |count| count.get().clamp(2, 8));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(workers)
        .enable_all()
        .build();
    let runtime = match runtime {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("Vanish could not start: {error}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(async {
        // Before anything starts, so that a stop during the start is not lost.
        let stop = signals::Stop::listen(with_parent);
        let running = server::start(options).await?;
        // Nobody may be reading.
        let _ = writeln!(
            std::io::stdout(),
            "Vanish {VERSION} is ready on {}",
            running.address()
        );
        let why = tokio::select! {
            why = stop.requested() => why,
            () = running.asked_to_end() => "the app asked for it",
        };
        tracing::info!(why, "stopping");
        running.shutdown().await;
        stop.finished();
        Ok::<_, server::StartError>(())
    });
    // What still runs on the blocking pool cannot hold the end up.
    runtime.shutdown_timeout(std::time::Duration::from_millis(500));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(%error, "could not start");
            eprintln!("Vanish could not start: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(args: &[&str]) -> Result<Command, String> {
        parse(args.iter().map(OsString::from))
    }

    #[test]
    fn reads_the_options_of_serve() {
        let Ok(Command::Serve {
            options,
            with_parent,
        }) = parsed(&["serve", "--port=0", "--base-dir", "D:/data", "--stop-with-parent"])
        else {
            panic!("not serve");
        };
        assert_eq!(options.port, 0);
        assert_eq!(options.base_dir, Some(PathBuf::from("D:/data")));
        assert!(with_parent);
    }

    #[test]
    fn says_what_is_wrong() {
        assert_eq!(parsed(&["serve", "--port"]), Err("--port needs a value.".into()));
        assert_eq!(parsed(&["serve", "--port", "x"]), Err("x is not a port.".into()));
        assert_eq!(parsed(&["up"]), Err("Unknown command: up".into()));
        assert_eq!(parsed(&["--version"]), Ok(Command::Version));
    }
}
