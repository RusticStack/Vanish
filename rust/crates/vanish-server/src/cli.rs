//! The command line: `vanish serve`, `vanish service`, `vanish browser setup` and
//! `vanish --version`.

use std::ffi::OsString;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use vanish_preview::{host, setup};
use vanish_settings::paths;

use crate::server::{self, Options};
#[cfg(target_os = "linux")]
use crate::service;
use crate::{VERSION, signals};

/// Where clients look for a server when no port is named.
pub const DEFAULT_PORT: u16 = 8264;

const HELP: &str = "\
Vanish runs coding agents on this computer.

Usage:
  vanish serve [options]   Run the server until it is told to stop
  vanish service install [options]
                           Keep the server of this Linux account running in the background
  vanish service status    Show whether it runs
  vanish service remove    Stop it and no longer start it
  vanish browser setup     Let this Linux computer run Vanish's browser
  vanish --version         Print the version

Options of serve:
  --base-dir FOLDER    Where Vanish keeps its data (default: VANISH_HOME or ~/.vanish)
  --port PORT          The port on 127.0.0.1 and the Tailscale address (default: 8264, 0 for any)
  --socket PATH        Listen on this socket file only (Linux)
  --stop-with-parent   Also stop when standard input closes
  --service            A service of this computer runs it: it goes on when the app quits

Options of service install: --base-dir and --port, as above

Options of browser setup:
  --base-dir FOLDER    The data folder of the server that the browser is for
";

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Serve {
        options: Options,
        with_parent: bool,
    },
    BrowserSetup {
        base_dir: Option<PathBuf>,
    },
    #[cfg(target_os = "linux")]
    Service(service::Action),
    /// Connects one agent to a server behind a socket file.
    #[cfg(unix)]
    McpBridge,
    /// Part of reading the login shell's environment, see `login`.
    #[cfg(unix)]
    InSession(Vec<OsString>),
    /// Asks the server behind a socket file to end once no agent works. `vanish-ssh` runs it
    /// before it starts a newer one.
    #[cfg(unix)]
    EndWhenIdle(PathBuf),
    /// Leads to a server here through standard input and output. The app on Windows runs it in a
    /// WSL distribution.
    #[cfg(unix)]
    Relay(String),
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
            return sha256
                .map(Command::InstallClaude)
                .ok_or("install-claude needs a SHA-256.".to_owned());
        }
        #[cfg(unix)]
        Some(crate::login::COMMAND) => return Ok(Command::InSession(args.collect())),
        #[cfg(unix)]
        Some("end-when-idle") => {
            return args
                .next()
                .map(|socket| Command::EndWhenIdle(socket.into()))
                .ok_or("end-when-idle needs the path of a socket.".to_owned());
        }
        #[cfg(unix)]
        Some("relay") => {
            let server = args.next().and_then(|server| server.into_string().ok());
            return server
                .map(Command::Relay)
                .ok_or("relay needs the path of a socket or a port.".to_owned());
        }
        Some("serve") => {}
        #[cfg(target_os = "linux")]
        Some("service") => return service_action(args).map(Command::Service),
        Some("browser") if args.next().is_some_and(|word| word == "setup") => {
            let base_dir = match args.next() {
                None => None,
                Some(name) if name == "--base-dir" => {
                    Some(args.next().ok_or("--base-dir needs a value.")?.into())
                }
                Some(other) => {
                    return Err(format!("Unknown option: {}", other.to_string_lossy()));
                }
            };
            return Ok(Command::BrowserSetup { base_dir });
        }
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
            "--service" => options.is_service = true,
            "--help" | "-h" => return Ok(Command::Help),
            _ => return Err(format!("Unknown option: {name}")),
        }
    }
    Ok(Command::Serve {
        options,
        with_parent,
    })
}

#[cfg(target_os = "linux")]
fn service_action(mut args: impl Iterator<Item = OsString>) -> Result<service::Action, String> {
    let action = args.next().unwrap_or_default();
    match action.to_str() {
        Some("install") => {
            // The same options with the same rules.
            let mut words = vec!["serve".into()];
            words.extend(args);
            let Command::Serve {
                options,
                with_parent: false,
            } = parse(words)?
            else {
                return Err("vanish service install takes --base-dir and --port.".to_owned());
            };
            if options.socket.is_some() {
                return Err("vanish service install takes --base-dir and --port.".to_owned());
            }
            Ok(service::Action::Install {
                base_dir: options.base_dir,
                port: options.port,
            })
        }
        Some("status") => Ok(service::Action::Status),
        Some("remove") => Ok(service::Action::Remove),
        _ => Err(format!(
            "Unknown command: service {}",
            action.to_string_lossy()
        )),
    }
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
        #[cfg(unix)]
        Ok(Command::EndWhenIdle(socket)) => match end_when_idle(&socket) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        },
        #[cfg(unix)]
        Ok(Command::Relay(server)) => relay(server),
        Ok(Command::InstallClaude(sha256)) => install_claude(&sha256),
        Ok(Command::Serve {
            options,
            with_parent,
        }) => {
            #[cfg(unix)]
            crate::login::take_environment();
            serve(options, with_parent)
        }
        Ok(Command::BrowserSetup { base_dir }) => set_browser_up(base_dir),
        #[cfg(target_os = "linux")]
        Ok(Command::Service(action)) => match service::run(&action) {
            Ok(told) => {
                println!("{told}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        },
        Err(message) => {
            eprintln!("{message}\n\n{HELP}");
            ExitCode::from(2)
        }
    }
}

/// The command that sets this computer up for the browser of the server with this data folder.
pub(crate) fn browser_setup(base: &Path) -> String {
    let quoted = |path: &Path| {
        let text = path.to_string_lossy();
        let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+".contains(c);
        if text.chars().all(plain) {
            text.into_owned()
        } else {
            format!("'{}'", text.replace('\'', r"'\''"))
        }
    };
    let program = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("vanish"));
    let mut command = format!("sudo {} {}", quoted(&program), host::SETUP_SUBCOMMAND);
    // sudo resets the environment, so a chosen folder has to be on the command line.
    let usual = std::env::home_dir().map(|home| home.join(paths::DEFAULT_FOLDER));
    if usual.as_deref() != Some(base) {
        command.push_str(" --base-dir ");
        command.push_str(&quoted(base));
    }
    command
}

fn set_browser_up(base_dir: Option<PathBuf>) -> ExitCode {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let done = runtime
        .map_err(|error| error.to_string())
        .and_then(|runtime| {
            runtime.block_on(async {
                let base = match base_dir {
                    Some(base) => base,
                    None => match setup::base_dir_behind_sudo().await {
                        Some(base) if std::env::var_os(paths::HOME_ENV).is_none() => base,
                        _ => {
                            let home =
                                std::env::home_dir().ok_or("this account has no home folder")?;
                            paths::base_dir(None, &home, &|name| std::env::var_os(name))
                                .map_err(|error| error.to_string())?
                        }
                    },
                };
                setup::setup(&base, &browser_setup(&base), |line| println!("{line}"))
                    .await
                    .map_err(|error| error.to_string())
            })
        });
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(unix)]
fn end_when_idle(socket: &Path) -> std::io::Result<()> {
    use std::io::Read as _;

    let mut server = std::os::unix::net::UnixStream::connect(socket)?;
    server.set_read_timeout(Some(std::time::Duration::from_secs(5)))?;
    server.write_all(
        b"POST /api/shutdown?when=idle HTTP/1.1\r\nhost: 127.0.0.1\r\nx-vanish-app: desktop\r\n\
          content-length: 0\r\nconnection: close\r\n\r\n",
    )?;
    let mut answer = [0; 12];
    server.read_exact(&mut answer)?;
    if answer == *b"HTTP/1.1 202" {
        Ok(())
    } else {
        Err(std::io::Error::other("the server does not end on request"))
    }
}

#[cfg(unix)]
fn relay(server: String) -> ExitCode {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let done = runtime.and_then(|runtime| {
        let done = runtime.block_on(vanish_ssh::relay(server));
        // Its thread may still be reading standard input.
        runtime.shutdown_background();
        done
    });
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(unix)]
fn mcp_bridge() -> ExitCode {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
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
        }) = parsed(&[
            "serve",
            "--port=0",
            "--base-dir",
            "D:/data",
            "--stop-with-parent",
        ])
        else {
            panic!("not serve");
        };
        assert_eq!(options.port, 0);
        assert_eq!(options.base_dir, Some(PathBuf::from("D:/data")));
        assert!(with_parent);
    }

    #[test]
    fn says_what_is_wrong() {
        assert_eq!(
            parsed(&["serve", "--port"]),
            Err("--port needs a value.".into())
        );
        assert_eq!(
            parsed(&["serve", "--port", "x"]),
            Err("x is not a port.".into())
        );
        assert_eq!(parsed(&["up"]), Err("Unknown command: up".into()));
        assert_eq!(parsed(&["--version"]), Ok(Command::Version));
        assert_eq!(
            parsed(&["browser", "x"]),
            Err("Unknown command: browser".into())
        );
    }

    #[test]
    fn the_setup_of_the_browser_names_the_folder_of_the_server() {
        let command = browser_setup(Path::new("/srv/it's here"));
        assert!(
            command.ends_with(r"browser setup --base-dir '/srv/it'\''s here'"),
            "{command}"
        );
        let base_dir = Some(PathBuf::from("/srv/x"));
        assert_eq!(
            parsed(&["browser", "setup", "--base-dir", "/srv/x"]),
            Ok(Command::BrowserSetup { base_dir })
        );
    }
}
