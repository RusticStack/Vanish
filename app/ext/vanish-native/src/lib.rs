//! The binding between Vanish's Rust and its TSX: small plain values and what changed,
//! no logic of its own. The TypeScript declarations are generated from these types into
//! `.nsh/types/vanish-native.d.ts`.
//!
//! Live data goes through `live`; README.md shows how an area adds its own module. Two rules, both
//! learned from pages that stayed on an old state without an error:
//!
//! - A function of TSX is called with [`live::tell`] and never with `Callback::post`, which can hand
//!   over the older of two values last. Clippy refuses the other way.
//! - A listener ends with the component or effect that adds it. In TSX, what the whole app reads is
//!   made while its module loads, never at the first use; in Rust, work that has to outlive the
//!   call goes to [`live::keep_running`].

mod accounts;
mod agent_news;
mod alerts;
#[cfg(target_os = "android")]
mod android;
mod ask;
mod busy_terminals;
mod chat;
mod composer;
mod computers;
mod connections;
mod dev_servers;
mod device;
mod editors;
mod elsewhere;
mod family;
mod files;
mod git;
pub mod live;
mod log;
mod machine_load;
mod machines;
mod new_project;
mod orca;
mod other_apps;
pub mod pictures;
mod preview;
mod projects;
mod prompt_links;
mod pull_request;
mod server;
mod settings;
mod sidebar;
mod snapshots;
mod terminal;
mod thread_origin;
mod thread_panel;
mod threads;
mod updates;
mod usage;
mod work;
mod workflows;

#[cfg(not(target_os = "android"))]
use std::cell::Cell;
use std::path::PathBuf;
use std::sync::Mutex;

use nsh_core::prelude::*;
#[cfg(not(target_os = "android"))]
use vanish_client::Mode;
use vanish_client::{Options, Wake};

/// What the nshm exports to TSX, imported from `vanish-native`.
#[native_module("vanish-native")]
fn native(registry: &mut Registry) {
    // As early as the app loads its modules, so a panic from then on is written down.
    log::install_panic_hook();
    registry
        .module::<Diagnostics>()
        .module::<Live>()
        .module::<alerts::Alerts>()
        .module::<computers::Computers>()
        .module::<connections::Connections>()
        .module::<machines::Machines>()
        .module::<other_apps::OtherApps>()
        .module::<projects::Projects>()
        .module::<prompt_links::PromptLinks>()
        .module::<editors::Editors>()
        .module::<new_project::NewProjects>()
        .module::<elsewhere::Elsewhere>()
        .module::<pull_request::PullRequestChats>()
        .class::<new_project::ProjectClones>()
        .module::<sidebar::Sidebar>()
        .module::<snapshots::SnapShots>()
        .class::<thread_origin::ThreadOrigins>()
        .class::<thread_panel::ThreadPanelFeed>()
        .module::<agent_news::AgentProgramNews>()
        .class::<busy_terminals::BusyTerminalFeed>()
        .class::<dev_servers::DevServers>()
        .class::<machine_load::MachineLoad>()
        .module::<machine_load::MachineWarnings>()
        .class::<family::FamilyFeed>()
        .class::<family::AgentsFeed>()
        .class::<family::AgentsAtWorkFeed>()
        .class::<family::SideThreadFeed>()
        .module::<server::LocalServer>()
        .module::<updates::Updates>()
        .module::<threads::Threads>();
    accounts::register(registry);
    orca::register(registry);
    chat::register(registry);
    composer::register(registry);
    device::register(registry);
    files::register(registry);
    git::register(registry);
    preview::register(registry);
    settings::register(registry);
    terminal::register(registry);
    usage::register(registry);
    workflows::register(registry);
}

#[cfg(not(target_os = "android"))]
thread_local! {
    static ONLINE: Cell<bool> = const { Cell::new(true) };
}

/// The client behind the app: starting it, running it, ending it.
#[module]
pub struct Live;

fn asked(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

/// Where the app keeps its own files: beside the server's when `VANISH_HOME` moves those.
fn folder(usual: Option<PathBuf>) -> Option<PathBuf> {
    asked("VANISH_HOME").map_or(usual, |home| Some(PathBuf::from(home).join("app")))
}

#[module]
impl Live {
    /// The phone's separate sample workspace, available before pairing.
    pub fn in_sample() -> bool {
        #[cfg(target_os = "android")]
        return android::in_sample();
        #[cfg(not(target_os = "android"))]
        false
    }

    /// Open the sample over the pairing form, or return to the same form.
    pub async fn toggle_sample() -> Result<(), String> {
        #[cfg(target_os = "android")]
        return run_on_main_thread(android::toggle_sample)
            .await
            .map_err(|why| why.to_string())?
            .map_err(|why| why.to_string());
        #[cfg(not(target_os = "android"))]
        Err("The sample workspace opens on Android.".to_owned())
    }

    /// The phone's sample, tests without a server and `VANISH_FIXTURES=1` use invented data.
    pub fn fixtures() -> bool {
        if Self::in_sample() {
            return true;
        }
        match asked("VANISH_FIXTURES") {
            Some(value) => value == "1",
            None => log::headless_test() && asked("VANISH_SERVER").is_none(),
        }
    }

    /// Starts the client and connects. Call it before anything else, so that the threads of
    /// the last run are read while the app's screens load.
    pub fn start() -> Result<(), String> {
        if Self::in_sample() || live::client().is_some() {
            return Ok(());
        }
        let options = Options {
            cache_dir: folder(nsh_core::cache_dir()).map(|dir| dir.join("client")),
            state_dir: folder(nsh_core::data_dir()).map(|dir| dir.join("pending")),
            saves_power: vanish_launch::saves_power,
            ..Options::default()
        };
        let local = (!computers::on_phone())
            .then(|| vanish_client::Client::local_server(options.state_dir.as_deref()))
            .transpose()
            .map_err(|why| format!("Could not read the selected local server. {why}"))?;
        let client = live::start(options)?;
        let Some(local) = local else {
            computers::start(&client);
            return Ok(());
        };
        let named = asked("VANISH_SERVER");
        let managed = named.is_none();
        server::add(&client, local, named);
        if managed {
            machines::start(folder(nsh_core::data_dir()));
        } else {
            machines::do_without();
        }
        Ok(())
    }

    /// Delivers changes for as long as the app runs. Call it once and do not wait for it.
    pub async fn run() {
        let _reached = preview::reach_servers();
        tokio::join!(live::run(), machines::run());
    }

    /// A request without an individual reply could not be queued.
    pub fn on_busy(#[args(message)] listener: Callback<String>) -> Stop {
        let listening = live::listen(move |_, changes| {
            if changes.busy {
                live::tell(&listener, vanish_client::CommandError::Busy.to_string());
            }
        });
        Stop::new(move || drop(listening))
    }

    /// Whether any window can be seen. While none can, less is followed.
    pub fn set_visible(visible: bool) {
        // A phone's connection is shared with its service, which also sets the timing.
        #[cfg(target_os = "android")]
        android::set_visible(visible);
        #[cfg(not(target_os = "android"))]
        if let Some(client) = live::client() {
            client.set_mode(if visible {
                Mode::Foreground
            } else {
                Mode::Minimized
            });
        }
    }

    /// Whether the app has the keyboard. Servers do less for a window that was left a while ago.
    pub fn set_focused(focused: bool) {
        #[cfg(target_os = "android")]
        android::set_in_front(focused);
        if let Some(client) = live::client() {
            client.set_focused(focused);
        }
    }

    /// The user did something in a window. While one is used, the servers keep the phone quiet.
    pub fn used() {
        if let Some(client) = live::client() {
            client.note_use();
        }
    }

    /// The computer slept, which connections do not outlive.
    pub fn woke() {
        machines::resumed();
        if let Some(client) = live::client() {
            client.wake(Wake::Resumed);
        }
    }

    /// Whether there is a network at all.
    pub fn set_online(online: bool) {
        // On a phone a network alone is not enough: Tailscale has to be up too.
        #[cfg(target_os = "android")]
        android::set_online(online);
        #[cfg(not(target_os = "android"))]
        if let Some(client) = live::client()
            && ONLINE.replace(online) != online
        {
            client.wake(if online { Wake::Online } else { Wake::Offline });
        }
    }

    /// Saves what the next start shows first and closes the connections.
    pub fn stop() {
        machines::stop();
        live::stop();
    }
}

/// What the app learns as it starts.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct StartReport {
    /// The run before this one did not end normally.
    pub unclean_end: bool,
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
            let began = std::time::Instant::now();
            // A log that cannot be written must not keep the app from starting.
            let started = log::Session::start(&dir).unwrap_or_else(|error| {
                eprintln!("vanish: the session could not be recorded: {error}");
                None
            });
            let marker_us = began.elapsed().as_micros();
            unclean_end = started.as_ref().is_some_and(|(_, unclean)| *unclean);
            *session = Some(started.map(|(run, _)| run));
            if unclean_end {
                write(&dir, "the last run ended without a normal end");
            }
            write(
                &dir,
                &format!(
                    "start of version {}, process {}, session marker {marker_us} us",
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

    /// Adds a short line of the app's own words. Never pass text from a chat.
    pub fn note(line: String) {
        if let Some(dir) = log::default_dir() {
            write(&dir, &word(&line));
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
