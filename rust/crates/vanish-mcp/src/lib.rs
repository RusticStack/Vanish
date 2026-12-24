//! The MCP server every agent session is connected to: the tools with which an agent of Claude
//! Code, Codex or Antigravity works with Vanish itself.
//!
//! The server makes one [`Mcp`] and gives it every request to `/mcp` ([`Mcp::handle`]). What the
//! tools need besides the core comes through [`host::Host`].

mod arguments;
pub mod bridge;
mod caller;
pub mod catalog;
pub mod elsewhere;
pub mod error;
pub mod exposure;
mod failures;
mod gateway;
pub mod host;
mod ids;
mod kept;
mod links;
mod modes;
mod page;
mod pins;
pub mod protocol;
mod providers;
pub mod sessions;
mod spawn;
mod text;
pub mod token;
mod tools;
pub mod user_tools;

use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{Map, Value};
use tokio::sync::mpsc::UnboundedReceiver;
use vanish_assets::Assets;
use vanish_contracts::{
    OrchestrationV2AppThreadLineageRelationshipToParent as Relationship,
    OrchestratorMcpFailureCode as Code, ProjectId, ThreadId,
};
use vanish_core::dispatch::launch::Launches;
use vanish_core::model::ProjectRecord;
use vanish_core::sessions::Sessions;
use vanish_core::store::reads;
use vanish_core::threads::Threads;
use vanish_github::clone::CloneTracker;
use vanish_github::source::SourceControl;
use vanish_http::secrets::SecretStore;
use vanish_projects::{Projects, Workspaces};
use vanish_settings::settings::Settings;
use vanish_workflows::tasks::ScheduledTasks;
use vanish_workflows::workflow::Workflows;

use caller::Call;
use catalog::{Audience, Catalog, When};
use error::{Failure, ToolError};
use exposure::{TOOL_CALL, TOOL_SEARCH};
use failures::{Failures, News};
use gateway::Gateway;
pub use gateway::relay::PREFIX as RELAY;
use host::{BrowserAnswer, Host};
use protocol::{Active, Cancel};
use token::{Asker, Tokens};

/// Who a call comes from, and whether they still wait for the answer.
#[derive(Clone)]
pub struct Caller {
    pub asker: Asker,
    pub cancel: Cancel,
}

/// What a tool gives back.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// Shown to the model as JSON.
    Value(Value),
    Browser(BrowserAnswer),
}

/// The services behind the tools, which the server shares with its clients' methods.
pub struct Services {
    pub threads: Threads,
    pub launches: Launches,
    pub tasks: ScheduledTasks,
    pub workflows: Workflows,
    pub projects: Projects,
    pub workspaces: Workspaces,
    pub assets: Assets,
    pub settings: Arc<Settings>,
    /// Where the sign-ins to the user's MCP servers are kept.
    pub secrets: SecretStore,
    pub sessions: Arc<Sessions>,
    pub source: SourceControl,
    pub clones: CloneTracker,
    pub host: Arc<dyn Host>,
}

pub struct Mcp {
    catalog: Catalog,
    tokens: Tokens,
    active: Arc<Active>,
    threads: Threads,
    launches: Launches,
    tasks: ScheduledTasks,
    workflows: Workflows,
    projects: Projects,
    workspaces: Workspaces,
    assets: Assets,
    settings: Arc<Settings>,
    sessions: Arc<Sessions>,
    gateway: Gateway,
    failures: Failures,
    /// Taken by the task that keeps the list.
    news: Mutex<Option<UnboundedReceiver<News>>>,
    source: SourceControl,
    clones: CloneTracker,
    host: Arc<dyn Host>,
    /// Chats join thread groups one at a time.
    grouping: tokio::sync::Mutex<()>,
    uploads: tools::Uploads,
    watches: tools::Watches,
    handoffs: tools::Handoffs,
    kept: kept::Kept,
}

/// Why the tools cannot be offered. Neither happens on a working computer.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("the list of tools cannot be read")]
    Catalog(#[from] serde_json::Error),
    #[error("the system gives no random bytes: {0}")]
    Random(getrandom::Error),
}

impl Mcp {
    /// # Errors
    /// See [`StartError`].
    pub fn new(services: Services) -> Result<Self, StartError> {
        let tokens = Tokens::new().map_err(StartError::Random)?;
        Ok(Self::with_tokens(services, tokens)?)
    }

    /// With tokens of the caller's own, for tests.
    ///
    /// # Errors
    /// When `tools.json` cannot be read.
    pub fn with_tokens(services: Services, tokens: Tokens) -> Result<Self, serde_json::Error> {
        let (failures, news) = Failures::new();
        Ok(Self {
            catalog: Catalog::load()?,
            failures,
            news: Mutex::new(Some(news)),
            tokens,
            active: Arc::default(),
            threads: services.threads,
            launches: services.launches,
            tasks: services.tasks,
            workflows: services.workflows,
            projects: services.projects,
            workspaces: services.workspaces,
            assets: services.assets,
            settings: services.settings,
            sessions: services.sessions,
            gateway: Gateway::new(services.secrets),
            source: services.source,
            clones: services.clones,
            host: services.host,
            grouping: tokio::sync::Mutex::default(),
            uploads: tools::Uploads::default(),
            watches: tools::Watches::default(),
            handoffs: tools::Handoffs::default(),
            kept: kept::Kept::default(),
        })
    }

    /// Shows which MCP servers did not start, until the tools end. Once is enough.
    fn follow_failures(self: &Arc<Self>) {
        let news = self
            .news
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(news) = news {
            tokio::spawn(failures::follow(Arc::downgrade(self), news));
        }
    }

    #[must_use]
    pub fn tokens(&self) -> &Tokens {
        &self.tokens
    }

    async fn audience(&self, asker: &Asker) -> Audience {
        let settings = self.threads.env().settings.settings();
        let everyone = Audience {
            thread_groups: settings.thread_groups_enabled,
            workflows: settings.workflows_enabled,
            ..Audience::default()
        };
        let Some(origin) = asker.chat() else {
            return everyone;
        };
        let driver = self.host.driver(&origin.instance_id);
        let id: ThreadId = origin.thread_id.clone();
        let shell = self
            .threads
            .env()
            .store
            .read(move |conn| vanish_core::read::thread_shell(conn, &id));
        let shell = shell.await.ok().flatten();
        Audience {
            chat: true,
            background_wait: driver
                .is_some_and(|driver| matches!(driver.as_str(), "claudeAgent" | "antigravity")),
            subagent: shell.as_ref().is_some_and(|shell| {
                shell.lineage.relationship_to_parent == Some(Relationship::Subagent)
            }),
            browser: shell.is_some_and(|shell| {
                tools::browser_for(&*self.host, &settings, &shell.project_id).is_some()
            }),
            ..everyone
        }
    }

    /// Runs one tool.
    ///
    /// # Errors
    /// What the model is told instead of a result.
    pub async fn call(
        &self,
        caller: &Caller,
        name: &str,
        arguments: Map<String, Value>,
    ) -> Result<Answer, ToolError> {
        let unknown = || ToolError::Arguments(format!("Tool '{name}' not found"));
        let tool = self.catalog.get(name).ok_or_else(unknown)?;
        if name == TOOL_CALL {
            let inner = exposure::proxied(&self.catalog, arguments)?;
            let target = self
                .catalog
                .get(&inner.name)
                .ok_or_else(|| ToolError::Arguments(format!("Tool '{}' not found", inner.name)))?;
            return match self.run(caller, target, inner.arguments).await {
                // The model has not seen the schema, or not lately.
                Err(ToolError::Arguments(message)) => Err(ToolError::Text(format!(
                    "{message}\nExpected inputSchema: {}",
                    target.input_schema
                ))),
                result => result,
            };
        }
        self.run(caller, tool, arguments).await
    }

    async fn run(
        &self,
        caller: &Caller,
        tool: &catalog::Tool,
        arguments: Map<String, Value>,
    ) -> Result<Answer, ToolError> {
        if tool.needs_chat() && caller.asker.chat().is_none() {
            return Err(Failure::new(
                Code::ThreadCredentialRequired,
                format!(
                    "`{}` acts as the calling thread, so it needs an agent running inside Vanish. This MCP client is not running inside a Vanish thread.",
                    tool.name
                ),
            )
            .into());
        }
        let mut arguments = arguments::check(tool, arguments)?;
        if tool.name == TOOL_SEARCH {
            let query = arguments
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let audience = self.audience(&caller.asker).await;
            return Ok(Answer::Value(exposure::search(
                &self.catalog,
                audience,
                query,
            )));
        }
        let call = Call {
            mcp: self,
            caller,
            tool,
        };
        let here = self.host.environment_id();
        if let Some(there) = tools::target(&here, tool, &mut arguments)? {
            return call.run_there(&there, arguments).await.map(Answer::Value);
        }
        if tool.when == Some(When::Browser) {
            return call.browse(arguments).await.map(Answer::Browser);
        }
        if tool.name == "html_preview" {
            let input = call.input(arguments)?;
            return call.preview_page(input).await.map(Answer::Browser);
        }
        let kept = caller.asker.chat().filter(|origin| {
            kept::Kept::is_for(&tool.name)
                && self
                    .host
                    .driver(&origin.instance_id)
                    .is_some_and(|driver| driver.as_str() == "antigravity")
        });
        let kept = kept.map(|origin| (origin.thread_id.clone(), arguments.clone()));
        let answer = call.run(arguments).await?;
        if let Some((thread, input)) = kept {
            self.kept
                .add(thread, &tool.name, input.into(), answer.clone());
        }
        Ok(Answer::Value(answer))
    }
}

impl Call<'_> {
    pub(crate) async fn find_project(
        &self,
        id: &ProjectId,
    ) -> Result<Option<ProjectRecord>, Failure> {
        let id = id.clone();
        let found = self.read(move |conn| reads::project(conn, &id)).await?;
        Ok(found.filter(|project| project.deleted_at.is_none()))
    }

    pub(crate) async fn require_project(&self, id: &ProjectId) -> Result<ProjectRecord, Failure> {
        self.find_project(id)
            .await?
            .ok_or_else(|| Failure::invalid(format!("Project {id} was not found.")))
    }
}
