//! The MCP server every agent session is connected to: the tools with which an agent of Claude
//! Code, Codex or Antigravity works with Vanish itself.
//!
//! The server makes one [`Mcp`] and gives it every request to `/mcp` ([`Mcp::handle`]). What the
//! tools need besides the core comes through [`host::Host`].

mod arguments;
pub mod bridge;
mod caller;
pub mod catalog;
mod chains;
pub mod error;
pub mod exposure;
pub mod host;
mod ids;
mod links;
mod modes;
mod pins;
pub mod protocol;
mod providers;
pub mod sessions;
mod spawn;
mod text;
pub mod token;
mod tools;
pub mod user_tools;

use std::sync::Arc;

use serde_json::{Map, Value};
use vanish_assets::Assets;
use vanish_contracts::{
    OrchestrationV2AppThreadLineageRelationshipToParent as Relationship, ProjectId, ThreadId,
};
use vanish_core::dispatch::launch::Launches;
use vanish_core::model::ProjectRecord;
use vanish_core::store::reads;
use vanish_core::threads::Threads;
use vanish_github::clone::CloneTracker;
use vanish_github::source::SourceControl;
use vanish_projects::{Projects, Workspaces};
use vanish_settings::settings::Settings;
use vanish_workflows::tasks::ScheduledTasks;
use vanish_workflows::workflow::Workflows;

use caller::Call;
use catalog::{Audience, Catalog, When};
use error::{Failure, ToolError};
use exposure::{TOOL_CALL, TOOL_SEARCH};
use host::{Host, HostAnswer};
use protocol::{Active, Cancel};
use token::{Origin, Tokens};

/// Who a call comes from, and whether they still wait for the answer.
#[derive(Clone)]
pub struct Caller {
    pub origin: Origin,
    pub cancel: Cancel,
}

/// What a tool gives back.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// Shown to the model as JSON.
    Value(Value),
    Host(HostAnswer),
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
    source: SourceControl,
    clones: CloneTracker,
    host: Arc<dyn Host>,
    /// Chats join thread groups one at a time.
    grouping: tokio::sync::Mutex<()>,
    uploads: tools::Uploads,
    watches: tools::Watches,
    handoffs: tools::Handoffs,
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
        Ok(Self {
            catalog: Catalog::load()?,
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
            source: services.source,
            clones: services.clones,
            host: services.host,
            grouping: tokio::sync::Mutex::default(),
            uploads: tools::Uploads::default(),
            watches: tools::Watches::default(),
            handoffs: tools::Handoffs::default(),
        })
    }

    #[must_use]
    pub fn tokens(&self) -> &Tokens {
        &self.tokens
    }

    async fn audience(&self, origin: &Origin) -> Audience {
        let settings = self.threads.env().settings.settings();
        let driver = self.host.driver(&origin.instance_id);
        let id: ThreadId = origin.thread_id.clone();
        let shell = self
            .threads
            .env()
            .store
            .read(move |conn| vanish_core::read::thread_shell(conn, &id));
        let shell = shell.await.ok().flatten();
        Audience {
            background_wait: driver
                .is_some_and(|driver| matches!(driver.as_str(), "claudeAgent" | "antigravity")),
            subagent: shell.as_ref().is_some_and(|shell| {
                shell.lineage.relationship_to_parent == Some(Relationship::Subagent)
            }),
            browser: shell.as_ref().is_some_and(|shell| {
                tools::browser_for(&*self.host, &settings, &shell.project_id).is_some()
            }),
            devices: shell.is_some_and(|shell| {
                tools::devices_for(&*self.host, &settings, &shell.project_id).is_some()
            }),
            thread_groups: settings.thread_groups_enabled,
            workflows: settings.workflows_enabled,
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
        let arguments = arguments::check(tool, arguments)?;
        if tool.name == TOOL_SEARCH {
            let query = arguments
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let audience = self.audience(&caller.origin).await;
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
        match tool.when {
            Some(When::Browser) => call.browse(arguments).await.map(Answer::Host),
            Some(When::Devices) => call.use_device(arguments).await.map(Answer::Host),
            _ => call.run(arguments).await.map(Answer::Value),
        }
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
