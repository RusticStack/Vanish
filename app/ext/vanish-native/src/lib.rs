//! The binding between Vanish's Rust and its TSX: small plain values and what changed,
//! no logic of its own. The TypeScript declarations are generated from these types into
//! `.nsh/types/vanish-native.d.ts`.
//!
//! Live data goes through `live`; README.md shows how an area adds its own module.

mod chat;
mod connections;
mod editors;
pub mod live;
mod log;
mod new_project;
mod projects;
mod pull_request;
mod sidebar;
mod thread_panel;
mod threads;

use std::sync::Mutex;

use nsh_core::prelude::*;
use vanish_client::{Options, ServerKey, ServerTarget};

/// How many log lines TSX is given.
const RECENT: usize = 100;

/// What the nshm exports to TSX, imported from `vanish-native`.
#[native_module("vanish-native")]
fn native(registry: &mut Registry) {
    // As early as the app loads its modules, so a panic from then on is written down.
    log::install_panic_hook();
    registry
        .module::<Diagnostics>()
        .module::<Live>()
        .module::<connections::Connections>()
        .module::<projects::Projects>()
        .module::<editors::Editors>()
        .module::<new_project::NewProjects>()
        .module::<pull_request::PullRequestChats>()
        .class::<new_project::ProjectClones>()
        .module::<sidebar::Sidebar>()
        .class::<thread_panel::ThreadPanelFeed>()
        .module::<threads::Threads>();
    chat::register(registry);
}

/// The client behind the app: starting it, running it, ending it.
#[module]
pub struct Live;

fn asked(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

#[module]
impl Live {
    /// Whether the app shows invented data: with `VANISH_FIXTURES=1`, and in tests that name
    /// no server.
    pub fn fixtures() -> bool {
        match asked("VANISH_FIXTURES") {
            Some(value) => value == "1",
            None => log::headless_test() && asked("VANISH_SERVER").is_none(),
        }
    }

    /// Starts the client and connects. Call it before anything else, so that the threads of
    /// the last run are read while the app's screens load.
    pub fn start() -> Result<(), String> {
        if live::client().is_some() {
            return Ok(());
        }
        let client = live::start(Options {
            cache_dir: nsh_core::cache_dir().map(|dir| dir.join("client")),
            ..Options::default()
        })?;
        if let Some(url) = asked("VANISH_SERVER") {
            let mut target = ServerTarget::new(ServerKey::new("local"), "This computer", url);
            target.this_machine = true;
            client.add_server(target);
        }
        Ok(())
    }

    /// Delivers changes for as long as the app runs. Call it once and do not wait for it.
    pub async fn run() {
        live::run().await;
    }

    /// Saves what the next start shows first and closes the connections.
    pub fn stop() {
        live::stop();
    }
}

/// What the app learns as it starts.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct StartReport {
    /// The run before this one did not end normally.
    pub unclean_end: bool,
}

/// The newest lines of the log, oldest first.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct LogLines {
    /// One entry or backtrace line each.
    pub lines: Vec<String>,
}

/// The local log of starts, ends and crashes.
#[module]
pub struct Diagnostics;

/// The run of this process. It holds the lock until the process is gone.
static SESSION: Mutex<Option<Option<log::Session>>> = Mutex::new(None);

#[module]
impl Diagnostics {
    /// Records the start of the app and says how the last run ended. Call it once;
    /// further calls in one process (a reload) report a clean end.
    pub fn start(version: String) -> StartReport {
        let Some(dir) = log::default_dir() else {
            return StartReport::default();
        };
        let mut session = SESSION
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut unclean_end = false;
        if session.is_none() {
            // A log that cannot be written must not keep the app from starting.
            let started = log::Session::start(&dir).unwrap_or_else(|error| {
                eprintln!("vanish: the session could not be recorded: {error}");
                None
            });
            unclean_end = started.as_ref().is_some_and(|(_, unclean)| *unclean);
            *session = Some(started.map(|(run, _)| run));
            if unclean_end {
                write(&dir, "the last run ended without a normal end");
            }
            write(
                &dir,
                &format!(
                    "start of version {}, process {}",
                    word(&version),
                    std::process::id()
                ),
            );
        }
        StartReport { unclean_end }
    }

    /// Opens the log in the system's app for it. From Rust, because TSX may only open
    /// files under a declared folder.
    pub fn open_log() {
        let Some(dir) = log::default_dir() else {
            return;
        };
        let opener = if cfg!(windows) {
            "explorer.exe"
        } else {
            "xdg-open"
        };
        if let Err(error) = std::process::Command::new(opener)
            .arg(log::log_path(&dir))
            .spawn()
        {
            eprintln!("vanish: the log could not be opened: {error}");
        }
    }

    /// Records a normal end and why it happens.
    pub fn ended(reason: String) {
        let Some(dir) = log::default_dir() else {
            return;
        };
        write(&dir, &format!("normal end: {}", word(&reason)));
        let mut session = SESSION
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(Some(run)) = session.as_mut()
            && let Err(error) = run.end()
        {
            eprintln!("vanish: the end could not be recorded: {error}");
        }
    }

    /// The newest lines of the log; changes as lines are added with `note`.
    pub fn recent(_cx: &mut ModuleCx) -> Signal<LogLines> {
        let lines = global::<LogLines>();
        lines.set(read());
        lines
    }

    /// Adds a short line of the app's own words. Never pass text from a chat.
    pub fn note(line: String, _cx: &mut ModuleCx) {
        if let Some(dir) = log::default_dir() {
            write(&dir, &word(&line));
            global::<LogLines>().set(read());
        }
    }
}

/// One line of at most 100 characters.
fn word(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(100).collect()
}

fn write(dir: &std::path::Path, entry: &str) {
    if let Err(error) = log::append(dir, entry) {
        eprintln!("vanish: the log could not be written: {error}");
    }
}

fn read() -> LogLines {
    let lines = log::default_dir().map(|dir| log::recent(&dir, RECENT));
    LogLines {
        lines: match lines {
            Some(Ok(lines)) => lines,
            Some(Err(error)) => vec![format!("the log could not be read: {error}")],
            None => Vec::new(),
        },
    }
}
