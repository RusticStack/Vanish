//! One running server: what it is made of, the order it starts in and the order it stops in.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use http::{Request, Response};
use hyper::body::Incoming;
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use vanish_core::store::Store;
use vanish_db::{Database, LockError, OwnerLock};
use vanish_github::clone::CloneTracker;
use vanish_http::secrets::{SecretError, SecretStore};
use vanish_http::{Body, Limits, ListenError, ServerOptions};
use vanish_settings::keybindings::Keybindings;
use vanish_settings::ownership::{self, Published, RuntimeState};
use vanish_settings::paths::{self, DataFolderError, DataPaths};
use vanish_settings::settings::Settings;
use vanish_terminal::TerminalManager;
use vanish_usage::Usage;

use crate::background::Background;
use crate::disk::{Disk, Folders};
use crate::environment::Environment;
use crate::host::records::{CurrentSettings, Records};
use crate::host::source::Source;
use crate::host::task_folders;
use crate::host::terminals::TerminalHost;
use crate::host::usage::UsageHost;
use crate::lifecycle::Lifecycle;
use crate::rpc::{Connection, blocking};
use crate::{VERSION, logs};

/// How long background work may take to end.
const TASKS_END_WITHIN: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Instead of `VANISH_HOME` or `~/.vanish`.
    pub base_dir: Option<PathBuf>,
    /// 0 for any free port.
    pub port: u16,
    /// Listen on this socket file and nowhere else.
    pub socket: Option<PathBuf>,
}

impl Options {
    #[must_use]
    pub fn new(port: u16) -> Self {
        Self {
            base_dir: None,
            port,
            socket: None,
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
    pub(crate) environment: Environment,
    pub(crate) settings: Arc<Settings>,
    pub(crate) keybindings: Arc<Keybindings>,
    pub(crate) lifecycle: Lifecycle,
    pub(crate) db: Database,
    pub(crate) records: Records,
    pub(crate) disk: Disk,
    pub(crate) background: Arc<Background>,
    pub(crate) source: Source,
    pub(crate) terminals: TerminalManager,
    pub(crate) clones: CloneTracker,
    pub(crate) usage: Usage,
    /// Work that belongs to no request. It ends when `stop` says so.
    pub(crate) tasks: TaskTracker,
    pub(crate) stop: CancellationToken,
    connections: AtomicU64,
}

impl Server {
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
}

struct Door(Arc<Server>);

impl vanish_http::App for Door {
    type Rpc = Connection;

    fn environment(&self) -> Value {
        self.0.environment.descriptor()
    }

    fn rpc(&self) -> Arc<Connection> {
        let number = self.0.connections.fetch_add(1, Ordering::Relaxed);
        Arc::new(Connection {
            server: Arc::clone(&self.0),
            id: format!("connection-{number}"),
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
}

fn environment_variable(name: &str) -> Option<OsString> {
    std::env::var_os(name)
}

/// What a start needs from disks, off the async threads.
struct Prepared {
    paths: DataPaths,
    owner: OwnerLock,
    home: PathBuf,
}

fn prepare(options: &Options) -> Result<Prepared, StartError> {
    let home = std::env::home_dir()
        .filter(|home| home.is_absolute())
        .ok_or(StartError::NoHome)?;
    let base = paths::base_dir(options.base_dir.as_deref(), &home, &environment_variable)?;
    let paths = DataPaths::new(base);
    paths.ensure()?;
    // Before the log: a second server must not write into the first one's.
    let owner = OwnerLock::claim(&paths.state_dir)?;
    logs::start(&paths.logs_dir).map_err(StartError::Log)?;
    Ok(Prepared { paths, owner, home })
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
    let Prepared { paths, owner, home } = prepared?;
    tracing::info!(version = VERSION, folder = %paths.base_dir.display(), "starting");

    let db = blocking({
        let path = paths.db_path.clone();
        move || Database::open(path)
    })
    .await?;
    let store = Store::open(db.clone()).await?;
    db.migrate(task_folders::SCHEMA).await?;

    let (settings, keybindings, environment) = blocking({
        let paths = paths.clone();
        move || {
            let secrets = SecretStore::open(&paths.secrets_dir)?;
            let settings = Arc::new(Settings::new(paths.settings_path, secrets));
            let keybindings = Arc::new(Keybindings::new(paths.keybindings_path));
            if let Err(error) = keybindings.sync_defaults() {
                tracing::warn!(%error, "could not bring the shortcuts up to date");
            }
            let environment =
                Environment::open(&paths.environment_id_path, home, Arc::clone(&settings))
                    .map_err(StartError::Identity)?;
            Ok::<_, StartError>((settings, keybindings, environment))
        }
    })
    .await?;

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
    let background = Arc::new(Background::default());
    let source = Source::new(
        &disk,
        &records,
        Arc::clone(&background),
        &paths.state_dir,
        &paths.secrets_dir,
    );
    let mut terminals = vanish_terminal::Options::new(&paths.terminal_logs_dir);
    terminals.version = VERSION.to_owned();
    terminals.home = records.home_text();
    terminals.host = Arc::new(TerminalHost {
        records: records.clone(),
        leases: disk.leases.clone(),
        restorer: Arc::clone(&disk.restorer),
    });
    let terminals = TerminalManager::start(terminals).map_err(StartError::Terminals)?;
    let clones = CloneTracker::new(source.control.clone());
    let usage = Usage::new(
        vanish_usage::Config::new(
            paths.state_dir.clone(),
            paths.base_dir.clone(),
            environment.home.clone(),
            environment.hostname.clone(),
        ),
        Arc::new(UsageHost {
            records: records.clone(),
            runtime: tokio::runtime::Handle::current(),
        }),
    );
    let server = Arc::new(Server {
        paths,
        environment,
        settings,
        keybindings,
        lifecycle: Lifecycle::default(),
        db,
        records,
        disk,
        background,
        source,
        terminals,
        clones,
        usage,
        tasks: TaskTracker::new(),
        stop: CancellationToken::new(),
        connections: AtomicU64::new(1),
    });
    watch_files(&server);

    let app = Arc::new(Door(Arc::clone(&server)));
    let (door, address, published) = match &options.socket {
        #[cfg(unix)]
        Some(path) => {
            let door = vanish_http::Server::bind_socket(app, path, Limits::default())?;
            (door, path.display().to_string(), None)
        }
        #[cfg(not(unix))]
        Some(_) => return Err(StartError::Tailscale("no socket files here".to_owned())),
        None => {
            let tailscale =
                vanish_http::Cli::new().map_err(|error| StartError::Tailscale(error.to_string()))?;
            let door = vanish_http::Server::bind(
                app,
                ServerOptions {
                    port: options.port,
                    tailscale: Arc::new(tailscale),
                    limits: Limits::default(),
                },
            )?;
            let state = RuntimeState::current(None, door.port(), Some(VERSION));
            let address = state.origin.clone();
            let published = ownership::publish(&server.paths.runtime_state_path, &state)
                .inspect_err(|error| tracing::warn!(%error, "could not publish the address"))
                .ok();
            (door, address, published)
        }
    };

    let descriptor = server.environment.descriptor();
    server
        .lifecycle
        .welcome(&descriptor, &server.environment.home.to_string_lossy());
    server.lifecycle.ready(&descriptor);
    tracing::info!(%address, milliseconds = began.elapsed().as_millis(), "ready");
    Ok(Running {
        server,
        door,
        address,
        published,
        owner,
    })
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

    /// Ends the server: first nobody can ask for anything new, then what runs is ended and saved,
    /// then the database is closed.
    pub async fn shutdown(self) {
        let began = Instant::now();
        let Self {
            server,
            door,
            published,
            owner,
            ..
        } = self;
        // Clients must not find an address that is about to go away.
        drop(published);
        door.shutdown().await;
        server.stop.cancel();
        server.tasks.close();
        if tokio::time::timeout(TASKS_END_WITHIN, server.tasks.wait())
            .await
            .is_err()
        {
            tracing::warn!(left = server.tasks.len(), "background work did not end in time");
        }
        server.source.shutdown();
        server.terminals.shutdown().await;
        if let Err(error) = server.db.close().await {
            tracing::error!(%error, "could not close the database");
        }
        // The next server may start only now.
        drop(owner);
        tracing::info!(milliseconds = began.elapsed().as_millis(), "stopped");
    }
}
