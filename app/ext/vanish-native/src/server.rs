//! The server on this computer: found or started, started again when it ends, and ended with the
//! app only when the user wants that.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, TryLockError};
use std::time::{Duration, Instant};

use nsh_core::prelude::*;
use tokio::sync::Notify;
use tokio::task::spawn_blocking;
use vanish_client::contracts::{self, methods};
use vanish_client::{Client, Pending, Phase, ServerKey, ServerTarget, VERSION};
use vanish_launch::{Launch, PORT, Running};

use crate::live::{self, LiveValue};
use crate::machines;

/// A selection made in Settings applies only to the next start of the app.
static LOCAL: OnceLock<ServerTarget> = OnceLock::new();

pub fn local_key() -> &'static str {
    LOCAL.get().map_or("local", |target| target.key.as_str())
}
/// After so many starts in a row without a connection, only the user starts it again.
const STARTS: u32 = 3;
/// Held while a server is being started.
static STARTING: Mutex<()> = Mutex::new(());
/// Quitting waits no longer for a server to say what would end with it.
const ANSWER: Duration = Duration::from_secs(1);
/// So often an update looks whether the server it waits for is gone.
const GONE_EVERY: Duration = Duration::from_secs(1);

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
    static INITIAL: RefCell<Option<Pending<Option<FirstLook>>>> = const { RefCell::new(None) };
    static STARTS_LEFT: Cell<u32> = const { Cell::new(STARTS) };
    /// The app ended it or is about to, so nobody misses it.
    static STOPPED: Arc<AtomicBool> = Arc::default();
    /// The connection was lost while it is to end, or it may go on.
    static ENDS: Arc<Notify> = Arc::default();
}

fn say(state: LocalServerState, error: Option<String>) {
    STATUS.with(|status| status.replace(LocalServerStatus { state, error }));
    SHOWN.with(LiveValue::refresh);
}

fn program() -> Option<PathBuf> {
    if let Some(program) = std::env::var_os("VANISH_SERVER_BIN") {
        return Some(program.into());
    }
    bundled_program()
}

pub(crate) fn bundled_program() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "vanish.exe"
    } else {
        "vanish"
    };
    // In a folder of its own: beside the app its name would be the app's on Windows.
    let folder = std::env::current_exe().ok()?.parent()?.join("server");
    // Both Linux packages carry the matching server here.
    let shared = match std::env::consts::ARCH {
        "x86_64" => "linux-x64",
        _ => "linux-arm64",
    };
    [folder.join(name), folder.join(shared).join(name)]
        .into_iter()
        .find(|program| program.is_file())
        .or_else(|| Some(folder.join(name)))
}

/// Whether `version` is one from before `than`.
pub(crate) fn is_older(version: &str, than: &str) -> bool {
    let numbers = |version: &str| -> Vec<u64> {
        let version = version.split(['-', '+']).next().unwrap_or_default();
        version
            .split('.')
            .map(|part| part.parse().unwrap_or(0))
            .collect()
    };
    numbers(version) < numbers(than)
}

/// Whether the programs beside the server can be replaced. Windows refuses that while one of them
/// runs, and for a moment after it ended.
#[cfg(windows)]
fn is_replaceable(program: &std::path::Path) -> bool {
    let folder = program.parent().unwrap_or(program);
    let programs = |folder: PathBuf| {
        let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
        entries
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "exe"))
    };
    let mut all = programs(folder.to_owned()).chain(programs(folder.join("claude")));
    all.all(|path| std::fs::OpenOptions::new().write(true).open(path).is_ok())
}

/// Waits for a start that is under way: its server can be ended only once it is there.
fn after_start() {
    let given_up = Instant::now() + Duration::from_secs(10);
    while matches!(STARTING.try_lock(), Err(TryLockError::WouldBlock)) && Instant::now() < given_up
    {
        std::thread::sleep(Duration::from_millis(40));
    }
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

struct FirstLook {
    launch: Launch,
    has_record: bool,
    ready: Option<Running>,
}

fn find_local() -> Option<FirstLook> {
    let launch = launch()?;
    // A server starting after a crash can still have the previous process's address.
    let running = launch.running();
    Some(FirstLook {
        launch,
        has_record: running.is_some(),
        ready: running.filter(Running::answers),
    })
}

fn initial_address() -> impl FnOnce(&Option<FirstLook>) -> Option<String> {
    let stop = STOPPED.with(Arc::clone);
    move |found| {
        let ready = found.as_ref()?.ready.as_ref()?;
        (!stop.load(Ordering::Acquire)).then(|| ready.url())
    }
}

fn stopped() -> bool {
    STOPPED.with(|stop| stop.load(Ordering::Acquire))
}

fn retiring() {
    STOPPED.with(|stop| stop.store(true, Ordering::Release));
    STARTS_LEFT.set(0);
}

fn check_version(launch: &Launch, running: &Running) {
    // It went on while the app was updated. The new one starts once it is gone.
    if is_older(running.server_version.as_deref().unwrap_or("0"), VERSION) {
        let here = launch.clone();
        drop(spawn_blocking(move || here.stop_when_idle()));
    }
}

/// Adds the server of this computer to the client. Its list of the last run shows at once, and
/// it connects as soon as the server is known to run. `url` names a server somebody else runs.
pub fn add(client: &Client, local: ServerTarget, url: Option<String>) {
    KEPT.set(url.is_none());
    let mut target = LOCAL.get_or_init(|| local).clone();
    let Some(url) = url else {
        INITIAL.set(Some(client.add_server_with_lookup(
            target,
            find_local,
            initial_address(),
        )));
        return;
    };
    // Whoever names servers may name more than one, to see the app with several computers.
    let mut urls = url.split(',').map(str::trim);
    let first = urls.next().unwrap_or_default();
    target.url = first.to_owned();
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
    /// What names the server of this computer in chats and drafts.
    pub fn key() -> String {
        local_key().to_owned()
    }

    /// Use the server named in the current warning from the next start.
    pub async fn select(environment_id: String) -> Result<(), String> {
        live::command(|client| client.select_local_server(environment_id)).await
    }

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
        let Some(initial) = INITIAL.take() else {
            say(LocalServerState::Running, None);
            return;
        };
        let look = LOOK.with(Arc::clone);
        let (lost, ends) = (look.clone(), ENDS.with(Arc::clone));
        let _listening = live::listen(move |client, changes| {
            let local = ServerKey::new(local_key());
            if changes
                .servers
                .get(&local)
                .is_none_or(|server| !server.connection)
            {
                return;
            }
            match client.connection(&local).map(|status| status.phase) {
                Some(Phase::Connected) if !stopped() => STARTS_LEFT.set(STARTS),
                Some(Phase::Reconnecting) => {
                    lost.notify_one();
                    ends.notify_one();
                }
                _ => {}
            }
        });
        let first = match initial.await {
            Ok(Some(first)) => first,
            Ok(None) => {
                say(
                    LocalServerState::Failed,
                    Some("This account has no home folder.".to_owned()),
                );
                return;
            }
            Err(error) => {
                say(LocalServerState::Failed, Some(error.to_string()));
                return;
            }
        };
        let launch = first.launch;
        let mut known = Some(first.has_record);
        if let Some(running) = first.ready {
            if !stopped() {
                check_version(&launch, &running);
                say(LocalServerState::Running, None);
            }
            // The connection can fail before the listener above was installed.
            if live::client()
                .and_then(|client| client.connection(&ServerKey::new(local_key())))
                .is_some_and(|status| status.phase == Phase::Reconnecting)
            {
                look.notify_one();
            }
            look.notified().await;
            known = None;
        }
        let mut child: Option<Child> = None;
        loop {
            let has_record = match known.take() {
                Some(known) => known,
                None => {
                    let here = launch.clone();
                    spawn_blocking(move || here.running().is_some())
                        .await
                        .unwrap_or(false)
                }
            };
            // One that is ending still has its folder: looking for it would start the next one.
            if stopped() {
                look.notified().await;
                continue;
            }
            if !has_record && STARTS_LEFT.get() == 0 {
                let text = format!("The server on this computer ended {STARTS} times in a row.");
                say(LocalServerState::Failed, Some(text));
                look.notified().await;
                continue;
            }
            if !has_record {
                STARTS_LEFT.set(STARTS_LEFT.get() - 1);
                say(LocalServerState::Starting, None);
            }
            let here = launch.clone();
            let stop = STOPPED.with(Arc::clone);
            let ensured = spawn_blocking(move || {
                let _starting = STARTING.lock();
                // Linux keeps a child that ended until somebody asks how.
                let _ = child.as_mut().map(Child::try_wait);
                // A stop can win the lock before this worker gets to run.
                (!stop.load(Ordering::Acquire)).then(|| here.ensure())
            })
            .await;
            child = None;
            match ensured {
                Ok(Some(Ok((running, started)))) => {
                    child = started;
                    if stopped() {
                        look.notified().await;
                        continue;
                    }
                    if child.is_none() {
                        check_version(&launch, &running);
                    }
                    if let Some(client) = live::client() {
                        client.move_server(ServerKey::new(local_key()), running.url());
                    }
                    say(LocalServerState::Running, None);
                }
                Ok(None) => {}
                Ok(Some(Err(error))) => say(LocalServerState::Failed, Some(error.to_string())),
                Err(error) => say(LocalServerState::Failed, Some(error.to_string())),
            }
            look.notified().await;
        }
    }

    /// Looks for it, and starts it, once more.
    pub fn retry() {
        STOPPED.with(|stop| stop.store(false, Ordering::Release));
        STARTS_LEFT.set(STARTS);
        LOOK.with(|look| look.notify_one());
        ENDS.with(|ends| ends.notify_one());
    }

    /// Ends the server as soon as no agent works, which may be hours later, and waits until an
    /// update can replace it. False when `retry` was called meanwhile, or it does not end; then
    /// `retry` brings it back.
    pub async fn make_way() -> bool {
        let (true, Some(launch)) = (KEPT.get(), launch()) else {
            return true;
        };
        retiring();
        let here = launch.clone();
        let asked = spawn_blocking(move || {
            after_start();
            here.stop_when_idle()
        });
        if !asked.await.unwrap_or(false) {
            return false;
        }
        let ends = ENDS.with(Arc::clone);
        loop {
            if !stopped() {
                return false;
            }
            let here = launch.clone();
            if !spawn_blocking(move || here.is_held()).await.unwrap_or(true) {
                break;
            }
            tokio::select! {
                () = ends.notified() => {}
                () = timer(GONE_EVERY) => {}
            }
        }
        #[cfg(windows)]
        return spawn_blocking(move || {
            let given_up = Instant::now() + Duration::from_secs(20);
            while !is_replaceable(&launch.program) {
                if Instant::now() > given_up {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            true
        })
        .await
        .unwrap_or(false);
        #[cfg(not(windows))]
        true
    }

    /// What would end with each server that quitting can end: the one of this computer and those in
    /// its WSL distributions. Leaves out those without a connection.
    pub async fn quit_effects() -> Vec<QuitEffects> {
        let Some(client) = live::client() else {
            return Vec::new();
        };
        let inside = machines::distributions().into_iter();
        let servers = std::iter::once((local_key().to_owned(), None))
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
        retiring();
        spawn_blocking(move || {
            after_start();
            launch.stop()
        })
        .await
        .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutting_down_while_discovering_the_server_withholds_its_address() {
        let found = Some(FirstLook {
            launch: Launch {
                base_dir: PathBuf::new(),
                program: PathBuf::new(),
                port: PORT,
            },
            has_record: true,
            ready: Some(Running {
                pid: 1,
                origin: "http://127.0.0.1:8264".into(),
                server_version: None,
            }),
        });
        let finish = initial_address();
        retiring();
        let during_stop = finish(&found);
        LocalServer::retry();
        assert_eq!(during_stop, None);
        assert_eq!(
            initial_address()(&found).as_deref(),
            Some("ws://127.0.0.1:8264")
        );
    }

    #[test]
    fn versions_are_compared_by_their_numbers() {
        assert!(is_older("1.9.0", "1.10.0"));
        assert!(is_older("0", VERSION));
        assert!(!is_older("1.10.0", "1.10.0"));
        assert!(!is_older("2.0.0", "1.10.0"));
    }
}
