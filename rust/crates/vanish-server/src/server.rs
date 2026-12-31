//! One running server: what it is made of, the order it starts in and the order it stops in.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use http::{Request, Response};
use hyper::body::Incoming;
use serde_json::Value;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use vanish_assets::Assets;
use vanish_core::dispatch::Dispatcher;
use vanish_core::dispatch::launch::{LaunchHost, Launches};
use vanish_core::effects::Effects;
use vanish_core::model::SettingsSource as _;
use vanish_core::recovery;
use vanish_core::settling::Settling;
use vanish_core::store::Store;
use vanish_core::supervise;
use vanish_core::threads::Threads;
use vanish_db::{Database, LockError, OwnerLock, Schema};
use vanish_device::Devices;
use vanish_git::checkpoint::Checkpoints;
use vanish_github::clone::CloneTracker;
use vanish_github::{GhProgram, GitHub, Gitea, Providers as SourceProviders};
use vanish_http::secrets::{SecretError, SecretStore};
use vanish_http::{Body, Limits, ListenError, ServerOptions};
use vanish_launch::Launch;
use vanish_machine::{Editors, HostResources, LocalServers, Processes};
use vanish_mcp::host::Bridge;
use vanish_mcp::sessions::ChatSessions;
use vanish_mcp::{Mcp, Services};
use vanish_peers::{Listed, Neighbours, OwnTailnet, Peers};
use vanish_preview::Preview;
use vanish_projects::{Projects, Workspaces};
use vanish_providers::autoupdate::AutoUpdates;
use vanish_providers::registry::Providers;
use vanish_settings::cleanup::StorageCleanup;
use vanish_settings::keybindings::Keybindings;
use vanish_settings::ownership::{self, Published, RuntimeState};
use vanish_settings::paths::{self, DataFolderError, DataPaths, ForeignFolders};
use vanish_settings::settings::Settings;
use vanish_setup::{SetupScripts, WorktreeSetups};
use vanish_terminal::TerminalManager;
use vanish_usage::Usage;
use vanish_workflows::tasks::ScheduledTasks;
use vanish_workflows::time::SystemClock;
use vanish_workflows::workflow::{self, Workflows};
use vanish_workspace::identity::RepositoryIdentities;

use crate::background::Background;
#[cfg(target_os = "linux")]
use crate::commands;
use crate::core::Core;
use crate::database::DatabaseCare;
use crate::diffs::Diffs;
use crate::disk::{Disk, Folders};
use crate::environment::Environment;
use crate::host::assets::AssetHost;
use crate::host::chats::ChatHost;
use crate::host::cleanup::{CleanupHost, follow_deletions};
use crate::host::computer::{Computer, Stops};
use crate::host::core::{CoreHost, Policy, Preparing};
use crate::host::elsewhere::OtherComputers;
use crate::host::launch::ChatStarts;
use crate::host::mcp::ToolHost;
use crate::host::peers::PeerHost;
use crate::host::projects::{Overrides, ProjectsHost};
use crate::host::records::{CurrentSettings, Records};
use crate::host::secret_requests::SecretRequests;
use crate::host::settling::SettleHost;
use crate::host::source::Source;
use crate::host::task_folders;
use crate::host::terminals::TerminalHost;
use crate::host::texts::Texts;
use crate::host::upkeep::{NobodyWorks, Upkeep};
use crate::host::usage::UsageHost;
use crate::host::workflows::{self, WorkflowHost};
use crate::intake::Intake;
use crate::methods::machine::Machine;
use crate::methods::providers;
use crate::ports::Ports;
use crate::replay::{self, Accounts};
use crate::repositories::Repositories;
use crate::rpc::{Connection, blocking};
use crate::self_update::{Installed, Next};
use crate::stopping::Stopping;
use crate::wrong_tokens::WrongTokens;
use crate::{VERSION, awake, clock, logs, mcp_starts};

/// How long background work may take to end.
const TASKS_END_WITHIN: Duration = Duration::from_secs(2);
/// How long agents may take to end. Windows gives a program about five seconds in all.
const SESSIONS_END_WITHIN: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Instead of `VANISH_HOME` or `~/.vanish`.
    pub base_dir: Option<PathBuf>,
    /// 0 for any free port.
    pub port: u16,
    /// Listen on this socket file and nowhere else.
    pub socket: Option<PathBuf>,
    /// A service of this computer started it, so it goes on when the app quits.
    pub is_service: bool,
}

impl Options {
    #[must_use]
    pub fn new(port: u16) -> Self {
        Self {
            base_dir: None,
            port,
            socket: None,
            is_service: false,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("this account has no home folder")]
    NoHome,
    #[error(transparent)]
    DataFolder(#[from] DataFolderError),
    #[error(transparent)]
    Owner(#[from] LockError),
    #[error("cannot write the log: {0}")]
    Log(std::io::Error),
    #[error(transparent)]
    Database(#[from] vanish_db::Error),
    #[error(transparent)]
    Core(#[from] vanish_core::model::Error),
    #[error(transparent)]
    Secrets(#[from] SecretError),
    #[error("cannot read the id of this server: {0}")]
    Identity(std::io::Error),
    #[error("cannot load the scheduled tasks: {0}")]
    Tasks(#[from] vanish_workflows::tasks::TaskError),
    #[error("cannot load the workflows: {0}")]
    Workflows(#[from] vanish_workflows::workflow::Error),
    #[error("cannot use the folder of attachments: {0}")]
    Attachments(std::io::Error),
    #[error("cannot tell which folder this program is in: {0}")]
    Program(std::io::Error),
    #[error("cannot start the terminals: {0}")]
    Terminals(std::io::Error),
    #[error("cannot watch for Tailscale: {0}")]
    Tailscale(String),
    #[error(transparent)]
    Listen(#[from] ListenError),
}

/// Everything the methods work with.
pub(crate) struct Server {
    pub(crate) paths: DataPaths,
    pub(crate) environment: Arc<Environment>,
    pub(crate) settings: Arc<Settings>,
    pub(crate) keybindings: Arc<Keybindings>,
    pub(crate) db: Database,
    pub(crate) records: Records,
    pub(crate) disk: Disk,
    pub(crate) background: Arc<Background>,
    pub(crate) source: Arc<Source>,
    pub(crate) texts: Arc<Texts>,
    pub(crate) terminals: TerminalManager,
    #[cfg(target_os = "linux")]
    pub(crate) scopes: Arc<vanish_terminal::process::AgentScopes>,
    pub(crate) clones: CloneTracker,
    pub(crate) usage: Usage,
    pub(crate) core: Core,
    pub(crate) assets: Assets,
    pub(crate) machine: Arc<Machine>,
    pub(crate) launch_host: Arc<dyn LaunchHost>,
    pub(crate) effects: Effects,
    pub(crate) setups: WorktreeSetups,
    pub(crate) cleanup: StorageCleanup<CleanupHost>,
    pub(crate) settling: Settling,
    pub(crate) database: DatabaseCare,
    pub(crate) diffs: Diffs,
    pub(crate) stopping: Stopping,
    pub(crate) intake: Intake,
    /// The other computers of the same person.
    pub(crate) peers: Peers,
    /// Starts the agent steps of workflows, also of those on another computer.
    pub(crate) steps: Arc<WorkflowHost>,
    pub(crate) projects: Projects,
    pub(crate) repositories: Arc<Repositories>,
    pub(crate) workspaces: Workspaces,
    pub(crate) providers: Providers,
    pub(crate) threads: Threads,
    /// The browser of agents and the user.
    pub(crate) preview: Preview,
    /// Android emulators and phones of this computer.
    pub(crate) devices: Devices,
    /// Where that browser reaches the files the server shows; see `files_door`.
    pub(crate) files_origin: tokio::sync::OnceCell<String>,
    /// Set once the server listens.
    pub(crate) on_tailnet: OnceLock<vanish_http::OnTailnet>,
    /// What the sessions of chats connect to.
    pub(crate) tools: Arc<ChatSessions>,
    /// Set once the address is known.
    pub(crate) mcp: OnceLock<Arc<Mcp>>,
    pub(crate) secrets: Arc<SecretRequests>,
    pub(crate) asked_to_end: Notify,
    /// Somebody waits already for the end of the agents' work.
    ends_at_rest: AtomicBool,
    pub(crate) wrong_tokens: WrongTokens,
    pub(crate) ports: Ports,
    pub(crate) scheduled: ScheduledTasks,
    pub(crate) workflows: Workflows,
    /// Held by the import from Orca that runs.
    pub(crate) orca: tokio::sync::Mutex<()>,
    pub(crate) whose: Accounts,
    /// Work that belongs to no request. It ends when `stop` says so.
    pub(crate) tasks: TaskTracker,
    pub(crate) stop: CancellationToken,
    connections: AtomicU64,
    /// How many of them are open.
    pub(crate) connected: AtomicU32,
    pub(crate) is_service: AtomicBool,
    /// Where it can put a newer version of itself.
    pub(crate) installed: Option<Installed>,
    /// The version that takes over when this server has ended.
    pub(crate) next: std::sync::Mutex<Option<Next>>,
    /// How this computer would start this server by itself. Nothing behind a socket file: the app
    /// starts such a server over SSH.
    pub(crate) launch: Option<Launch>,
}

impl Server {
    /// Whether it goes on when the app quits.
    pub(crate) fn goes_on_alone(&self) -> bool {
        self.is_service.load(Ordering::Relaxed)
            || self
                .launch
                .as_ref()
                .is_some_and(|launch| launch.service().is_chosen())
    }

    /// Runs background work until it is done or the server stops.
    pub(crate) fn spawn(&self, work: impl Future<Output = ()> + Send + 'static) {
        let stop = self.stop.clone();
        self.tasks.spawn(async move {
            tokio::select! {
                () = work => {}
                () = stop.cancelled() => {}
            }
        });
    }

    /// Ends the server as soon as no agent works.
    pub(crate) fn end_at_rest(self: &Arc<Self>) {
        if self.ends_at_rest.swap(true, Ordering::Relaxed) {
            return;
        }
        let server = Arc::clone(self);
        self.spawn(async move {
            crate::awake::at_rest(&server.records).await;
            server.asked_to_end.notify_one();
        });
    }

    /// A loop that has to run as long as the server: started again after an error or a panic.
    fn keep<W>(self: &Arc<Self>, what: &'static str, work: impl Fn(Arc<Self>) -> W + Send + 'static)
    where
        W: Future<Output = Result<(), vanish_core::model::Error>> + Send + 'static,
    {
        let server = Arc::clone(self);
        self.spawn(supervise::keep(what, move || work(Arc::clone(&server))));
    }
}

/// Everything that has tables in the database. One that is missing here makes its own at the first
/// start, and the second start then refuses the file as one of a newer program.
const TABLES: &[Schema] = &[
    vanish_core::store::SCHEMA,
    vanish_workflows::tasks::SCHEMA,
    vanish_workflows::workflow::SCHEMA,
    task_folders::SCHEMA,
    vanish_peers::SCHEMA,
];

/// What start reads from the secret store.
struct Stored {
    store: SecretStore,
    assets_key: Vec<u8>,
    request_salt: Vec<u8>,
}

impl Stored {
    fn open(store: &SecretStore) -> Result<Self, StartError> {
        Ok(Self {
            assets_key: random_secret(store, vanish_assets::SIGNING_KEY)?,
            request_salt: random_secret(store, "secret-request-salt")?,
            store: store.clone(),
        })
    }
}

/// A stored key, made on the first start.
fn random_secret(store: &SecretStore, name: &str) -> Result<Vec<u8>, StartError> {
    if let Some(value) = store.get(name)? {
        return Ok(value);
    }
    let mut value = vec![0; 32];
    getrandom::fill(&mut value)
        .map_err(|error| StartError::Identity(std::io::Error::other(error)))?;
    store.set(name, &value)?;
    Ok(value)
}

/// Where the machine page reads what the agents use.
#[cfg(target_os = "linux")]
fn agent_groups(
    scopes: &vanish_terminal::process::AgentScopes,
) -> Option<vanish_machine::AgentGroups> {
    let groups = scopes.control_groups()?;
    let agents = groups
        .agents
        .into_iter()
        .map(|group| vanish_machine::AgentGroup {
            control_group: group.path,
            thread_id: group.thread_id,
            agent: group.agent,
        });
    Some(vanish_machine::AgentGroups {
        slice: groups.slice,
        agents: agents.collect(),
    })
}

struct Door(Arc<Server>);

impl vanish_http::App for Door {
    type Rpc = Connection;

    fn environment(&self) -> Value {
        self.0.environment.descriptor()
    }

    fn rpc(&self) -> Arc<Connection> {
        let number = self.0.connections.fetch_add(1, Ordering::Relaxed);
        self.0.connected.fetch_add(1, Ordering::Relaxed);
        Arc::new(Connection {
            server: Arc::clone(&self.0),
            id: format!("connection-{number}"),
            profiles: OnceLock::new(),
        })
    }

    fn route(&self, request: Request<Incoming>) -> impl Future<Output = Response<Body>> + Send {
        crate::routes::answer(Arc::clone(&self.0), request)
    }
}

/// A started server. [`Self::shutdown`] ends it properly; dropping it does not.
pub struct Running {
    server: Arc<Server>,
    door: vanish_http::Server,
    address: String,
    published: Option<Published>,
    owner: OwnerLock,
    accounts: [JoinHandle<()>; 2],
}

fn environment_variable(name: &str) -> Option<OsString> {
    std::env::var_os(name)
}

/// Names a file with the other computers for a server that keeps away from real accounts. It
/// never asks Tailscale for them.
const OTHER_COMPUTERS: &str = "VANISH_OTHER_COMPUTERS";

fn neighbours(whose: &Accounts) -> Arc<dyn Neighbours> {
    if *whose == Accounts::Real {
        return Arc::new(OwnTailnet);
    }
    let list = environment_variable(OTHER_COMPUTERS).unwrap_or_default();
    Arc::new(Listed(PathBuf::from(list)))
}

/// What a start needs from disks, off the async threads.
struct Prepared {
    paths: DataPaths,
    owner: OwnerLock,
    home: PathBuf,
    whose: Accounts,
}

fn prepare(options: &Options) -> Result<Prepared, StartError> {
    let whose = Accounts::choose(|name| environment_variable(name)?.into_string().ok());
    let home = whose
        .fakes()
        .map_or_else(std::env::home_dir, |folder| Some(folder.join("home")))
        .filter(|home| home.is_absolute())
        .ok_or(StartError::NoHome)?;
    // The fakes have a home folder of their own, whatever this variable says.
    let variable = |name: &str| {
        let is_foreign = name == paths::HOME_ENV && whose.fakes().is_some();
        environment_variable(name).filter(|_| !is_foreign)
    };
    let base = paths::base_dir(options.base_dir.as_deref(), &home, &variable)?;
    let paths = DataPaths::new(base);
    paths.ensure()?;
    // Before the log: a second server must not write into the first one's.
    let owner = OwnerLock::claim(&paths.state_dir)?;
    // Left by a crash, it sends the app to whoever listens at the old address by now.
    let _ = std::fs::remove_file(&paths.runtime_state_path);
    logs::start(&paths.logs_dir).map_err(StartError::Log)?;
    Ok(Prepared {
        paths,
        owner,
        home,
        whose,
    })
}

/// Opens the database and gives it the tables this version needs.
pub(crate) async fn open_store(path: PathBuf) -> Result<(Database, Store), StartError> {
    let db = blocking(move || Database::open(path)).await?;
    db.update(TABLES).await?;
    let store = Store::open(db.clone()).await?;
    Ok((db, store))
}

/// Starts a server and returns once it answers.
///
/// # Errors
/// If the data folder is in use or damaged, or the port is taken.
pub async fn start(options: Options) -> Result<Running, StartError> {
    let began = Instant::now();
    let (options, prepared) = blocking(move || {
        let prepared = prepare(&options);
        (options, prepared)
    })
    .await;
    let Prepared {
        paths,
        owner,
        home,
        whose,
    } = prepared?;
    tracing::info!(version = VERSION, folder = %paths.base_dir.display(), "starting");
    // Asked now: once an update replaced the file, Linux names a deleted one.
    let program = std::env::current_exe().ok();
    let launch = program.clone().map(|program| Launch {
        program,
        base_dir: paths.base_dir.clone(),
        port: options.port,
    });
    let launch = launch.filter(|_| options.socket.is_none());

    let replay = whose == Accounts::Replay;
    // Only the service would start it again.
    let own = program
        .clone()
        .filter(|_| options.is_service && launch.is_some());
    let open_files = blocking({
        let (data, whose) = (paths.clone(), whose.clone());
        let paths = paths.clone();
        move || {
            let secrets = SecretStore::open(&paths.secrets_dir)?;
            let stored = Stored::open(&secrets)?;
            let settings = Arc::new(Settings::new(paths.settings_path, secrets));
            if replay && let Err(error) = replay::offer(&settings) {
                tracing::error!(error, "the replay agent is not offered");
            }
            let keybindings = Arc::new(Keybindings::new(paths.keybindings_path));
            if let Err(error) = keybindings.sync_defaults() {
                tracing::warn!(%error, "could not bring the shortcuts up to date");
            }
            let providers =
                providers::open(&data, &home, &settings, &whose).map_err(StartError::Program)?;
            let installed = own.as_deref().and_then(Installed::of);
            let mut environment =
                Environment::open(&paths.environment_id_path, home, Arc::clone(&settings))
                    .map_err(StartError::Identity)?;
            environment.updates_itself = installed.is_some();
            let files = (settings, keybindings, environment, stored, providers);
            Ok::<_, StartError>((files, installed))
        }
    });
    let ((db, store), (files, installed)) =
        tokio::try_join!(open_store(paths.db_path.clone()), open_files)?;
    let (settings, keybindings, environment, stored, providers) = files;

    let records = Records {
        store,
        settings: Arc::new(CurrentSettings(Arc::clone(&settings))),
        worktrees_dir: paths.worktrees_dir.clone(),
        home: environment.home.clone(),
    };
    let disk = Disk::new(
        &Folders {
            base_dir: paths.base_dir.clone(),
            state_dir: paths.state_dir.clone(),
            secrets_dir: paths.secrets_dir.clone(),
            worktrees_dir: paths.worktrees_dir.clone(),
        },
        &records,
    );
    // Tests must not depend on whether somebody locked the computer they run on.
    let background = Arc::new(if whose == Accounts::Real {
        Background::new(vanish_machine::power_state)
    } else {
        Background::default()
    });
    // Before recovery: agents a killed server left behind end here.
    #[cfg(target_os = "linux")]
    let scopes = vanish_terminal::process::AgentScopes::start(&paths.state_dir).await;
    let resources = HostResources::for_agents(
        [paths.base_dir.clone(), paths.worktrees_dir.clone()],
        #[cfg(target_os = "linux")]
        scopes.agent_slice(),
        #[cfg(not(target_os = "linux"))]
        None,
        #[cfg(target_os = "linux")]
        {
            let scopes = Arc::clone(&scopes);
            move || agent_groups(&scopes)
        },
        #[cfg(not(target_os = "linux"))]
        || None,
    );
    resources.protect(records.settings.settings().protect_this_pc);
    let cli = |name: &str| GhProgram {
        program: match &whose {
            Accounts::Fakes(folder) => folder.join(name),
            Accounts::Real => PathBuf::from(name),
            Accounts::Replay => PathBuf::new(),
        },
        env: Vec::new(),
    };
    let gitea = if replay {
        Gitea::default()
    } else {
        Gitea::new(cli("gt"))
    };
    let services = SourceProviders::new(GitHub::new(cli("gh")), gitea.clone());
    let source = Source::new(
        services.clone(),
        &disk,
        &records,
        Arc::clone(&background),
        resources.clone(),
        &paths.state_dir,
        &paths.secrets_dir,
    );
    let texts = Arc::new(Texts::new(
        providers.clone(),
        Arc::clone(&settings),
        disk.git.clone(),
        services.clone(),
        &paths,
    ));
    let identities = Arc::new(RepositoryIdentities::new(Arc::clone(&disk.runner)));
    let repositories = Arc::new(Repositories::new(identities, gitea));
    let core = Core::new(
        &records,
        &disk,
        Arc::clone(&repositories),
        services,
        source.control.clone(),
        Arc::new(providers.clone()),
        background.at_computer(),
    );
    let threads = Threads::new(
        core.env.clone(),
        Arc::clone(&core.dispatcher) as _,
        Arc::clone(&core.sessions) as _,
        Arc::new(ChatHost {
            restorer: Arc::clone(&disk.restorer),
        }),
    );
    let mcp_secrets = stored.store.clone();
    let secrets = Arc::new(SecretRequests::new(
        stored.store,
        paths.secrets_dir.clone(),
        &stored.request_salt,
        records.clone(),
        Arc::clone(&core.dispatcher) as _,
    ));
    let host = Arc::new(WorkflowHost {
        records: records.clone(),
        source: Arc::clone(&source.host),
        pulls: core.pulls.clone(),
        secrets: Arc::clone(&secrets),
        threads: threads.clone(),
        environment_id: environment.id.clone(),
        launches: OnceLock::new(),
        directory: OnceLock::new(),
    });
    let wake = Arc::new(Notify::new());
    let (scheduled, workflows) = tokio::try_join!(
        async {
            ScheduledTasks::open(
                db.clone(),
                Arc::clone(&host) as _,
                Arc::new(SystemClock),
                Arc::clone(&wake),
            )
            .await
            .map_err(StartError::Tasks)
        },
        async {
            Workflows::open(
                db.clone(),
                Arc::clone(&host) as _,
                Arc::new(SystemClock),
                Arc::clone(&wake),
                workflow::Config {
                    directory: paths.workflows_dir.clone(),
                },
            )
            .await
            .map_err(StartError::Workflows)
        },
    )?;
    let clones = CloneTracker::new(source.control.clone());
    let assets = Assets::new(
        vanish_assets::Config {
            home: records.home_text(),
            state_dir: disk.server_paths.state_dir.clone(),
            secrets_dir: disk.server_paths.secrets_dir.clone(),
            attachments_dir: vanish_workspace::paths::text(&paths.attachments_dir),
        },
        &stored.assets_key,
        Arc::new(AssetHost {
            records: records.clone(),
            clones: clones.clone(),
        }),
    )
    .map_err(StartError::Attachments)?;
    let machine = Machine {
        editors: Editors::new(),
        config_probes: Default::default(),
        resources,
        processes: Processes::new(),
        local_servers: LocalServers::new({
            let (background, settings) = (Arc::clone(&background), Arc::clone(&records.settings));
            move || background.somebody_looks(&settings.settings())
        }),
    };
    core.sessions.use_machine(Arc::new(Computer {
        servers: machine.local_servers.clone(),
        #[cfg(target_os = "linux")]
        scopes: Arc::clone(&scopes),
    }));
    #[cfg(target_os = "linux")]
    machine.local_servers.use_agent_scopes(Arc::clone(&scopes));
    machine
        .local_servers
        .use_command_stops(Arc::new(Stops(providers.clone())));
    let preparing = Preparing::default();
    let mut terminals = vanish_terminal::Options::new(&paths.terminal_logs_dir);
    terminals.version = VERSION.to_owned();
    terminals.host = Arc::new(TerminalHost {
        records: records.clone(),
        leases: disk.leases.clone(),
        restorer: Arc::clone(&disk.restorer),
        preparing: preparing.clone(),
        local_servers: machine.local_servers.clone(),
    });
    #[cfg(target_os = "linux")]
    {
        terminals.agent_scopes = Some(Arc::clone(&scopes));
        let script = program.as_deref().map_or(Ok(None), |program| {
            commands::browser_script(program, &paths.base_dir, &paths.state_dir)
        });
        terminals.browser_command = script.unwrap_or_else(|error| {
            tracing::warn!(%error, "pages that agents open do not go to Vanish's browser");
            None
        });
    }
    let terminals = TerminalManager::start(terminals).map_err(StartError::Terminals)?;
    let mut usage = vanish_usage::Config::new(
        paths.state_dir.clone(),
        paths.base_dir.clone(),
        environment.home.clone(),
        environment.hostname.clone(),
    );
    usage.env = providers::environment(&whose, usage.env);
    if whose.fakes().is_some() {
        usage.rate_sources.clear();
    }
    let usage = Usage::new(
        usage,
        Arc::new(UsageHost {
            records: records.clone(),
            runtime: tokio::runtime::Handle::current(),
        }),
    );
    let preview = crate::preview::start(
        &paths,
        #[cfg(target_os = "linux")]
        &scopes,
    );
    let devices = crate::device::start(&paths, &settings);
    let stop = CancellationToken::new();
    let setup_scripts = SetupScripts::new(terminals.clone(), stop.clone());
    let core_host = Arc::new(CoreHost {
        moves: OnceLock::new(),
        resources: machine.resources.clone(),
        records: records.clone(),
        leases: disk.leases.clone(),
        restorer: Arc::clone(&disk.restorer),
        task_folders: Arc::clone(&disk.task_folders),
        runner: Arc::clone(&disk.runner),
        source: Arc::clone(&source.host),
        broadcaster: source.broadcaster.clone(),
        texts: Arc::clone(&texts),
        assets: assets.clone(),
        terminals: terminals.clone(),
        preview: preview.clone(),
        devices: devices.clone(),
        scheduled: scheduled.clone(),
        preparing,
        setup_scripts: setup_scripts.clone(),
        providers: providers.clone(),
        stop: stop.clone(),
    });
    let policy = Arc::new(Policy {
        folders: core_host.folders(),
        runtime: tokio::runtime::Handle::current(),
        modes: Arc::new({
            let providers = providers.clone();
            move |id| providers.runtime_modes(id)
        }),
    });
    let effects = core.effects(&disk, core_host.clone(), policy);
    // Before the cleanup, which spares worktrees whose settle script still waits.
    let settling = Settling::open(
        core.env.clone(),
        Arc::clone(&core.dispatcher) as _,
        core.pulls.clone(),
        Arc::new(SettleHost {
            records: records.clone(),
            terminals: terminals.clone(),
            scripts: setup_scripts.clone(),
            stop: stop.clone(),
        }),
    )
    .await?;
    let cleanup = StorageCleanup::new(
        Arc::new(CleanupHost {
            records: records.clone(),
            sessions: Arc::clone(&core.sessions),
            source: Arc::clone(&source.host),
            pulls: core.pulls.clone(),
            terminals: terminals.clone(),
            scheduled: scheduled.clone(),
            settling: settling.clone(),
            leases: disk.leases.clone(),
        }),
        disk.git.clone(),
        paths.clone(),
        Arc::clone(&settings),
        environment.home.clone(),
        ForeignFolders::detect(&environment.home, &environment_variable),
    );
    let setups = WorktreeSetups::default();
    let projects = Projects::new(vanish_projects::Deps {
        store: records.store.clone(),
        commands: Arc::clone(&core.dispatcher) as _,
        settings: Arc::new(Overrides(Arc::clone(&settings))),
        host: Arc::new(ProjectsHost {
            repositories: Arc::clone(&repositories),
            favicons: Arc::clone(assets.favicons()),
            setups: setups.clone(),
            scheduled: scheduled.clone(),
            source: Arc::clone(&source.host),
        }),
        git: disk.git.clone(),
        home: records.home_text(),
    });
    let workspaces = Workspaces::new(
        projects.clone(),
        Arc::clone(&disk.runner),
        vanish_workspace::paths::text(&paths.base_dir),
        tokio::runtime::Handle::current(),
    );
    let launch_host: Arc<dyn LaunchHost> = Arc::new(ChatStarts {
        resources: machine.resources.clone(),
        records: records.clone(),
        driver: disk.driver.clone(),
        task_folders: Arc::clone(&disk.task_folders),
        clones: clones.clone(),
        managed: Arc::clone(workspaces.folders()),
        texts: Arc::clone(&texts),
        setup_scripts,
        terminals: terminals.clone(),
        providers: providers.clone(),
        stop: stop.clone(),
    });
    let launches = Launches::new(
        Dispatcher::clone(&core.dispatcher),
        Arc::clone(&launch_host),
        setups.clone(),
    );
    // The projects behind a launch ask the schedules, which ask this host.
    let _ = host.launches.set(launches.clone());
    let environment = Arc::new(environment);
    let peers = Peers::new(vanish_peers::Parts {
        here: environment.id.clone(),
        db: db.clone(),
        threads: threads.clone(),
        assets: assets.clone(),
        host: Arc::new(PeerHost {
            resources: machine.resources.clone(),
            source: Arc::clone(&source.host),
            sessions: Arc::clone(&core.sessions),
            environment: Arc::clone(&environment),
            records: records.clone(),
            git: disk.git.clone(),
            moves_dir: paths.state_dir.join("moves"),
            providers: providers.clone(),
            repositories: Arc::clone(&repositories),
            task_folders: Arc::clone(&disk.task_folders),
            workspaces: workspaces.clone(),
            launch: Arc::clone(&launch_host),
        }),
        neighbours: neighbours(&whose),
    });
    let _ = core_host.moves.set(peers.moves.clone());
    let _ = host.directory.set(peers.directory.clone());
    let server = Arc::new(Server {
        cleanup,
        settling,
        database: DatabaseCare::new(records.clone()),
        stopping: Stopping {
            env: core.env.clone(),
            sessions: Arc::clone(&core.sessions),
            commands: Arc::clone(&core.dispatcher) as _,
        },
        providers,
        threads,
        preview,
        devices,
        files_origin: tokio::sync::OnceCell::new(),
        on_tailnet: OnceLock::new(),
        tools: Arc::default(),
        mcp: OnceLock::new(),
        projects,
        workspaces,
        intake: Intake {
            records: records.clone(),
            dispatcher: Dispatcher::clone(&core.dispatcher),
            assets: assets.clone(),
            launches,
        },
        diffs: Diffs {
            store: records.store.clone(),
            checkpoints: Checkpoints::new(disk.git.clone()),
        },
        paths,
        environment,
        peers,
        steps: host,
        settings,
        keybindings,
        db,
        records,
        disk,
        background,
        source: Arc::new(source),
        texts,
        terminals,
        #[cfg(target_os = "linux")]
        scopes,
        clones,
        usage,
        core,
        assets,
        launch_host,
        repositories,
        machine: Arc::new(machine),
        secrets,
        asked_to_end: Notify::new(),
        ends_at_rest: AtomicBool::new(false),
        wrong_tokens: WrongTokens::default(),
        ports: Ports::default(),
        scheduled,
        workflows,
        orca: tokio::sync::Mutex::default(),
        whose,
        tasks: TaskTracker::new(),
        stop,
        effects,
        setups,
        connections: AtomicU64::new(1),
        connected: AtomicU32::new(0),
        is_service: AtomicBool::new(options.is_service),
        installed,
        next: std::sync::Mutex::default(),
        launch,
    });
    watch_files(&server);
    // Before anybody can ask for a turn, or it would end what they just started.
    let recovered = recovery::at_start(&server.core.env).await?;
    if recovered.threads > 0 {
        tracing::info!(?recovered, "took up what the last run left");
    }
    server.core.remember_limits().await?;
    let accounts = start_core(&server, replay);
    server.keep("scheduled tasks and workflows", move |server| {
        let wake = Arc::clone(&wake);
        async move {
            let (tasks, workflows) = (server.scheduled.clone(), server.workflows.clone());
            vanish_workflows::run_timer(tasks, workflows, Arc::new(SystemClock), wake).await;
            Ok(())
        }
    });
    server.keep("chats and tasks on other computers", |server| async move {
        server.peers.run().await;
        Ok(())
    });
    server.keep("the repositories of projects", |server| async move {
        let (records, streams) = (server.records.clone(), Arc::clone(&server.core.streams));
        server
            .repositories
            .run(records, streams, server.projects.clone())
            .await;
        Ok(())
    });
    server.keep("keeping the computer awake", |server| async move {
        let checks = server.core.pulls.checks_running();
        let (records, settings) = (server.records.clone(), Arc::clone(&server.settings));
        let working = server.background.working.clone();
        awake::run(
            records,
            settings,
            checks,
            working,
            server.whose == Accounts::Real,
        )
        .await;
        Ok(())
    });
    server.keep("work by the clock", |server| async move {
        let updates = (server.whose == Accounts::Real).then(|| {
            AutoUpdates::new(
                server.providers.clone(),
                server
                    .paths
                    .state_dir
                    .join("providers/waiting-updates.json"),
                Arc::new(NobodyWorks(server.records.clone())),
            )
        });
        let upkeep = Upkeep::new(
            server.machine.resources.clone(),
            server.records.clone(),
            Arc::clone(&server.background),
            Arc::clone(&server.source),
            server.providers.clone(),
            updates,
        );
        let background = Arc::clone(&server.background);
        clock::run(Arc::new(upkeep), background, server.settings.subscribe()).await;
        Ok(())
    });
    server.keep("the clean-up of secrets", |server| async move {
        server.secrets.sweep().await;
        Ok(())
    });
    server.keep("the clean-up of worktrees", |server| async move {
        server.cleanup.run().await;
        Ok(())
    });
    server.keep("the folders of deleted chats", |server| async move {
        follow_deletions(server).await;
        Ok(())
    });
    server.spawn(crate::device::follow_settings(
        server.devices.clone(),
        Arc::clone(&server.settings),
    ));
    server.spawn({
        let preview = server.preview.clone();
        async move {
            if let Err(error) = preview.clean().await {
                tracing::warn!(%error, "what a browser left could not be removed");
            }
        }
    });
    server.keep("the care of the database", |server| async move {
        server.database.run(server.stop.clone()).await;
        Ok(())
    });

    let app = Arc::new(Door(Arc::clone(&server)));
    let (door, address, state) = match &options.socket {
        #[cfg(unix)]
        Some(path) => {
            let door = vanish_http::Server::bind_socket(app, path, Limits::default())?;
            // For the commands. Port 0 is one that nobody else can take for a server to join.
            let address = std::path::absolute(path)
                .unwrap_or_else(|_| path.clone())
                .display()
                .to_string();
            let state = RuntimeState {
                origin: address.clone(),
                ..RuntimeState::current(0, Some(VERSION))
            };
            (door, address, state)
        }
        #[cfg(not(unix))]
        Some(_) => return Err(StartError::Tailscale("no socket files here".to_owned())),
        None => {
            let tailscale = vanish_http::Cli::new()
                .map_err(|error| StartError::Tailscale(error.to_string()))?;
            let door = vanish_http::Server::bind(
                app,
                ServerOptions {
                    port: options.port,
                    tailscale: Arc::new(tailscale),
                    limits: Limits::default(),
                },
            )?;
            let state = RuntimeState::current(door.port(), Some(VERSION));
            let address = state.origin.clone();
            // Nobody could ask for it before.
            let _ = server.files_origin.set(address.clone());
            let _ = server.on_tailnet.set(door.on_tailnet());
            (door, address, state)
        }
    };

    let descriptor = server.environment.descriptor();
    // Agents have no address to reach a socket file at: they start a program that passes on.
    let bridge = options.socket.as_ref().map(|socket| {
        std::env::current_exe().map(|program| Bridge {
            program: program.to_string_lossy().into_owned(),
            socket: socket.to_string_lossy().into_owned(),
        })
    });
    let mcp = match bridge.transpose() {
        Ok(bridge) => agents_tools(&server, &descriptor, &address, bridge, mcp_secrets),
        Err(error) => Err(error.to_string()),
    };
    let mcp = mcp
        .inspect_err(|error| tracing::error!(error, "agents get no tools of Vanish"))
        .ok();
    if let Some(mcp) = &mcp {
        let _ = server.mcp.set(Arc::clone(mcp));
    }
    server.tools.connect(mcp);
    // Only now: a command asks for the tools as soon as it finds the address.
    let published = published(&server, &state);
    tracing::info!(%address, milliseconds = began.elapsed().as_millis(), "ready");
    Ok(Running {
        server,
        door,
        address,
        published,
        owner,
        accounts,
    })
}

/// Says where the server listens, to programs of this computer.
fn published(server: &Server, state: &RuntimeState) -> Option<Published> {
    ownership::publish(&server.paths.runtime_state_path, state)
        .inspect_err(|error| tracing::warn!(%error, "could not publish the address"))
        .ok()
}

/// Vanish's own tools, for the agents of its chats.
fn agents_tools(
    server: &Arc<Server>,
    descriptor: &Value,
    address: &str,
    bridge: Option<Bridge>,
    secrets: SecretStore,
) -> Result<Arc<Mcp>, String> {
    let descriptor =
        serde_json::from_value(descriptor.clone()).map_err(|error| error.to_string())?;
    let (starts, events) = mpsc::unbounded_channel();
    let reports = starts.clone();
    server
        .tools
        .report_to(Box::new(move |thread, instance, name, failure| {
            let _ = reports.send(mcp_starts::Event::Start {
                thread: thread.clone(),
                instance: instance.clone(),
                name: name.to_owned(),
                failure,
            });
        }));
    let follower = Arc::clone(server);
    server.spawn(async move { mcp_starts::follow(&follower, events).await });
    let mcp = Mcp::new(Services {
        threads: server.threads.clone(),
        launches: server.intake.launches.clone(),
        tasks: server.scheduled.clone(),
        workflows: server.workflows.clone(),
        projects: server.projects.clone(),
        workspaces: server.workspaces.clone(),
        assets: server.assets.clone(),
        settings: Arc::clone(&server.settings),
        secrets,
        sessions: Arc::clone(&server.core.sessions),
        source: server.source.control.clone(),
        clones: server.clones.clone(),
        host: Arc::new(ToolHost {
            environment: Arc::clone(&server.environment),
            sessions: Arc::clone(&server.core.sessions),
            providers: server.providers.clone(),
            launch: Arc::clone(&server.launch_host),
            source: Arc::clone(&server.source),
            pulls: server.core.pulls.clone(),
            machine: Arc::clone(&server.machine),
            secrets: Arc::clone(&server.secrets),
            preview: server.preview.clone(),
            devices: server.devices.clone(),
            starts,
            descriptor,
            origin: bridge.is_none().then(|| address.to_owned()),
            bridge,
            runtime: tokio::runtime::Handle::current(),
            others: OtherComputers {
                directory: server.peers.directory.clone(),
                moves: server.peers.moves.clone(),
                work: server.peers.work.clone(),
            },
        }),
    });
    mcp.map(Arc::new).map_err(|error| error.to_string())
}

/// What follows from commands, once recovery has run.
fn start_core(server: &Arc<Server>, is_replay: bool) -> [JoinHandle<()>; 2] {
    let attachments_dir = server.paths.attachments_dir.clone();
    let replay = is_replay
        .then(|| replay::agent(server.core.env.clone(), attachments_dir.clone()))
        .flatten();
    // Before the effects, or a turn that waits finds no account.
    let accounts = providers::start(
        &server.providers,
        &server.settings,
        &server.core.sessions,
        server.core.env.clone(),
        providers::Chats {
            mcp: Arc::clone(&server.tools) as _,
            attachments_dir,
            settings: Arc::clone(&server.settings),
            usage: server.usage.clone(),
            replay: replay.map(|agent| Arc::new(agent) as _),
            #[cfg(target_os = "linux")]
            scopes: Arc::clone(&server.scopes),
        },
    );
    let effects = server.effects.clone();
    server.spawn(async move { effects.run().await });
    server
        .core
        .reactors
        .use_schedule(workflows::next_run(server.scheduled.clone()));
    server.keep("reactions to what agents do", |server| async move {
        server.core.reactors.run().await
    });
    server.keep("the settling of chats", |server| async move {
        server.settling.run().await
    });
    // A development server leaves the GitHub account of its user alone.
    if !is_replay {
        server.keep("the pull requests of chats", |server| async move {
            server.core.pulls.run().await
        });
    }
    server.keep("changes of the settings", |server| async move {
        follow_settings(&server).await;
        Ok(())
    });
    accounts
}

async fn follow_settings(server: &Server) {
    let mut changes = server.settings.subscribe();
    let settings = &server.records.settings;
    let apply = || {
        let current = settings.settings();
        server.machine.resources.protect(current.protect_this_pc);
        server.source.broadcaster.settings_changed();
        current.workflows_enabled
    };
    let mut enabled = apply();
    while !matches!(changes.recv().await, Err(RecvError::Closed)) {
        server.core.reactors.settings_changed();
        server.settling.settings_changed();
        let now = apply();
        if std::mem::replace(&mut enabled, now) != now {
            server.workflows.settings_changed();
        }
    }
}

/// Settings and shortcuts may be edited by hand while the server runs.
fn watch_files(server: &Arc<Server>) {
    match server.settings.watch() {
        Ok(watching) => server.spawn(async move {
            let _ = watching.await;
        }),
        Err(error) => tracing::warn!(%error, "changes to settings.json need a restart"),
    }
    match server.keybindings.watch() {
        Ok(watching) => server.spawn(async move {
            let _ = watching.await;
        }),
        Err(error) => tracing::warn!(%error, "changes to keybindings.json need a restart"),
    }
    match server.workflows.watch_files() {
        Ok(watching) => server.spawn(async move {
            let _watching = watching;
            std::future::pending::<()>().await;
        }),
        Err(error) => tracing::warn!(%error, "changes to workflow files need a restart"),
    }
}

impl Running {
    /// Where clients connect to: an address, or the path of the socket.
    #[must_use]
    pub fn address(&self) -> &str {
        &self.address
    }

    /// The port on 127.0.0.1; 0 on a socket.
    #[must_use]
    pub fn port(&self) -> u16 {
        self.door.port()
    }

    /// Resolves when the app on this PC asked the server to end.
    pub async fn asked_to_end(&self) {
        self.server.asked_to_end.notified().await;
    }

    /// The version that takes over once this server has ended.
    pub(crate) fn next(&self) -> Option<Next> {
        let next = self.server.next.lock();
        next.unwrap_or_else(PoisonError::into_inner).take()
    }

    /// Ends the server: first nobody can ask for anything new, then what runs is ended and saved,
    /// then the database is closed.
    pub async fn shutdown(self) {
        let began = Instant::now();
        let Self {
            server,
            door,
            published,
            owner,
            accounts,
            ..
        } = self;
        // Clients must not find an address that is about to go away.
        drop(published);
        door.shutdown().await;
        // Before chats end, so no step takes its chat's end for a failure.
        server.workflows.close().await;
        server.cleanup.stop();
        if tokio::time::timeout(TASKS_END_WITHIN, server.peers.stop())
            .await
            .is_err()
        {
            tracing::warn!("a chat that moves is taken up again at the next start");
        }
        server.stop.cancel();
        accounts.iter().for_each(JoinHandle::abort);
        server.tasks.close();
        if tokio::time::timeout(TASKS_END_WITHIN, server.tasks.wait())
            .await
            .is_err()
        {
            tracing::warn!(
                left = server.tasks.len(),
                "background work did not end in time"
            );
        }
        // No effect runs any more, and the sessions still live.
        if let Err(error) = recovery::prepare_for_shutdown(&server.core.env).await {
            tracing::error!(%error, "running turns will not go on after the restart");
        }
        let sessions = &server.core.sessions;
        if tokio::time::timeout(SESSIONS_END_WITHIN, sessions.shutdown())
            .await
            .is_err()
        {
            tracing::warn!("some agents did not end in time");
        }
        if let Err(error) = recovery::after_shutdown(&server.core.env).await {
            tracing::error!(%error, "could not record the end of running turns");
        }
        server.source.shutdown();
        tokio::join!(server.terminals.shutdown(), server.preview.close());
        #[cfg(target_os = "linux")]
        server.scopes.shutdown().await;
        if let Err(error) = server.db.close().await {
            tracing::error!(%error, "could not close the database");
        }
        // The next server may start only now.
        drop(owner);
        tracing::info!(milliseconds = began.elapsed().as_millis(), "stopped");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What files of released versions hold: owner, step and hash of its text. A line never changes;
    /// the steps of a new version are added once it is out.
    const RELEASED: &[(&str, i64, i64)] = &[
        // 0.1.0
        ("core", 0, -7_213_393_712_365_772_297),
        ("peers", 0, 6_008_836_387_080_097_051),
        ("scheduled-tasks", 0, 3_362_809_785_974_843_294),
        ("server", 0, -2_551_804_498_855_529_181),
        ("workflows", 0, 2_004_628_727_193_811_542),
    ];

    #[tokio::test]
    async fn the_tables_of_released_versions_never_change() {
        let folder = tempfile::tempdir().unwrap();
        let db = Database::open(folder.path().join("state.sqlite")).unwrap();
        db.update(TABLES).await.unwrap();
        let steps: Vec<(String, i64, i64)> = db
            .read(|connection| {
                let mut statement = connection
                    .prepare("SELECT owner, step, hash FROM schema_steps ORDER BY owner, step")?;
                let rows =
                    statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
                Ok::<_, vanish_db::Error>(rows.collect::<Result<_, _>>()?)
            })
            .await
            .unwrap();
        for (owner, step, hash) in RELEASED {
            let released = (owner.to_string(), *step, *hash);
            assert!(
                steps.contains(&released),
                "{released:?} is not in {steps:?}"
            );
        }
    }
}
