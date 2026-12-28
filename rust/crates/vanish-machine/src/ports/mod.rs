//! The web servers that agents and terminals run on this computer.

#[cfg(unix)]
mod agents;
mod configured;
#[cfg(any(windows, test))]
mod left_running;
mod listeners;
#[cfg(any(unix, test))]
mod stop;

use std::collections::{HashMap, HashSet};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use tokio::sync::Notify;
use tokio::time::Instant;
use url::Url;
#[cfg(unix)]
use vanish_contracts::DiscoveredLocalServerAgent;
use vanish_contracts::{
    DiscoveredLocalServer, DiscoveredLocalServerList, DiscoveredLocalServerTerminal,
    PreviewStopLocalServerError as StopError, PreviewStopLocalServerErrorReason as StopReason,
    PreviewStopLocalServerInput, ThreadId,
};

use crate::live::{Live, Watch};
use crate::time::{date, now_ms};
use configured::{Probes, normalize, page_key, server_key};
use listeners::{Listener, Sockets};

const INTERVAL: Duration = Duration::from_secs(3);
/// `0` turns the search for listeners off. Configured addresses are still asked.
const DISCOVERY_ENV: &str = "VANISH_PORT_DISCOVERY";
/// Of a browser that an agent drives.
const DEVTOOLS_ARGUMENT: &str = "--remote-debugging-port=";
/// How long a name may outlive its process when Windows gives the id away.
const NAME_FRESH_FOR: Duration = Duration::from_secs(60);

/// The local web servers. Clones share one scanner, which works only while somebody watches or
/// asks.
#[derive(Clone)]
pub struct LocalServers {
    shared: Arc<Shared>,
}

struct Shared {
    may_poll: Box<dyn Fn() -> bool + Send + Sync>,
    is_enabled: bool,
    registry: Mutex<Registry>,
    scanner: tokio::sync::Mutex<Scanner>,
    live: Arc<Live<Snapshot>>,
    scan_now: Notify,
    next_id: AtomicU64,
    /// Who is told, and the variable an agent names each command it starts with.
    command_stops: OnceLock<(&'static str, Arc<dyn CommandStops>)>,
}

/// Told when the user stops a server that is a command of an agent, so that the command's end is
/// not taken for one the agent waits for.
pub trait CommandStops: Send + Sync {
    /// The command is about to be signaled.
    fn stopped<'a>(&'a self, command: &'a str) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>>;
    /// The signal never reached it: it still runs, or ended by itself.
    fn abandoned<'a>(&'a self, command: &'a str) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>>;
}

#[derive(Default)]
struct Registry {
    terminals: HashMap<(String, String), Vec<u32>>,
    /// The configured addresses of every watcher.
    watchers: HashMap<u64, Vec<Url>>,
    /// Servers outlive their agent and a restart, so one more scan looks for them.
    wants_agent_scan: bool,
}

#[derive(Default)]
struct Scanner {
    count: u64,
    sockets: Sockets,
    probes: Probes,
    names: HashMap<u32, (Option<String>, Instant)>,
    #[cfg(unix)]
    agents: agents::AgentServers,
}

#[derive(Debug, Clone, Default)]
struct Snapshot {
    number: u64,
    /// The servers of agents and terminals.
    owned: Vec<DiscoveredLocalServer>,
    /// The configured addresses that answered, by `page_key`.
    answered: HashMap<String, DiscoveredLocalServer>,
}

#[derive(Debug, Clone, PartialEq)]
enum Owner {
    Terminal(DiscoveredLocalServerTerminal),
    #[cfg(unix)]
    Agent(ThreadId),
}

/// The servers as one client sees them.
pub struct LocalServersWatch {
    servers: LocalServers,
    id: u64,
    watch: Watch<Snapshot>,
    configured: Vec<Url>,
    last: Option<(u64, Vec<DiscoveredLocalServer>)>,
}

impl Drop for LocalServersWatch {
    fn drop(&mut self) {
        self.servers.registry().watchers.remove(&self.id);
    }
}

impl LocalServersWatch {
    /// The list, at first at once and then whenever it changes. `None` when there will be no more.
    pub async fn next(&mut self) -> Option<DiscoveredLocalServerList> {
        let Some((first, mut last)) = self.last.take() else {
            let snapshot = self.servers.scan(self.configured.clone(), false).await;
            let list = project(&snapshot, &self.configured);
            self.last = Some((snapshot.number, list.clone()));
            return Some(to_list(list));
        };
        loop {
            let snapshot = self.watch.next().await;
            // An earlier scan did not know the addresses of this client.
            let list = match &snapshot {
                Some(snapshot) if snapshot.number > first => project(snapshot, &self.configured),
                Some(_) => continue,
                None => last.clone(),
            };
            let is_new = list != last;
            last = list;
            if is_new || snapshot.is_none() {
                self.last = Some((first, last.clone()));
                return is_new.then(|| to_list(last));
            }
        }
    }
}

fn to_list(servers: Vec<DiscoveredLocalServer>) -> DiscoveredLocalServerList {
    let scanned_at = serde_json::to_value(date(now_ms())).ok();
    DiscoveredLocalServerList {
        servers,
        scanned_at: scanned_at
            .and_then(|at| at.as_str().map(str::to_owned))
            .unwrap_or_default(),
        configured_url_probing: Some(Default::default()),
    }
}

impl LocalServers {
    /// `may_poll` is asked before every repeated scan whether background work is welcome now.
    pub fn new(may_poll: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        Self {
            shared: Arc::new(Shared {
                may_poll: Box::new(may_poll),
                is_enabled: std::env::var(DISCOVERY_ENV).as_deref() != Ok("0"),
                registry: Mutex::default(),
                scanner: tokio::sync::Mutex::default(),
                live: Live::new(),
                scan_now: Notify::new(),
                next_id: AtomicU64::new(0),
                command_stops: OnceLock::new(),
            }),
        }
    }

    /// `variable` is what an agent sets on each command it starts, naming that command. Call it
    /// once.
    pub fn use_command_stops(&self, variable: &'static str, told: Arc<dyn CommandStops>) {
        if self.shared.command_stops.set((variable, told)).is_err() {
            tracing::warn!("command stops were wired twice");
        }
    }

    fn registry(&self) -> MutexGuard<'_, Registry> {
        self.shared
            .registry
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn new_id(&self) -> u64 {
        self.shared.next_id.fetch_add(1, Ordering::Relaxed)
    }

    /// The processes of a terminal now; `None` or nothing when it is gone.
    pub fn set_terminal_processes(&self, thread_id: &str, terminal_id: &str, pids: Option<&[u32]>) {
        let key = (thread_id.to_owned(), terminal_id.to_owned());
        let pids: Vec<u32> = pids
            .unwrap_or_default()
            .iter()
            .copied()
            .filter(|pid| *pid > 0)
            .collect();
        let mut registry = self.registry();
        if pids.is_empty() {
            registry.terminals.remove(&key);
        } else {
            registry.terminals.insert(key, pids);
        }
    }

    /// Scans for as long as the watch lives (`subscribeDiscoveredLocalServers`).
    #[must_use]
    pub fn watch(&self, configured_urls: &[String]) -> LocalServersWatch {
        let configured = normalize(configured_urls);
        let id = self.new_id();
        let is_first = {
            let mut registry = self.registry();
            registry.watchers.insert(id, configured.clone());
            registry.watchers.len() == 1
        };
        if is_first {
            // Nobody looked for a while, and process ids may have been given away.
            self.registry().wants_agent_scan = true;
        }
        let this = self.clone();
        let watch = self.shared.live.watch(|publish| async move {
            this.forget().await;
            loop {
                tokio::select! {
                    () = tokio::time::sleep(INTERVAL) => {
                        if !(this.shared.may_poll)() {
                            continue;
                        }
                    }
                    () = this.shared.scan_now.notified() => {}
                }
                publish.send_replace(Some(Arc::new(this.scan(Vec::new(), true).await)));
            }
        });
        LocalServersWatch {
            servers: self.clone(),
            id,
            watch,
            configured,
            last: None,
        }
    }

    /// The servers now, for an agent that asks.
    pub async fn read(&self, configured_urls: &[String]) -> Vec<DiscoveredLocalServer> {
        let configured = normalize(configured_urls);
        let snapshot = self.scan(configured.clone(), false).await;
        project(&snapshot, &configured)
    }

    async fn forget(&self) {
        let mut scanner = self.shared.scanner.lock().await;
        scanner.sockets.clear();
        scanner.names.clear();
        #[cfg(unix)]
        scanner.agents.clear();
    }

    /// Whether a command of the chat's agent left a server running. `processes` are the agent,
    /// first, and all it started: Windows has no other safe way to tell whose a process is.
    #[cfg(windows)]
    pub async fn has_agent_server(
        &self,
        _thread_id: &ThreadId,
        processes: Vec<u32>,
    ) -> Option<bool> {
        if !self.shared.is_enabled || processes.is_empty() {
            return Some(false);
        }
        let listeners = self.shared.scanner.lock().await.listeners().await?;
        let listening: Vec<u32> = listeners
            .iter()
            .filter_map(|listener| listener.pid)
            .filter(|pid| processes.contains(pid))
            .collect();
        if listening.is_empty() {
            return Some(false);
        }
        let look = tokio::task::spawn_blocking(move || {
            let table = vanish_terminal::process::process_table().ok()?;
            Some(listening.into_iter().any(|pid| {
                left_running::is_of_a_command(&table, &processes, pid)
                    && !left_running::is_driven_browser(pid)
            }))
        });
        look.await.ok()?
    }

    /// Whether a command of the chat's agent left a server running.
    #[cfg(unix)]
    pub async fn has_agent_server(
        &self,
        thread_id: &ThreadId,
        _processes: Vec<u32>,
    ) -> Option<bool> {
        if !self.shared.is_enabled {
            return Some(false);
        }
        // An id that was given away since the last scan must not keep a session open.
        self.forget().await;
        let mut scanner = self.shared.scanner.lock().await;
        let listeners = scanner.listeners().await?;
        let terminals = self.terminal_owners();
        let pids: HashSet<u32> = listeners
            .iter()
            .filter_map(|listener| listener.pid)
            .filter(|pid| !terminals.contains_key(pid))
            .collect();
        let owners = scanner.agent_owners(pids.into_iter().collect()).await?;
        Some(
            owners
                .values()
                .any(|owner| matches!(owner, Owner::Agent(id) if id == thread_id)),
        )
    }

    fn terminal_owners(&self) -> HashMap<u32, Owner> {
        let registry = self.registry();
        let mut owners = HashMap::new();
        for ((thread_id, terminal_id), pids) in &registry.terminals {
            let Ok(thread_id) = ThreadId::new(thread_id.clone()) else {
                continue;
            };
            let terminal = DiscoveredLocalServerTerminal {
                thread_id,
                terminal_id: terminal_id.clone(),
            };
            owners.extend(
                pids.iter()
                    .map(|&pid| (pid, Owner::Terminal(terminal.clone()))),
            );
        }
        owners
    }

    /// One scan with these addresses, or with those of all watchers.
    async fn scan(&self, mut configured: Vec<Url>, for_all: bool) -> Snapshot {
        let mut scanner = self.shared.scanner.lock().await;
        let scanner = &mut *scanner;
        scanner.count += 1;
        #[allow(unused_mut, reason = "agents are added on Linux")]
        let mut owners = self.terminal_owners();
        if for_all {
            for url in self.registry().watchers.values().flatten() {
                if !configured.contains(url) {
                    configured.push(url.clone());
                }
            }
        }
        // Windows does not list the servers of agents: that needs the memory of other processes.
        #[cfg(windows)]
        let may_have_agents = false;
        #[cfg(unix)]
        let may_have_agents = {
            let mut registry = self.registry();
            let wants = std::mem::take(&mut registry.wants_agent_scan);
            wants || scanner.agents.has_any()
        };
        let mut listeners = Vec::new();
        if self.shared.is_enabled
            && (!owners.is_empty() || !configured.is_empty() || may_have_agents)
        {
            match scanner.listeners().await {
                Some(found) => listeners = found,
                None => self.registry().wants_agent_scan |= may_have_agents,
            }
        }
        #[cfg(unix)]
        if may_have_agents {
            let pids: HashSet<u32> = listeners
                .iter()
                .filter_map(|listener| listener.pid)
                .collect();
            let pids = pids
                .into_iter()
                .filter(|pid| !owners.contains_key(pid))
                .collect();
            owners.extend(scanner.agent_owners(pids).await.unwrap_or_default());
        }
        let servers = one_per_port(&listeners, &owners);
        scanner.snapshot(servers, &configured).await
    }

    /// Ends a listed server with its job (`preview.stopLocalServer`).
    ///
    /// # Errors
    /// The server is not listed any more, shares its job with an agent or a shell, could not be
    /// signaled, or the system is Windows.
    #[cfg(windows)]
    pub async fn stop(&self, _input: PreviewStopLocalServerInput) -> Result<(), StopError> {
        Err(stop_error(StopReason::Unsupported, None))
    }

    /// Ends a listed server with its job (`preview.stopLocalServer`).
    ///
    /// # Errors
    /// The server is not listed any more, shares its job with an agent or a shell, or could not be
    /// signaled.
    #[cfg(unix)]
    pub async fn stop(&self, input: PreviewStopLocalServerInput) -> Result<(), StopError> {
        let not_found = || stop_error(StopReason::NotFound, None);
        let pid = u32::try_from(input.pid).map_err(|_| not_found())?;
        {
            // The id comes from a client, so who owns the port is read again.
            let mut scanner = self.shared.scanner.lock().await;
            scanner.sockets.clear();
            scanner.agents.forget(pid);
            self.registry().wants_agent_scan = true;
        }
        let listed = self.scan(Vec::new(), false).await.owned;
        if !listed
            .iter()
            .any(|server| server.pid == Some(input.pid) && server.port == input.port)
        {
            return Err(not_found());
        }
        let failed = |error: std::io::Error| stop_error(StopReason::SignalFailed, Some(&error));
        let table = stop::table().map_err(failed)?;
        // One that ended after the scan needs nothing more.
        if table.iter().any(|member| member.pid == pid) {
            let group = stop::stoppable_group(&table, pid, std::process::id())
                .ok_or_else(|| stop_error(StopReason::SharedGroup, None))?;
            // Told before the signal: the agent can report the end before this goes on.
            let command = self
                .shared
                .command_stops
                .get()
                .and_then(|(variable, told)| {
                    Some((agents::command(group, &table, variable)?, told))
                });
            if let Some((command, told)) = &command {
                told.stopped(command).await;
            }
            let signaled = stop::terminate(group);
            if !matches!(signaled, Ok(true))
                && let Some((command, told)) = &command
            {
                told.abandoned(command).await;
            }
            if signaled.map_err(failed)? {
                stop::finish(group, &table).await.map_err(failed)?;
            }
        }
        if self.shared.live.is_watched() {
            self.shared.scan_now.notify_one();
        }
        Ok(())
    }
}

fn stop_error(reason: StopReason, cause: Option<&std::io::Error>) -> StopError {
    StopError {
        tag: Default::default(),
        reason,
        cause: cause.map(|cause| cause.to_string().into()),
    }
}

impl Scanner {
    async fn listeners(&mut self) -> Option<Vec<Listener>> {
        let mut sockets = std::mem::take(&mut self.sockets);
        let read = tokio::task::spawn_blocking(move || {
            let listeners = sockets.listeners();
            (listeners, sockets)
        });
        let (listeners, sockets) = read.await.ok()?;
        self.sockets = sockets;
        listeners
    }

    #[cfg(unix)]
    async fn agent_owners(&mut self, pids: Vec<u32>) -> Option<HashMap<u32, Owner>> {
        let mut agents = std::mem::take(&mut self.agents);
        let read = tokio::task::spawn_blocking(move || {
            agents.update(&pids);
            let owner = |&pid: &u32| {
                let thread = ThreadId::new(agents.thread(pid)?.to_owned()).ok()?;
                Some((pid, Owner::Agent(thread)))
            };
            let owners = pids.iter().filter_map(owner).collect();
            (owners, agents)
        });
        let (owners, agents) = read.await.ok()?;
        self.agents = agents;
        Some(owners)
    }

    async fn snapshot(&mut self, servers: Vec<Server>, configured: &[Url]) -> Snapshot {
        let at_port = |port: u16| servers.iter().find(|server| server.port == port);
        let pages: Vec<(String, Url, Option<&Server>)> = configured
            .iter()
            .filter_map(|url| {
                let port = url.port_or_known_default()?;
                Some((page_key(url), url.clone(), at_port(port)))
            })
            .collect();
        let mut asked: Vec<(String, Option<u32>)> = Vec::new();
        for (page, _, server) in &pages {
            if !asked.iter().any(|(known, _)| known == page) {
                asked.push((page.clone(), server.and_then(|server| server.pid)));
            }
        }
        let answers = self.probes.check(asked).await;
        let is_shown = |server: &&Server| {
            let answers = |(page, _, at): &(String, Url, Option<&Server>)| {
                at.is_some_and(|at| at.port == server.port) && answers.get(page) == Some(&true)
            };
            server.owner.is_some() || pages.iter().any(answers)
        };
        let shown: Vec<&Server> = servers.iter().filter(is_shown).collect();
        self.read_names(shown.iter().filter_map(|server| server.pid))
            .await;
        let name = |pid: Option<u32>| self.names.get(&pid?).and_then(|(name, _)| name.clone());
        let owned = shown.iter().filter(|server| server.owner.is_some());
        let owned = owned
            .map(|server| server.to_contract(name(server.pid)))
            .collect();
        let mut answered = HashMap::new();
        for (page, url, server) in &pages {
            if answers.get(page) != Some(&true) || answered.contains_key(page) {
                continue;
            }
            let found = match server {
                Some(server) => DiscoveredLocalServer {
                    url: url.to_string(),
                    ..server.to_contract(name(server.pid))
                },
                None => DiscoveredLocalServer {
                    host: url.host_str().unwrap_or_default().to_owned(),
                    port: url.port_or_known_default().unwrap_or_default().into(),
                    url: url.to_string(),
                    process_name: None,
                    pid: None,
                    terminal: None,
                    agent: None,
                },
            };
            answered.insert(page.clone(), found);
        }
        Snapshot {
            number: self.count,
            owned,
            answered,
        }
    }

    async fn read_names(&mut self, pids: impl Iterator<Item = u32>) {
        let pids: HashSet<u32> = pids.collect();
        self.names
            .retain(|pid, (_, at)| pids.contains(pid) && at.elapsed() < NAME_FRESH_FOR);
        let missing: Vec<u32> = pids
            .into_iter()
            .filter(|pid| !self.names.contains_key(pid))
            .collect();
        if missing.is_empty() {
            return;
        }
        let wanted = missing.clone();
        let names = tokio::task::spawn_blocking(move || process_names(&wanted)).await;
        let mut names = names.unwrap_or_default();
        let now = Instant::now();
        self.names.extend(
            missing
                .into_iter()
                .map(|pid| (pid, (names.remove(&pid), now))),
        );
    }
}

#[cfg(windows)]
fn process_names(pids: &[u32]) -> HashMap<u32, String> {
    let table = vanish_terminal::process::process_table().unwrap_or_default();
    let without_extension = |name: String| match name.len().checked_sub(4) {
        Some(end)
            if name
                .get(end..)
                .is_some_and(|e| e.eq_ignore_ascii_case(".exe")) =>
        {
            name[..end].to_owned()
        }
        _ => name,
    };
    table
        .into_iter()
        .filter(|entry| pids.contains(&entry.pid))
        .map(|entry| (entry.pid, without_extension(entry.name)))
        .collect()
}

#[cfg(unix)]
fn process_names(pids: &[u32]) -> HashMap<u32, String> {
    let name = |&pid: &u32| {
        let name = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
        Some((pid, name.trim().to_owned())).filter(|(_, name)| !name.is_empty())
    };
    pids.iter().filter_map(name).collect()
}

#[derive(Debug, PartialEq)]
struct Server {
    port: u16,
    pid: Option<u32>,
    owner: Option<Owner>,
}

impl Server {
    fn to_contract(&self, process_name: Option<String>) -> DiscoveredLocalServer {
        let (terminal, agent) = match &self.owner {
            Some(Owner::Terminal(terminal)) => (Some(terminal.clone()), None),
            #[cfg(unix)]
            Some(Owner::Agent(thread_id)) => (
                None,
                Some(DiscoveredLocalServerAgent {
                    thread_id: thread_id.clone(),
                }),
            ),
            None => (None, None),
        };
        DiscoveredLocalServer {
            host: "localhost".to_owned(),
            port: self.port.into(),
            url: format!("http://localhost:{}", self.port),
            process_name,
            pid: self.pid.map(u64::from),
            terminal,
            agent: Some(agent),
        }
    }
}

/// A port with a listener that nobody here owns belongs to nobody: the browser may reach the
/// stranger.
fn one_per_port(listeners: &[Listener], owners: &HashMap<u32, Owner>) -> Vec<Server> {
    let mut servers: Vec<Server> = Vec::new();
    for listener in listeners {
        let owner = listener.pid.and_then(|pid| owners.get(&pid)).cloned();
        match servers
            .iter_mut()
            .find(|server| server.port == listener.port)
        {
            Some(server) => {
                if owner.is_none() || server.pid.is_none() {
                    server.owner = None;
                }
                server.pid = server.pid.or(listener.pid);
            }
            None => servers.push(Server {
                port: listener.port,
                pid: listener.pid,
                owner,
            }),
        }
    }
    servers.sort_by_key(|server| server.port);
    servers
}

/// What a client with these addresses sees: one entry per server, at its own address for it.
fn project(snapshot: &Snapshot, configured: &[Url]) -> Vec<DiscoveredLocalServer> {
    let mut first: HashMap<String, &Url> = HashMap::new();
    let mut visible: HashMap<String, DiscoveredLocalServer> = HashMap::new();
    for url in configured {
        let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default()) else {
            continue;
        };
        let key = server_key(host, port);
        first.entry(key.clone()).or_insert(url);
        if let Some(server) = snapshot.answered.get(&page_key(url)) {
            visible.entry(key).or_insert_with(|| DiscoveredLocalServer {
                url: url.to_string(),
                ..server.clone()
            });
        }
    }
    for server in &snapshot.owned {
        let key = server_key(&server.host, u16::try_from(server.port).unwrap_or_default());
        let url = first
            .get(&key)
            .map_or_else(|| server.url.clone(), |url| url.to_string());
        visible.entry(key).or_insert_with(|| DiscoveredLocalServer {
            url,
            ..server.clone()
        });
    }
    let mut servers: Vec<DiscoveredLocalServer> = visible.into_values().collect();
    servers.sort_by(|a, b| a.port.cmp(&b.port).then_with(|| a.host.cmp(&b.host)));
    servers
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terminal(id: &str) -> Owner {
        Owner::Terminal(DiscoveredLocalServerTerminal {
            thread_id: ThreadId::new("chat").unwrap(),
            terminal_id: id.to_owned(),
        })
    }

    #[test]
    fn a_port_shared_with_a_stranger_is_nobodys() {
        let owners = HashMap::from([(10, terminal("a")), (11, terminal("a"))]);
        let listener = |port, pid| Listener { port, pid };
        let owned = |listeners: &[Listener]| -> Vec<bool> {
            one_per_port(listeners, &owners)
                .iter()
                .map(|server| server.owner.is_some())
                .collect()
        };
        assert_eq!(
            owned(&[listener(1, Some(10)), listener(1, Some(11))]),
            [true]
        );
        for stranger in [Some(99), None] {
            assert_eq!(
                owned(&[listener(1, Some(10)), listener(1, stranger)]),
                [false]
            );
            assert_eq!(
                owned(&[listener(1, stranger), listener(1, Some(10))]),
                [false]
            );
        }
    }

    #[tokio::test]
    async fn the_server_of_a_terminal_is_listed_without_a_request() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let servers = LocalServers::new(|| true);
        let ours = |list: Vec<DiscoveredLocalServer>| {
            list.into_iter()
                .find(|server| server.port == u64::from(port))
        };
        assert_eq!(ours(servers.read(&[]).await), None);

        let mut watch = servers.watch(&[]);
        assert_eq!(ours(watch.next().await.unwrap().servers), None);
        servers.set_terminal_processes("chat", "one", Some(&[std::process::id()]));
        let listed = ours(watch.next().await.unwrap().servers).unwrap();
        assert_eq!(listed.url, format!("http://localhost:{port}"));
        assert_eq!(listed.terminal.unwrap().terminal_id, "one");
        assert!(listed.process_name.unwrap().starts_with("vanish_machine"));
        // Bytes nobody asked for break servers that do not speak HTTP.
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );

        servers.set_terminal_processes("chat", "one", None);
        assert_eq!(ours(watch.next().await.unwrap().servers), None);
    }

    #[tokio::test]
    async fn a_configured_address_is_listed_while_it_answers() {
        let app = axum_like_page();
        let servers = LocalServers::new(|| true);
        let urls = [
            format!("http://127.0.0.1:{app}/app#home"),
            "http://localhost:9/".to_owned(),
        ];
        let listed = servers.read(&urls).await;
        assert_eq!(listed.len(), 1);
        assert_eq!(
            (listed[0].url.as_str(), listed[0].agent.clone()),
            (urls[0].as_str(), Some(None))
        );
    }

    fn axum_like_page() -> u16 {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let _ = stream.read(&mut [0; 1024]);
                let head = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 0\r\n";
                let _ = write!(stream, "{head}Connection: close\r\n\r\n");
            }
        });
        port
    }

    /// The address at which a test waits for the port of the server it started.
    const TELL: &str = "VANISH_TEST_TELL_PORT";

    #[test]
    #[ignore = "the server that another test starts"]
    fn listens_for_another_test() {
        use std::io::Write as _;

        let Ok(told) = std::env::var(TELL) else {
            return;
        };
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port().to_string();
        let mut told = std::net::TcpStream::connect(told).unwrap();
        told.write_all(port.as_bytes()).unwrap();
        drop(told);
        std::thread::sleep(Duration::from_secs(60));
    }

    async fn told_port(listener: tokio::net::TcpListener) -> u64 {
        use tokio::io::AsyncReadExt as _;

        let mut port = String::new();
        let (mut stream, _) = listener.accept().await.unwrap();
        stream.read_to_string(&mut port).await.unwrap();
        port.parse().unwrap()
    }

    #[cfg(windows)]
    fn myself(test: &str, tell: &str) -> std::process::Command {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args(["--ignored", "--exact", &format!("ports::tests::{test}")])
            .env(TELL, tell)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        command
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "the shell that another test starts"]
    #[expect(
        clippy::zombie_processes,
        reason = "it ends before the server it leaves"
    )]
    fn leaves_a_server_for_another_test() {
        if let Ok(tell) = std::env::var(TELL) {
            myself("listens_for_another_test", &tell).spawn().unwrap();
        }
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "the agent that another test starts"]
    fn runs_a_command_for_another_test() {
        if let Ok(tell) = std::env::var(TELL) {
            let shell = myself("leaves_a_server_for_another_test", &tell).status();
            assert!(shell.unwrap().success());
            std::thread::sleep(Duration::from_secs(60));
        }
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_server_that_an_agent_left_running_keeps_its_session() {
        use vanish_terminal::process::OwnedChild;

        let tell = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = tell.local_addr().unwrap().to_string();
        let agent = myself("runs_a_command_for_another_test", &address);
        let agent = OwnedChild::spawn(&mut agent.into()).unwrap();
        let servers = LocalServers::new(|| true);
        let id = ThreadId::new("chat").unwrap();
        let program = agent.members().pids()[0];
        assert_eq!(
            servers.has_agent_server(&id, vec![program]).await,
            Some(false)
        );
        told_port(tell).await;
        assert_eq!(
            servers.has_agent_server(&id, agent.members().pids()).await,
            Some(true)
        );

        let own = std::process::id();
        let _listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        assert_eq!(
            servers.has_agent_server(&id, vec![own]).await,
            Some(false),
            "the agent's own port"
        );
        drop(agent);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_server_of_an_agent_is_listed_and_ends_when_asked() {
        use std::os::unix::process::CommandExt as _;

        let tell = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        // The shell stands for the agent, whose commands get a process group of their own. With
        // its -m the shell would need a terminal for that.
        let mut agent = std::process::Command::new("sh")
            .args([
                "-c",
                "setsid \"$0\" --ignored --exact ports::tests::listens_for_another_test & wait",
            ])
            .arg(std::env::current_exe().unwrap())
            .env("VANISH_THREAD_ID", "chat")
            .env(TELL, tell.local_addr().unwrap().to_string())
            .stdout(std::process::Stdio::null())
            .process_group(0)
            .spawn()
            .unwrap();
        let port = told_port(tell).await;

        let servers = LocalServers::new(|| true);
        let id = ThreadId::new("chat").unwrap();
        servers.registry().wants_agent_scan = true;
        let listed = servers.read(&[]).await;
        let listed = listed
            .into_iter()
            .find(|server| server.port == port)
            .unwrap();
        assert_eq!(listed.agent.unwrap().unwrap().thread_id, id);
        assert_eq!(servers.has_agent_server(&id, Vec::new()).await, Some(true));

        let pid = listed.pid.unwrap();
        let wrong = servers
            .stop(PreviewStopLocalServerInput {
                pid,
                port: port ^ 1,
            })
            .await;
        assert_eq!(wrong.unwrap_err().reason, StopReason::NotFound);
        servers
            .stop(PreviewStopLocalServerInput { pid, port })
            .await
            .unwrap();
        assert!(
            agent.wait().unwrap().success(),
            "the agent itself was not signaled"
        );
        assert!(
            !servers
                .read(&[])
                .await
                .iter()
                .any(|server| server.port == port)
        );
    }
}
