//! The real services over one database in a temporary folder, behind the real door of the server.
//! No provider runs: its accounts are doubles that only say what they can do.
#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

pub mod client;
pub mod doubles;
pub mod upstream;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use serde_json::Value;
use tokio::runtime::Handle;
use tokio::sync::Notify;
use vanish_assets::Assets;
use vanish_contracts::{ProviderInstanceId, ThreadId};
use vanish_core::Env;
use vanish_core::dispatch::Dispatcher;
use vanish_core::dispatch::launch::Launches;
use vanish_core::ids::RandomIds;
use vanish_core::model::{DomainEvent, ProjectRecord, Records, Write};
use vanish_core::sessions::Sessions;
use vanish_core::store::Store;
use vanish_core::streams::Live;
use vanish_core::testing::{StepClock, decode, renamed, time};
use vanish_core::threads::Threads;
use vanish_db::Database;
use vanish_git::{DriverPaths, Git, GitDriver, GitOptions};
use vanish_github::clone::CloneTracker;
use vanish_github::source::SourceControl;
use vanish_github::{GhProgram, GitHub};
use vanish_http::secrets::SecretStore;
use vanish_mcp::token::{Origin, Tokens};
use vanish_mcp::{Mcp, Services};
use vanish_projects::{Projects, Workspaces};
use vanish_settings::settings::Settings;
use vanish_setup::WorktreeSetups;
use vanish_workflows::tasks::ScheduledTasks;
use vanish_workflows::workflow::{self, Workflows};

use client::Client;
use doubles::{Account, Door, Double, NoTailscale, Now, Overrides, ServerSettings};

/// `ask` waits for one text and gives it back.
const WORKFLOW: &str = "steps:\n  - { id: go, wait: {}, returns: { type: string } }\n\
    result: ${{ steps.go.output }}\n";

pub struct World {
    pub root: PathBuf,
    pub repo: PathBuf,
    pub env: Env,
    pub clock: Arc<StepClock>,
    pub mcp: Arc<Mcp>,
    pub threads: Threads,
    pub settings: Arc<Settings>,
    pub double: Arc<Double>,
    pub client: Client,
    pub url: String,
    door: vanish_http::Server,
    _folder: tempfile::TempDir,
}

fn git(repo: &Path, args: &[&str]) {
    let done = Command::new("git")
        .args([
            "-c",
            "user.name=R",
            "-c",
            "user.email=r@example.com",
            "-c",
            "core.autocrlf=false",
        ])
        .args(args)
        .current_dir(repo)
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
        .status()
        .expect("git runs");
    assert!(done.success(), "git {args:?}");
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

impl World {
    /// A server whose clock starts where the recordings do. Its tokens' namespace is the
    /// recordings', so that the ids made from it are theirs.
    pub async fn new(settings: &Value) -> Self {
        let folder = tempfile::Builder::new()
            .prefix("vanish-mcp-")
            .tempdir()
            .unwrap();
        // The short name Windows may give for the folder is not what Git answers.
        let root = std::fs::canonicalize(folder.path()).unwrap();
        let root = PathBuf::from(text(&root).trim_start_matches(r"\\?\"));
        let (repo, state) = (root.join("repo"), root.join("state"));
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(state.join("attachments")).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("a.txt"), "a\n").unwrap();
        std::fs::create_dir_all(state.join("workflows")).unwrap();
        std::fs::write(state.join("workflows/ask.yaml"), WORKFLOW).unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-qm", "first"]);
        git(&repo, &["branch", "feature"]);

        let db = Database::open(state.join("core.sqlite")).unwrap();
        let store = Store::open(db.clone()).await.unwrap();
        std::fs::write(state.join("settings.json"), settings.to_string()).unwrap();
        let secrets = SecretStore::open(state.join("secrets")).unwrap();
        let settings = Arc::new(Settings::new(state.join("settings.json"), secrets.clone()));
        let start = time(&"2026-01-02T00:00:00.000Z".into()).unwrap();
        let clock = Arc::new(StepClock::new(start));
        let env = Env {
            store: store.clone(),
            ids: Arc::new(RandomIds::new(clock.clone())),
            clock: clock.clone(),
            settings: Arc::new(ServerSettings(settings.clone())),
        };
        let sessions = Sessions::new(
            env.clone(),
            Arc::new(Live::default()),
            vec![Arc::new(Account::codex()), Arc::new(Account::claude())],
        );
        let dispatcher = Dispatcher::new(env.clone(), sessions.clone());

        let runner = Git::new(GitOptions {
            ceiling_directory: Some(root.clone()),
            env: Vec::new(),
        });
        let driver = GitDriver::new(
            runner.clone(),
            DriverPaths {
                worktrees_dir: state.join("worktrees"),
                home_dir: root.clone(),
            },
        );
        let double = Arc::new(Double::new(store.clone(), driver.clone(), &root));
        let threads = Threads::new(
            env.clone(),
            Arc::new(dispatcher.clone()),
            sessions.clone(),
            double.clone(),
        );
        // No program of this name exists, so nothing here can reach GitHub.
        let github = GitHub::new(GhProgram {
            program: root.join("no-gh"),
            env: Vec::new(),
        });
        let source = SourceControl::new(github.clone(), runner.clone(), driver);
        let wake = Arc::new(Notify::new());
        let now = Arc::new(Now(clock.clone()));
        let tasks = ScheduledTasks::open(db.clone(), double.clone(), now.clone(), wake.clone());
        let workflows = Workflows::open(
            db,
            double.clone(),
            now,
            wake,
            workflow::Config {
                directory: state.join("workflows"),
                github,
            },
        );
        let projects = Projects::new(vanish_projects::Deps {
            store: store.clone(),
            commands: Arc::new(dispatcher.clone()),
            settings: Arc::new(Overrides(settings.clone())),
            host: double.clone(),
            git: runner,
            home: text(&root),
        });
        let services = Services {
            threads: threads.clone(),
            launches: Launches::new(dispatcher, double.clone(), WorktreeSetups::default()),
            tasks: tasks.await.unwrap(),
            workflows: workflows.await.unwrap(),
            projects: projects.clone(),
            workspaces: Workspaces::new(projects, double.clone(), text(&state), Handle::current()),
            assets: Assets::new(
                vanish_assets::Config {
                    home: text(&root),
                    state_dir: text(&state),
                    secrets_dir: text(&state.join("secrets")),
                    attachments_dir: text(&state.join("attachments")),
                },
                &[7; 32],
                double.clone(),
            )
            .unwrap(),
            settings: settings.clone(),
            secrets,
            sessions,
            clones: CloneTracker::new(source.clone()),
            source,
            host: double.clone(),
        };
        let mcp = Arc::new(Mcp::with_tokens(services, Tokens::fixed("session")).unwrap());
        let door = vanish_http::Server::bind(
            Arc::new(Door(mcp.clone())),
            vanish_http::ServerOptions {
                port: 0,
                tailscale: Arc::new(NoTailscale::default()),
                limits: vanish_http::Limits::default(),
            },
        )
        .unwrap();
        double.listens(door.port());
        Self {
            url: format!("http://127.0.0.1:{}/mcp", door.port()),
            client: Client::new(door.port()),
            root,
            repo,
            env,
            clock,
            mcp,
            threads,
            settings,
            double,
            door,
            _folder: folder,
        }
    }

    pub async fn stop(self) {
        self.door.shutdown().await;
    }

    pub async fn load(&self, records: Records) {
        self.env
            .store
            .transact(move |tx| tx.load(&records))
            .await
            .unwrap();
    }

    /// A project as its `project.created` event made it.
    pub async fn project(&self, payload: &Value) {
        let nothing: ProjectRecord = decode(
            &serde_json::json!({
                "projectId": payload["projectId"],
                "title": payload["title"],
                "hasCustomTitle": payload["hasCustomTitle"].as_bool().unwrap_or(false),
                "workspaceRoot": payload["workspaceRoot"],
                "defaultModelSelection": payload["defaultModelSelection"],
                "defaultThreadEnvMode": null,
                "autoPull": false,
                "faviconPath": null,
                "projectIcon": null,
                "scripts": payload["scripts"],
                "trackedFolders": [],
                "pinnedAt": null,
                "archivedAt": null,
                "createdAt": payload["createdAt"],
                "updatedAt": payload["updatedAt"],
                "deletedAt": null,
            }),
            "project",
        )
        .unwrap();
        self.load(Records {
            projects: vec![nothing],
            ..Records::default()
        })
        .await;
    }

    pub async fn seed(&self, events: &Value) {
        let events: Vec<DomainEvent> = decode(events, "events").unwrap();
        let written = self.env.store.transact(move |tx| {
            tx.write(Write {
                events,
                ..Write::default()
            })?;
            Ok(())
        });
        written.await.unwrap();
    }

    pub fn token(&self, thread: &str, instance: &str) -> String {
        self.mcp.tokens().issue(&Origin {
            thread_id: ThreadId::new(thread).unwrap(),
            instance_id: ProviderInstanceId::new(instance).unwrap(),
        })
    }

    /// Every command that was accepted, in order, by id, with its type.
    pub async fn commands(&self) -> Vec<(String, String)> {
        let read = self.env.store.read(|conn| {
            let mut statement = conn.prepare(
                "SELECT command_id, type FROM receipts WHERE status = 'accepted'
                 ORDER BY accepted_at, result_seq",
            )?;
            let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        });
        read.await.unwrap()
    }
}

/// A recording, with the names of today.
pub fn recorded(scenario: &str) -> Vec<Value> {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/calls");
    let text = std::fs::read_to_string(file.join(format!("{scenario}.jsonl"))).unwrap();
    let read = |line: &str| {
        let line = renamed(line).replace("t3-thread://", "vanish-thread://");
        serde_json::from_str(&line.replace("x-x-vanish", "x-vanish")).unwrap()
    };
    text.lines().map(read).collect()
}

pub fn each_text(value: &mut Value, change: &impl Fn(&str) -> String) {
    match value {
        Value::String(text) => *text = change(text),
        Value::Array(items) => items.iter_mut().for_each(|item| each_text(item, change)),
        Value::Object(fields) => fields
            .values_mut()
            .for_each(|field| each_text(field, change)),
        _ => {}
    }
}

/// What a recording says about its folder, as it is in this world.
pub fn placed(value: &Value, world: &World) -> Value {
    let root = world.root.to_string_lossy();
    let mut value = value.clone();
    each_text(&mut value, &|text| {
        if !text.contains("<root>") {
            return text.to_owned();
        }
        let text = if cfg!(windows) {
            text.to_owned()
        } else {
            text.replace('\\', "/")
        };
        text.replace("<root>", &root)
    });
    value
}

impl World {
    /// The chats a recording starts with.
    pub async fn of(scenario: &str, settings: &Value) -> Self {
        let world = Self::new(settings).await;
        for step in recorded(scenario) {
            let step = placed(&step, &world);
            match step["k"].as_str() {
                Some("project") => world.project(&step["event"]["payload"]).await,
                Some("seed") => world.seed(&step["events"]).await,
                Some("scenario" | "caller") => {}
                _ => break,
            }
        }
        world
    }
}
