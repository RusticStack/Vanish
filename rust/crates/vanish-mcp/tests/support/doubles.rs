//! What the server gives the tools, as far as a test needs it.

use std::io;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use http::{Request, Response, StatusCode};
use hyper::body::Incoming;
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::sync::watch;
use vanish_contracts as wire;
use vanish_contracts::{
    EnvironmentId, ExecutionEnvironmentDescriptor, HostPressure, HostResourcesSnapshot,
    OrchestrationV2AppThread, OrchestrationV2ProviderCapabilities, ProjectId, ProviderDriverKind,
    ProviderInstanceId, ServerProvider, TaskFolder, ThreadId, TurnItemId,
    WorktreeLayoutCommandKind as Kind,
};
use vanish_core::dispatch::launch::{
    BranchNameRequest, LaunchHost, SetupScript, SetupScriptRequest,
};
use vanish_core::model::{
    BoxFuture, Clock as _, OpenSession, Opened, ProjectRecord, ProviderAdapter, ProviderError,
    ProviderErrorKind, ProviderResult, SettingsSource,
};
use vanish_core::store::{Store, reads};
use vanish_core::testing::StepClock;
use vanish_core::threads::ThreadHost;
use vanish_git::GitDriver;
use vanish_github::pull::{Detail, PullRef, PullRequest};
use vanish_http::{Body, Run, Tailscale, empty};
use vanish_mcp::Mcp;
use vanish_mcp::elsewhere::Others;
use vanish_mcp::host::{
    Browser, BrowserAnswer, Fresh, Host, PagePicture, PageShot, PictureError, Saved, SecretError,
};
use vanish_mcp::token::Origin;
use vanish_projects::Enrichment;
use vanish_settings::settings::Settings;
use vanish_workflows::host as flows;
use vanish_workspace::lease::Leases;
use vanish_workspace::taskfolders::{
    Claimed, Failure, NewWorktree, Project, TaskFolders, TaskHost, Thread, Worktrees,
};
use vanish_workspace::types::Cancel;

pub struct ServerSettings(pub Arc<Settings>);

impl SettingsSource for ServerSettings {
    fn settings(&self) -> Arc<wire::ServerSettings> {
        self.0.get().unwrap()
    }
}

pub struct Now(pub Arc<StepClock>);

impl vanish_workflows::time::Clock for Now {
    fn now(&self) -> jiff::ZonedDateTime {
        let now = jiff::Timestamp::from_millisecond(self.0.now().epoch_millis()).unwrap();
        now.to_zoned_datetime(jiff::tz::TimeZone::UTC)
    }
}

/// An account that says what it can do and opens nothing.
pub struct Account {
    instance: ProviderInstanceId,
    driver: ProviderDriverKind,
    capabilities: OrchestrationV2ProviderCapabilities,
}

impl Account {
    fn new(name: &str, capabilities: &str) -> Self {
        let all: Value = serde_json::from_str(include_str!("capabilities.json")).unwrap();
        Self {
            instance: ProviderInstanceId::new(name).unwrap(),
            driver: ProviderDriverKind::new(name).unwrap(),
            capabilities: serde_json::from_value(all[capabilities].clone()).unwrap(),
        }
    }

    pub fn codex() -> Self {
        Self::new("codex", "codex")
    }

    pub fn claude() -> Self {
        Self::new("claudeAgent", "claude")
    }
}

impl ProviderAdapter for Account {
    fn instance_id(&self) -> &ProviderInstanceId {
        &self.instance
    }

    fn driver(&self) -> &ProviderDriverKind {
        &self.driver
    }

    fn capabilities(&self) -> OrchestrationV2ProviderCapabilities {
        self.capabilities.clone()
    }

    fn open(&self, _request: OpenSession) -> BoxFuture<'_, ProviderResult<Opened>> {
        let error =
            ProviderError::new(ProviderErrorKind::OpenSession, "no provider runs in a test");
        ready(Err(error))
    }
}

fn ready<'a, T: Send + 'a>(value: T) -> BoxFuture<'a, T> {
    Box::pin(std::future::ready(value))
}

/// The server's side of everything.
pub struct Double {
    store: Store,
    git: GitDriver,
    folders: Arc<TaskFolders>,
    port: OnceLock<u16>,
    /// What `request_secret` was answered with, by item.
    pub secrets: Mutex<Vec<(TurnItemId, String)>>,
    /// The checkouts whose state was asked for again.
    pub looked_at: Mutex<Vec<String>>,
    /// The MCP servers chats go without, as last told.
    pub failures: tokio::sync::watch::Sender<Vec<(ProviderInstanceId, wire::McpStartupFailure)>>,
    /// Whether there is a browser.
    pub browses: AtomicBool,
    /// The pages it drew.
    pub drawn: Mutex<Vec<PageShot>>,
    /// Its name among several computers.
    pub place: OnceLock<EnvironmentId>,
    pub others: OnceLock<Arc<dyn Others>>,
}

impl Double {
    pub fn new(store: Store, git: GitDriver, root: &Path) -> Self {
        let folders = TaskFolders::new(
            Arc::new(NoFolders),
            Arc::new(TaskRecords {
                store: store.clone(),
            }),
            Leases::default(),
            root.to_string_lossy().into_owned(),
        );
        Self {
            store,
            git,
            folders: Arc::new(folders),
            port: OnceLock::new(),
            secrets: Mutex::default(),
            looked_at: Mutex::default(),
            failures: watch::Sender::default(),
            browses: AtomicBool::default(),
            drawn: Mutex::default(),
            place: OnceLock::new(),
            others: OnceLock::new(),
        }
    }

    pub fn listens(&self, port: u16) {
        self.port.set(port).unwrap();
    }

    async fn project_record(&self, id: &str) -> Option<ProjectRecord> {
        let id = ProjectId::new(id).unwrap();
        let found = self
            .store
            .read(move |conn| reads::project(conn, &id))
            .await
            .unwrap();
        found.filter(|project| project.deleted_at.is_none())
    }

    async fn thread_record(&self, id: &ThreadId) -> Option<OrchestrationV2AppThread> {
        let id = id.clone();
        self.store
            .read(move |conn| reads::thread(conn, &id))
            .await
            .unwrap()
    }
}

/// The door of the server with nothing behind it but `/mcp`.
pub struct Door(pub Arc<Mcp>);

pub struct NoMethods;

impl vanish_rpc::Service for NoMethods {
    async fn call(
        self: Arc<Self>,
        _request: vanish_rpc::Request,
        _sink: vanish_rpc::Sink,
    ) -> vanish_rpc::Exit {
        vanish_rpc::Exit::void()
    }
}

impl vanish_http::App for Door {
    type Rpc = NoMethods;

    fn environment(&self) -> Value {
        json!({
            "environmentId": "environment:recorded",
            "label": "Recorded",
            "platform": { "os": "linux", "arch": "x64" },
            "serverVersion": "0.0.0",
            "capabilities": { "repositoryIdentity": false },
        })
    }

    fn rpc(&self) -> Arc<NoMethods> {
        Arc::new(NoMethods)
    }

    async fn route(&self, request: Request<Incoming>) -> Response<Body> {
        let path = request.uri().path();
        if path == "/mcp" || path.starts_with(vanish_mcp::RELAY) {
            return self.0.clone().handle(request).await;
        }
        empty(StatusCode::NOT_FOUND)
    }
}

pub struct NoTailscale(watch::Sender<()>);

impl Default for NoTailscale {
    fn default() -> Self {
        Self(watch::channel(()).0)
    }
}

impl Tailscale for NoTailscale {
    fn status(&self) -> Run<'_> {
        Box::pin(std::future::ready(Err(io::Error::other("no Tailscale"))))
    }

    fn whois(&self, _address: IpAddr) -> Run<'_> {
        Box::pin(std::future::ready(Err(io::Error::other("no Tailscale"))))
    }

    fn changes(&self) -> watch::Receiver<()> {
        self.0.subscribe()
    }
}

pub struct Overrides(pub Arc<Settings>);

impl vanish_projects::ProjectSettings for Overrides {
    fn overrides(&self, project: &ProjectId) -> Result<Option<Value>, String> {
        let settings = self.0.get().map_err(|error| error.to_string())?;
        let found = settings.project_settings_overrides.get(project);
        found
            .map(serde_json::to_value)
            .transpose()
            .map_err(|error| error.to_string())
    }

    fn change_overrides(
        &self,
        project: &ProjectId,
        change: Box<dyn FnOnce(Option<&Value>) -> Value + Send>,
    ) -> Result<(), String> {
        let changed = self.0.update_project_overrides(project.as_str(), change);
        changed.map(drop).map_err(|error| error.to_string())
    }

    fn remove_overrides(&self, project: &ProjectId) -> Result<(), String> {
        let patch = json!({ "projectSettingsOverrides": { project.as_str(): null } });
        let patch = serde_json::from_value(patch).map_err(|error| error.to_string())?;
        self.0
            .update(&patch)
            .map(drop)
            .map_err(|error| error.to_string())
    }
}

impl vanish_projects::Host for Double {
    fn enrich<'a>(&'a self, _workspace_root: &'a str) -> BoxFuture<'a, Enrichment> {
        ready((None, None))
    }

    fn forget(&self, _workspace_roots: &[&str]) {}

    fn is_managed_worktree(&self, _path: &str) -> bool {
        false
    }

    fn workspace_is_held(&self, _thread: &ThreadId) -> bool {
        false
    }

    fn move_thread_tasks<'a>(
        &'a self,
        _threads: &'a [ThreadId],
        _project: &'a ProjectId,
    ) -> BoxFuture<'a, Result<(), String>> {
        ready(Ok(()))
    }

    fn cloned<'a>(&'a self, _workspace_root: &'a str) -> BoxFuture<'a, ()> {
        ready(())
    }
}

impl vanish_workspace::git::Git for Double {
    fn run(
        &self,
        request: &vanish_workspace::git::GitRequest<'_>,
        stdout: &mut dyn FnMut(&[u8]),
    ) -> io::Result<i32> {
        let done = std::process::Command::new("git")
            .args(request.args)
            .current_dir(request.cwd)
            .output()?;
        stdout(&done.stdout);
        Ok(done.status.code().unwrap_or(-1))
    }
}

impl vanish_assets::Host for Double {
    fn workspace_root<'a>(
        &'a self,
        thread_id: &'a ThreadId,
    ) -> BoxFuture<'a, Result<Option<String>, vanish_assets::HostError>> {
        Box::pin(async move {
            let Some(thread) = self.thread_record(thread_id).await else {
                return Ok(None);
            };
            let project = self.project_record(thread.project_id.as_str()).await;
            Ok(project.map(|project| thread.worktree_path.unwrap_or(project.workspace_root)))
        })
    }

    fn project_icon<'a>(
        &'a self,
        _cwd: &'a str,
    ) -> BoxFuture<'a, Result<Option<vanish_assets::ProjectIcon>, vanish_assets::HostError>> {
        ready(Ok(None))
    }

    fn tool_output<'a>(
        &'a self,
        _thread_id: &'a ThreadId,
        _item_id: &'a TurnItemId,
    ) -> BoxFuture<'a, Result<Option<Value>, vanish_assets::HostError>> {
        ready(Ok(None))
    }
}

impl ThreadHost for Double {
    fn restore_worktree<'a>(
        &'a self,
        _thread: &'a OrchestrationV2AppThread,
    ) -> BoxFuture<'a, Result<(), String>> {
        ready(Ok(()))
    }
}

impl LaunchHost for Double {
    fn git(&self) -> GitDriver {
        self.git.clone()
    }

    fn task_folders(&self) -> Arc<TaskFolders> {
        Arc::clone(&self.folders)
    }

    fn project_blocked(&self, _project_id: &ProjectId) -> Option<String> {
        None
    }

    fn is_scratch_project<'a>(&'a self, _project_id: &'a ProjectId) -> BoxFuture<'a, bool> {
        ready(false)
    }

    fn folder_for_thread<'a>(
        &'a self,
        _project_id: &'a ProjectId,
        _thread_id: &'a ThreadId,
        _text: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, String>> {
        ready(Ok(None))
    }

    fn generate_branch_name(
        &self,
        _request: BranchNameRequest,
    ) -> BoxFuture<'_, Result<String, String>> {
        ready(Err("no model runs in a test".to_owned()))
    }

    fn start_setup_script(
        &self,
        _request: SetupScriptRequest,
    ) -> BoxFuture<'_, Result<Option<SetupScript>, String>> {
        ready(Ok(None))
    }

    fn close_terminal<'a>(
        &'a self,
        _thread_id: &'a ThreadId,
        _terminal_id: &'a str,
    ) -> BoxFuture<'a, ()> {
        ready(())
    }

    fn rescan_workspace<'a>(&'a self, _cwd: &'a str) -> BoxFuture<'a, ()> {
        ready(())
    }
}

/// No project of a test has a second repository, so no task folder is ever made.
struct NoFolders;

fn never<T>() -> Result<T, Failure> {
    Err(Failure::new("no task folders in a test"))
}

impl Worktrees for NoFolders {
    fn has_commit(&self, _: &str, _: &str) -> Result<bool, Failure> {
        never()
    }
    fn remote_exists(&self, _: &str, _: &str) -> Result<bool, Failure> {
        never()
    }
    fn remote_branch_exists(&self, _: &str, _: &str, _: &str) -> Result<bool, Failure> {
        never()
    }
    fn fetch_base_commit(
        &self,
        _: &str,
        _: &str,
        _: Option<(&str, &str)>,
    ) -> Result<Option<(String, String)>, Failure> {
        never()
    }
    fn default_branch(&self, _: &str, _: &str) -> Option<String> {
        None
    }
    fn current_branch(&self, _: &str) -> Option<String> {
        None
    }
    fn local_branches(&self, _: &str) -> Result<Vec<String>, Failure> {
        never()
    }
    fn create_worktree(
        &self,
        _: &NewWorktree<'_>,
        _: &Cancel,
        _: &mut dyn FnMut(Claimed),
    ) -> Result<(), Failure> {
        never()
    }
    fn remove_worktree(&self, _: &str, _: &str, _: bool, _: bool) -> Result<(), Failure> {
        never()
    }
    fn delete_branch(&self, _: &str, _: &str) -> Result<(), Failure> {
        never()
    }
    fn prune_worktrees(&self, _: &str) -> Result<(), Failure> {
        never()
    }
    fn rename_branch(&self, _: &str, _: &str, _: &str) -> Result<(), Failure> {
        never()
    }
    fn primary_remote(&self, _: &str) -> Option<String> {
        None
    }
    fn published_branch_ref(&self, _: &str, _: &str) -> Result<Option<String>, Failure> {
        never()
    }
    fn remote_tracking_commit(&self, _: &str, _: &str, _: &str) -> Result<String, Failure> {
        never()
    }
    fn update_submodules(&self, _: &str, _: &str) -> Result<(), Failure> {
        never()
    }
}

/// The projects as task folders see them.
struct TaskRecords {
    store: Store,
}

impl TaskRecords {
    fn all(&self) -> Result<Vec<Project>, String> {
        let read = self.store.read(reads::projects);
        let found = tokio::runtime::Handle::current()
            .block_on(read)
            .map_err(|error| error.to_string())?;
        let found = found
            .into_iter()
            .filter(|project| project.deleted_at.is_none());
        Ok(found
            .map(|project| Project {
                id: project.project_id,
                title: project.title,
                workspace_root: project.workspace_root,
                tracked_folders: project.tracked_folders,
            })
            .collect())
    }
}

impl TaskHost for TaskRecords {
    fn project(&self, id: &ProjectId) -> Result<Option<Project>, String> {
        Ok(self.all()?.into_iter().find(|project| project.id == *id))
    }
    fn projects(&self) -> Result<Vec<Project>, String> {
        self.all()
    }
    fn thread(&self, _: &ThreadId) -> Result<Option<Thread>, String> {
        Ok(None)
    }
    fn thread_worktrees(&self) -> Result<Vec<(ThreadId, String)>, String> {
        Ok(Vec::new())
    }
    fn find_task_folder(&self, _: &[String]) -> Result<Option<TaskFolder>, String> {
        Ok(None)
    }
    fn put_task_folder(&self, _: &TaskFolder, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn remove_task_folder(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn worktrees_directory(&self) -> Option<String> {
        None
    }
    fn managed_worktree_directories(&self) -> Vec<String> {
        Vec::new()
    }
    fn start_from_origin(&self, _: &ProjectId) -> Result<bool, String> {
        Ok(false)
    }
    fn approved_command_hash(&self, _: &ProjectId, _: Kind) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn layout_commands_denied(&self) -> Option<String> {
        None
    }
    fn full_access_denied(&self) -> Option<String> {
        None
    }
    fn run_layout_command(
        &self,
        _: &str,
        _: &str,
        _: &[(&'static str, String)],
        _: &Cancel,
    ) -> Result<(), String> {
        Ok(())
    }
}

fn not_in_a_test<'a, T: Send + 'a>() -> flows::HostResult<'a, T> {
    ready(Err(flows::HostError::Failed("not in a test".to_owned())))
}

impl flows::Host for Double {
    fn settings(&self) -> flows::Settings {
        flows::Settings {
            workflows_enabled: true,
            ..flows::Settings::default()
        }
    }
    fn project<'a>(&'a self, reference: &'a str) -> flows::HostResult<'a, Option<flows::Project>> {
        Box::pin(async move {
            let found = self.project_record(reference).await;
            Ok(found.map(|project| flows::Project {
                id: project.project_id,
                root: PathBuf::from(project.workspace_root),
            }))
        })
    }
    fn repository<'a>(&'a self, _: &'a str) -> flows::HostResult<'a, Option<flows::Repository>> {
        ready(Ok(None))
    }
    fn follow_pull_request(
        &self,
        _: PullRef,
    ) -> UnboundedReceiver<Result<Arc<Detail>, vanish_github::Error>> {
        unbounded_channel().1
    }
    fn thread<'a>(&'a self, id: &'a ThreadId) -> flows::HostResult<'a, Option<flows::Thread>> {
        Box::pin(async move {
            Ok(self.thread_record(id).await.map(|thread| flows::Thread {
                project_id: thread.project_id,
                deleted: thread.deleted_at.is_some(),
                archived: thread.archived_at.is_some(),
                worktree_path: thread.worktree_path.map(PathBuf::from),
            }))
        })
    }
    fn launch_thread(&self, _: flows::Launch) -> flows::HostResult<'_, ThreadId> {
        not_in_a_test()
    }
    fn send_message(&self, _: flows::Message) -> flows::HostResult<'_, bool> {
        not_in_a_test()
    }
    fn command_thread<'a>(&'a self, _: &'a str) -> flows::HostResult<'a, Option<ThreadId>> {
        ready(Ok(None))
    }
    fn unread_steer<'a>(&'a self, _: &'a ThreadId, _: &'a str) -> flows::HostResult<'a, bool> {
        ready(Ok(false))
    }
    fn unfinished_occurrence<'a>(
        &'a self,
        _: &'a str,
        _: &'a ThreadId,
        _: bool,
    ) -> flows::HostResult<'a, Option<flows::Occurrence>> {
        ready(Ok(None))
    }
    fn steer_queued<'a>(
        &'a self,
        _: &'a ThreadId,
        _: &'a str,
        _: &'a str,
    ) -> flows::HostResult<'a, bool> {
        ready(Ok(false))
    }
    fn turn_change<'a>(
        &'a self,
        _: &'a ThreadId,
        _: &'a str,
        _: bool,
    ) -> flows::HostFuture<'a, flows::TurnChange> {
        ready(flows::TurnChange::Gone)
    }
    fn consume_secret<'a>(&'a self, _: &'a str, _: &'a ProjectId) -> flows::HostResult<'a, String> {
        not_in_a_test()
    }
    fn start_agent(&self, _: flows::AgentStart) -> flows::HostResult<'_, flows::AgentTurn> {
        not_in_a_test()
    }
    fn agent_end<'a>(
        &'a self,
        _: &'a flows::AgentTurn,
        _: Option<Duration>,
    ) -> flows::HostFuture<'a, flows::AgentEnd> {
        ready(flows::AgentEnd::Stopped("not in a test".to_owned()))
    }
    fn interrupt_agent<'a>(&'a self, _: &'a flows::AgentTurn) -> flows::HostResult<'a, ()> {
        ready(Ok(()))
    }
    fn notify(&self, _: flows::RunEvent) {}
}

/// Repeats what it was asked, as text and with a picture. Closing a tab fails.
impl Browser for Double {
    fn call<'a>(
        &'a self,
        origin: &'a Origin,
        tool: &'a str,
        input: Value,
    ) -> BoxFuture<'a, BrowserAnswer> {
        let asked = json!({ "thread": origin.thread_id, "tool": tool, "input": input });
        ready(BrowserAnswer {
            content: vec![
                json!({ "type": "text", "text": asked.to_string() }),
                json!({ "type": "image", "data": "AAAA", "mimeType": "image/png" }),
            ],
            structured: Some(asked),
            is_error: tool == "vanish_preview_close",
        })
    }
}

impl Host for Double {
    fn browser(&self) -> Option<&dyn Browser> {
        self.browses.load(Ordering::Relaxed).then_some(self)
    }

    fn mcp_failures(&self, failures: Vec<(ProviderInstanceId, wire::McpStartupFailure)>) {
        self.failures.send_replace(failures);
    }

    fn picture(&self, page: PageShot) -> BoxFuture<'_, Result<PagePicture, PictureError>> {
        if !self.browses.load(Ordering::Relaxed) {
            return ready(Err(PictureError("No browser".to_owned())));
        }
        let picture = PagePicture {
            png: b"\x89PNG\r\n\x1a\n".to_vec(),
            width: page.width,
            content_height: 5000,
            captured_height: page.max_height,
            console: vec![json!({"level": "log", "text": "drawn"})],
        };
        self.drawn.lock().unwrap().push(page);
        ready(Ok(picture))
    }

    fn environment_id(&self) -> EnvironmentId {
        let place = self.place.get().cloned();
        place.unwrap_or_else(|| EnvironmentId::new("environment:recorded").unwrap())
    }

    fn others(&self) -> Option<&dyn Others> {
        self.others.get().map(|others| &**others)
    }

    fn providers<'a>(
        &'a self,
        _: Option<&'a str>,
        _: Fresh<'a>,
    ) -> BoxFuture<'a, Vec<ServerProvider>> {
        ready(serde_json::from_str(include_str!("../fixtures/providers.json")).unwrap())
    }

    fn driver(&self, instance: &ProviderInstanceId) -> Option<ProviderDriverKind> {
        let known = matches!(instance.as_str(), "codex" | "claudeAgent");
        known.then(|| ProviderDriverKind::new(instance.as_str()).unwrap())
    }

    fn worktrees(&self) -> Arc<dyn LaunchHost> {
        Arc::new(Self {
            store: self.store.clone(),
            git: self.git.clone(),
            folders: Arc::clone(&self.folders),
            port: self.port.clone(),
            secrets: Mutex::default(),
            looked_at: Mutex::default(),
            failures: watch::Sender::default(),
            browses: AtomicBool::default(),
            drawn: Mutex::default(),
            place: self.place.clone(),
            others: OnceLock::new(),
        })
    }

    fn checkout_changed(&self, path: &str) {
        self.looked_at.lock().unwrap().push(path.to_owned());
    }

    fn origin(&self) -> Option<String> {
        self.port
            .get()
            .map(|port| format!("http://127.0.0.1:{port}"))
    }

    fn variable(&self, name: &str) -> Option<String> {
        (name == "TEST_TOKEN").then(|| "from the environment".to_owned())
    }

    fn environment(&self) -> BoxFuture<'_, ExecutionEnvironmentDescriptor> {
        ready(
            serde_json::from_value(json!({
                "environmentId": "environment:recorded",
                "label": "Recorded",
                "platform": { "os": "linux", "arch": "x64" },
                "serverVersion": "0.0.0",
                "capabilities": { "repositoryIdentity": false },
            }))
            .unwrap(),
        )
    }

    fn machine(&self) -> BoxFuture<'_, (HostResourcesSnapshot, HostPressure)> {
        let resources = json!({
            "sampledAt": 1,
            "cpuUtilization": 1.0,
            "cpuCount": 24,
            "availableMemoryBytes": 5_800_000_000_u64,
            "totalMemoryBytes": 51_300_000_000_u64,
            "diskFreeBytes": 86_500_000_000_u64,
            "diskTotalBytes": 1_000_000_000_000_u64,
        });
        let pressure = json!({
            "memory": "none", "cpu": "none", "io": "none", "disk": "none",
            "diskFreeBytes": null, "heaviestAgents": [],
        });
        ready((
            serde_json::from_value(resources).unwrap(),
            serde_json::from_value(pressure).unwrap(),
        ))
    }

    fn pull_request<'a>(
        &'a self,
        _pull: &'a PullRef,
    ) -> BoxFuture<'a, Result<PullRequest, vanish_github::Error>> {
        ready(Err(vanish_github::Error::CliMissing {
            host: "github.com".to_owned(),
        }))
    }

    fn refresh_pull_requests(&self, _pulls: Vec<PullRef>) {}

    fn saved_secret<'a>(
        &'a self,
        _thread: &'a ThreadId,
        item: &'a TurnItemId,
    ) -> BoxFuture<'a, Option<String>> {
        let kept = self.secrets.lock().unwrap();
        ready(
            kept.iter()
                .find(|(id, _)| id == item)
                .map(|(_, name)| name.clone()),
        )
    }

    fn take_secret<'a>(
        &'a self,
        _project: &'a ProjectId,
        name: &'a str,
    ) -> BoxFuture<'a, Result<String, SecretError>> {
        ready(Ok(format!("the value of {name}")))
    }

    fn secret_to_file<'a>(
        &'a self,
        _thread: &'a ThreadId,
        item: &'a TurnItemId,
    ) -> BoxFuture<'a, Result<Saved, SecretError>> {
        ready(Ok(Saved::File(format!("/secrets/{item}"))))
    }

    fn pasted_secret<'a>(
        &'a self,
        _thread: &'a ThreadId,
        _namespace: &'a str,
        _key: &'a str,
        _value: &'a str,
    ) -> BoxFuture<'a, Result<String, SecretError>> {
        ready(Ok("/secrets/pasted".to_owned()))
    }
}
