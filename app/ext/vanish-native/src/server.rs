//! The server on this computer: found or started, started again when it ends, and ended with the
//! app only when the user wants that.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::process::Child;
use std::sync::{Arc, Mutex, TryLockError};
use std::time::{Duration, Instant};

use nsh_core::prelude::*;
use tokio::sync::Notify;
use tokio::task::spawn_blocking;
use vanish_client::contracts::{self, methods};
use vanish_client::{Client, Phase, ServerKey, ServerTarget};
use vanish_launch::{Launch, PORT};

use crate::live::{self, LiveValue};
use crate::machines;

/// The key of the server on this computer.
pub const LOCAL: &str = "local";
/// After so many starts in a row without a connection, only the user starts it again.
const STARTS: u32 = 3;
/// Held while a server is being started: it can be ended only once it is there.
static STARTING: Mutex<()> = Mutex::new(());
/// Quitting waits no longer for a server to say what would end with it.
const ANSWER: Duration = Duration::from_secs(1);

/// How the server on this computer stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, PropEnum)]
pub enum LocalServerState {
    #[default]
    Starting,
    Running,
    Failed,
}

/// The server on this computer.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct LocalServerStatus {
    /// How it stands.
    pub state: LocalServerState,
    /// Why there is none, as text for the user.
    pub error: Option<String>,
}

/// What would end with a server.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct QuitEffects {
    /// Its key.
    pub server: String,
    /// The name of the WSL distribution it runs in; none for the server of this computer.
    pub distribution: Option<String>,
    /// It did not say, so nothing else here counts.
    pub unknown: bool,
    /// The system started it: it goes on whatever the app does.
    pub service: bool,
    /// Chats whose agent works or is about to.
    pub agents: u32,
    /// Scheduled tasks with a next time.
    pub schedules: u32,
    /// Workflow runs that have not ended.
    pub workflows: u32,
    /// Chats that go on by themselves later.
    pub watches: u32,
    /// Phones and other computers that are connected.
    pub devices: u32,
}

thread_local! {
    static STATUS: RefCell<LocalServerStatus> = RefCell::default();
    static SHOWN: LiveValue<LocalServerStatus> = LiveValue::new(
        |_| false,
        |_| STATUS.with(|status| status.borrow().clone()),
    );
    /// The connection was lost, or the user asks for another try.
    static LOOK: Arc<Notify> = Arc::default();
    /// Whether the app starts and ends this server at all.
    static KEPT: Cell<bool> = const { Cell::new(false) };
    static STARTS_LEFT: Cell<u32> = const { Cell::new(STARTS) };
    /// The app ended it, so nobody misses it.
    static STOPPED: Cell<bool> = const { Cell::new(false) };
}

fn say(state: LocalServerState, error: Option<String>) {
    STATUS.with(|status| status.replace(LocalServerStatus { state, error }));
    SHOWN.with(LiveValue::refresh);
}

fn program() -> Option<PathBuf> {
    if let Some(program) = std::env::var_os("VANISH_SERVER_BIN") {
        return Some(program.into());
    }
    let name = if cfg!(windows) {
        "vanish.exe"
    } else {
        "vanish"
    };
    // In a folder of its own: beside the app its name would be the app's on Windows.
    Some(
        std::env::current_exe()
            .ok()?
            .parent()?
            .join("server")
            .join(name),
    )
}

fn launch() -> Option<Launch> {
    let base_dir = std::env::var_os("VANISH_HOME")
        .filter(|folder| !folder.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(std::env::home_dir()?.join(".vanish")))?;
    Some(Launch {
        program: program()?,
        base_dir,
        port: PORT,
    })
}

/// Adds the server of this computer to the client. Its list of the last run shows at once, and
/// it connects as soon as the server is known to run. `url` names a server somebody else runs.
pub fn add(client: &Client, url: Option<String>) {
    KEPT.set(url.is_none());
    let running = || launch()?.running().map(|running| running.url());
    let url = url.or_else(running).unwrap_or_default();
    // Whoever names servers may name more than one, to see the app with several computers.
    let mut urls = url.split(',').map(str::trim);
    let first = urls.next().unwrap_or_default();
    let mut target = ServerTarget::new(ServerKey::new(LOCAL), "This computer", first);
    target.this_machine = true;
    client.add_server(target);
    for (url, number) in urls.zip(2..) {
        let key = ServerKey::new(format!("computer-{number}"));
        client.add_server(ServerTarget::new(key, format!("Computer {number}"), url));
    }
}

/// The server on this computer.
#[module]
pub struct LocalServer;

#[module]
impl LocalServer {
    /// How it stands.
    pub fn now() -> LocalServerStatus {
        SHOWN.with(LiveValue::now)
    }

    /// Hears every later state.
    pub fn on_change(#[args(status)] listener: Callback<LocalServerStatus>) -> Stop {
        SHOWN.with(|shown| shown.on_change(listener))
    }

    /// Finds or starts the server, and again whenever its connection is lost, for as long as
    /// the app runs. Call it once and do not wait for it.
    pub async fn keep() {
        if !KEPT.get() {
            say(LocalServerState::Running, None);
            return;
        }
        let Some(launch) = launch() else {
            say(
                LocalServerState::Failed,
                Some("This account has no home folder.".to_owned()),
            );
            return;
        };
        let look = LOOK.with(Arc::clone);
        let lost = look.clone();
        let _listening = live::listen(move |client, changes| {
            let local = ServerKey::new(LOCAL);
            if changes
                .servers
                .get(&local)
                .is_none_or(|server| !server.connection)
            {
                return;
            }
            match client.connection(&local).map(|status| status.phase) {
                Some(Phase::Connected) => STARTS_LEFT.set(STARTS),
                Some(Phase::Reconnecting) => lost.notify_one(),
                _ => {}
            }
        });
        let mut child: Option<Child> = None;
        loop {
            let here = launch.clone();
            let running = spawn_blocking(move || here.running()).await.ok().flatten();
            if running.is_none() && STARTS_LEFT.get() == 0 {
                if !STOPPED.get() {
                    let text =
                        format!("The server on this computer ended {STARTS} times in a row.");
                    say(LocalServerState::Failed, Some(text));
                }
                look.notified().await;
                continue;
            }
            if running.is_none() {
                STARTS_LEFT.set(STARTS_LEFT.get() - 1);
                say(LocalServerState::Starting, None);
            }
            let here = launch.clone();
            let ensured = spawn_blocking(move || {
                let _starting = STARTING.lock();
                // Linux keeps a child that ended until somebody asks how.
                let _ = child.as_mut().map(Child::try_wait);
                here.ensure()
            })
            .await;
            child = None;
            match ensured {
                Ok(Ok((running, started))) => {
                    child = started;
                    if let Some(client) = live::client() {
                        client.move_server(ServerKey::new(LOCAL), running.url());
                    }
                    say(LocalServerState::Running, None);
                }
                Ok(Err(error)) => say(LocalServerState::Failed, Some(error.to_string())),
                Err(error) => say(LocalServerState::Failed, Some(error.to_string())),
            }
            look.notified().await;
        }
    }

    /// Looks for it, and starts it, once more.
    pub fn retry() {
        STOPPED.set(false);
        STARTS_LEFT.set(STARTS);
        LOOK.with(|look| look.notify_one());
    }

    /// What would end with each server that quitting can end: the one of this computer and those in
    /// its WSL distributions. Leaves out those without a connection.
    pub async fn quit_effects() -> Vec<QuitEffects> {
        let Some(client) = live::client() else {
            return Vec::new();
        };
        let inside = machines::distributions().into_iter();
        let servers = std::iter::once((LOCAL.to_owned(), None))
            .chain(inside.map(|(server, name)| (server, Some(name))));
        let mut asked = Vec::new();
        for (server, distribution) in servers {
            let key = ServerKey::new(&server);
            let connection = client.connection(&key);
            if connection.is_some_and(|status| status.phase == Phase::Connected) {
                let answer =
                    client.call::<methods::ServerGetQuitEffects>(key, &contracts::Empty {});
                asked.push((server, distribution, answer));
            }
        }
        let mut late = std::pin::pin!(timer(ANSWER));
        let mut is_late = false;
        let mut all = Vec::new();
        for (server, distribution, mut answer) in asked {
            let answer = if is_late {
                answer.try_take()
            } else {
                tokio::select! {
                    biased;
                    answer = &mut answer => Some(answer),
                    () = &mut late => {
                        is_late = true;
                        None
                    }
                }
            };
            let of = QuitEffects {
                server,
                distribution,
                ..QuitEffects::default()
            };
            all.push(match answer {
                Some(Ok(ends)) => QuitEffects {
                    service: ends.service,
                    agents: ends.agents,
                    schedules: ends.schedules,
                    workflows: ends.workflows,
                    watches: ends.watches,
                    devices: ends.devices,
                    ..of
                },
                failed => {
                    let why = failed.and_then(Result::err).map(|error| error.to_string());
                    let why = why.as_deref().unwrap_or("no answer in time");
                    eprintln!("vanish: a server did not say what ends with it: {why}");
                    QuitEffects {
                        unknown: true,
                        ..of
                    }
                }
            });
        }
        all
    }

    /// Ends the server and whatever its agents are doing. False when it does not end.
    pub async fn stop() -> bool {
        let (true, Some(launch)) = (KEPT.get(), launch()) else {
            return true;
        };
        // Its connection is about to be lost, which is no reason to start it again.
        STOPPED.set(true);
        STARTS_LEFT.set(0);
        spawn_blocking(move || {
            let given_up = Instant::now() + Duration::from_secs(10);
            while matches!(STARTING.try_lock(), Err(TryLockError::WouldBlock))
                && Instant::now() < given_up
            {
                std::thread::sleep(Duration::from_millis(40));
            }
            launch.stop()
        })
        .await
        .unwrap_or(false)
    }
}
