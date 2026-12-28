//! What the tools need of the server besides its services: accounts, Git, GitHub and secrets.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use vanish_contracts::{
    EnvironmentId, ExecutionEnvironmentDescriptor, HostPressure, HostResourcesSnapshot, ProjectId,
    ProviderDriverKind, ProviderInstanceId, ServerProvider, ThreadId, TurnItemId,
};
use vanish_core::dispatch::launch::LaunchHost;
use vanish_core::model::BoxFuture;
use vanish_github::pull::{PullRef, PullRequest};

use crate::elsewhere::Others;
use crate::token::Origin;

/// How new the accounts' states must be.
#[derive(Debug, Clone, Copy)]
pub enum Fresh<'a> {
    /// What the server knows now.
    Known,
    /// These are looked at again first.
    Of(&'a [ProviderInstanceId]),
    /// All of them, with their lists of models.
    All,
}

/// How a program reaches a server without an address: it starts `<program> mcp-bridge`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bridge {
    pub program: String,
    pub socket: String,
}

/// How a program writes its configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigFormat {
    /// `mcpServers` of Antigravity.
    Json,
    /// `[mcp_servers.*]` of Codex.
    Toml,
}

/// A configuration file of an agent's program that can name MCP servers. Never one that holds a
/// sign-in.
#[derive(Debug, Clone)]
pub struct AgentConfig {
    pub agent: &'static str,
    pub driver: ProviderDriverKind,
    /// The places of the file, the one its program reads first. A server of an older place counts
    /// only when no earlier one names it.
    pub paths: Vec<PathBuf>,
    pub format: ConfigFormat,
}

/// Where a secret the user gave was put.
#[derive(Debug, Clone, PartialEq)]
pub enum Saved {
    File(String),
    /// The file of each field.
    Files(indexmap::IndexMap<String, String>),
}

/// Why a secret could not be kept or read. Its text is for the agent and holds no secret.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct SecretError(pub String);

/// What a tool of the browser or of the devices answers, in the parts of an MCP result.
#[derive(Debug, Clone, PartialEq)]
pub struct HostAnswer {
    pub content: Vec<Value>,
    pub structured: Option<Value>,
    pub is_error: bool,
}

/// A page to be drawn by a browser of its own, which nobody sees.
#[derive(Debug, Clone, PartialEq)]
pub struct PageShot {
    pub html: String,
    /// In CSS pixels, as `max_height`.
    pub width: u32,
    pub scale: f64,
    pub max_height: u32,
    pub transparent: bool,
    pub limit: Duration,
    /// Whether to wait for a browser to be downloaded; else there is no picture without one.
    pub install: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PagePicture {
    pub png: Vec<u8>,
    pub width: u32,
    pub content_height: u32,
    pub captured_height: u32,
    /// What the page wrote to its console: `{level, text}`.
    pub console: Vec<Value>,
}

/// Why there is no picture, for the agent.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct PictureError(pub String);

/// The browser agents share with the user (`preview_*`).
pub trait Browser: Send + Sync {
    fn call<'a>(
        &'a self,
        origin: &'a Origin,
        tool: &'a str,
        input: Value,
    ) -> BoxFuture<'a, HostAnswer>;
}

/// The Android devices agents share with the user (`device_*`).
pub trait Devices: Send + Sync {
    fn call<'a>(
        &'a self,
        origin: &'a Origin,
        tool: &'a str,
        input: Value,
    ) -> BoxFuture<'a, HostAnswer>;
}

/// The server's side. Every method reads or does what the user could by hand.
pub trait Host: Send + Sync + 'static {
    /// The id of this computer in links.
    fn environment_id(&self) -> EnvironmentId;

    /// The accounts with their models; those `folder` adds by its own configuration included.
    fn providers<'a>(
        &'a self,
        folder: Option<&'a str>,
        fresh: Fresh<'a>,
    ) -> BoxFuture<'a, Vec<ServerProvider>>;

    /// The program behind an account; `None` when no chat can run on it.
    fn driver(&self, instance: &ProviderInstanceId) -> Option<ProviderDriverKind>;

    /// What a new worktree needs: Git, the task folders and the project's setup script.
    fn worktrees(&self) -> Arc<dyn LaunchHost>;

    /// The files of the checkout at `path` changed: its state is read again.
    fn checkout_changed(&self, path: &str);

    /// How this server is reached from the computer it runs on, such as `http://127.0.0.1:3773`.
    fn origin(&self) -> Option<String>;

    /// Set when the server listens on a Unix socket only, as on a computer reached over SSH.
    fn bridge(&self) -> Option<Bridge> {
        None
    }

    /// `None`: agents are offered no browser.
    fn browser(&self) -> Option<&dyn Browser> {
        None
    }

    /// `None`: agents are offered no devices.
    fn devices(&self) -> Option<&dyn Devices> {
        None
    }

    /// Draws a page.
    fn picture(&self, page: PageShot) -> BoxFuture<'_, Result<PagePicture, PictureError>> {
        let _ = page;
        let none = PictureError("There is no browser that could draw the page.".to_owned());
        Box::pin(std::future::ready(Err(none)))
    }

    /// The user's other computers. `None`: this server cannot reach any.
    fn others(&self) -> Option<&dyn Others> {
        None
    }

    /// An environment variable of the user: of this process, else of their login shell.
    fn variable(&self, name: &str) -> Option<String>;

    /// The configuration files of the accounts that are on, each once, and the user's home folder.
    fn agent_configs(&self) -> (Vec<AgentConfig>, PathBuf) {
        (Vec::new(), PathBuf::new())
    }

    /// The user signed in to one of their MCP servers: what was reported of its failed starts is
    /// out of date.
    fn mcp_server_signed_in(&self, server: &str) {
        let _ = server;
    }

    /// This server's id, name, version and platform.
    fn environment(&self) -> BoxFuture<'_, ExecutionEnvironmentDescriptor>;

    /// The load of this computer, read now.
    fn machine(&self) -> BoxFuture<'_, (HostResourcesSnapshot, HostPressure)>;

    /// A pull request as GitHub has it now, not from memory.
    fn pull_request<'a>(
        &'a self,
        pull: &'a PullRef,
    ) -> BoxFuture<'a, Result<PullRequest, vanish_github::Error>>;

    /// Reads these pull requests again soon and stores what changed in the chats that link them.
    fn refresh_pull_requests(&self, pulls: Vec<PullRef>);

    /// The name an answered secret request was saved under.
    fn saved_secret<'a>(
        &'a self,
        thread: &'a ThreadId,
        item: &'a TurnItemId,
    ) -> BoxFuture<'a, Option<String>>;

    /// Takes a saved secret by the name [`saved_secret`](Self::saved_secret) gave. It is good for
    /// one use, by a chat of the project it was asked for in.
    fn take_secret<'a>(
        &'a self,
        project: &'a ProjectId,
        name: &'a str,
    ) -> BoxFuture<'a, Result<String, SecretError>>;

    /// Writes an answered secret request to files only the user can read.
    fn secret_to_file<'a>(
        &'a self,
        thread: &'a ThreadId,
        item: &'a TurnItemId,
    ) -> BoxFuture<'a, Result<Saved, SecretError>>;

    /// Writes a secret the user already pasted into the chat to a file, whose path is returned.
    fn pasted_secret<'a>(
        &'a self,
        thread: &'a ThreadId,
        namespace: &'a str,
        key: &'a str,
        value: &'a str,
    ) -> BoxFuture<'a, Result<String, SecretError>>;
}
