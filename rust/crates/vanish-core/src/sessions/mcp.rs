//! What a bridge needs to know about T3's MCP server and the user's tool settings for a
//! thread (`McpProviderSessionConfig`). The server implements [`McpSessions`] and gives the
//! same object to every bridge.

use std::collections::BTreeMap;
use std::fmt;

use vanish_contracts::{
    McpServerTransport, ProviderInstanceId, ProviderThreadId, Redacted, ThreadId,
};

use crate::model::BoxFuture;

/// T3's MCP server as one thread reaches it, with the user's settings that go with it.
#[derive(Debug, Clone, PartialEq)]
pub struct McpSession {
    pub endpoint: String,
    /// The `Authorization` header.
    pub authorization: Redacted<String>,
    /// Further headers the server demands of every request.
    pub headers: Vec<(String, String)>,
    /// The user lets the agent use the shared browser (`preview_*`).
    pub browser_tools: bool,
    /// The session holds the `device` capability.
    pub device_tools: bool,
    /// The server offers `vanish_widget_set`.
    pub home_widgets: bool,
    /// Variables the device shim needs; `PATH` is put in front of the process's own.
    pub device_environment: BTreeMap<String, Redacted<String>>,
    /// The user's enabled MCP servers, sorted by name, secrets filled in.
    pub servers: Vec<McpServer>,
    /// Skills hidden from the agent, sorted.
    pub disabled_skills: Vec<String>,
    /// Servers of the agent's own config the session skips, sorted.
    pub disabled_agent_servers: Vec<String>,
}

impl Default for McpSession {
    fn default() -> Self {
        Self {
            endpoint: String::new(),
            authorization: Redacted::new(String::new()),
            headers: Vec::new(),
            browser_tools: false,
            device_tools: false,
            home_widgets: false,
            device_environment: BTreeMap::new(),
            servers: Vec::new(),
            disabled_skills: Vec::new(),
            disabled_agent_servers: Vec::new(),
        }
    }
}

/// One of the user's MCP servers.
#[derive(Clone, PartialEq)]
pub struct McpServer {
    pub name: String,
    pub transport: McpServerTransport,
}

/// The transport carries variables and headers that may be secrets.
impl fmt::Debug for McpServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpServer")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// An MCP server that did not start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpStartupFailure {
    /// The user can switch it off for this agent.
    pub can_disable: bool,
    /// Signing in may fix it: the provider thread to sign in from.
    pub sign_in: Option<ProviderThreadId>,
}

pub trait McpSessions: Send + Sync {
    /// `None` when the thread gets no MCP server.
    fn mcp_session<'a>(&'a self, thread_id: &'a ThreadId) -> BoxFuture<'a, Option<McpSession>>;

    /// How the start of one of the thread's MCP servers went, as the provider said it.
    /// `None` when it started.
    fn report_mcp_startup(
        &self,
        thread_id: &ThreadId,
        instance_id: &ProviderInstanceId,
        server: &str,
        failure: Option<McpStartupFailure>,
    ) {
        let _ = (thread_id, instance_id, server, failure);
    }

    /// A delegated task this thread started will wake it with its result.
    fn has_pending_wake<'a>(&'a self, thread_id: &'a ThreadId) -> BoxFuture<'a, bool> {
        let _ = thread_id;
        Box::pin(std::future::ready(false))
    }
}
