//! "Replay (dev)": an agent in this process that plays recorded chats through the bridge of
//! [`super::acp`], so that work on the interface and tests need no program, no account and no paid
//! model (`DevReplayDriver.ts`, `dev-replay-agent.ts`).
//!
//! Every [scene](SCENES) is a "model", and every message plays its next turn. The server offers
//! this provider only when it was started for development.

mod agent;
mod scenes;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use vanish_acp::{Agent, Launch, SessionInfo, SessionOptions};
use vanish_contracts::{ProviderInstanceId, ThreadId};

use super::acp::{AcpAdapter, AcpConfig, AcpHost, Agency, driver};
use super::mcp::{McpSession, McpSessions};
use crate::Env;
use crate::model::BoxFuture;

pub use scenes::{SCENES, Scene};

pub const DRIVER: &str = "devReplay";
pub const NAME: &str = "Replay (dev)";

/// Bytes on their way between the bridge and the agent.
const PIPE: usize = 64 * 1024;

#[derive(Debug, Clone)]
pub struct ReplayConfig {
    pub instance_id: ProviderInstanceId,
    /// The directory attachment files are stored in.
    pub attachments_dir: PathBuf,
    /// No pause is longer. Tests set it to zero; `None` plays at the recorded pace.
    pub longest_pause: Option<Duration>,
}

/// The adapter that plays [`SCENES`].
#[must_use]
pub fn adapter(env: Env, config: ReplayConfig) -> AcpAdapter {
    let instance_id = config.instance_id.clone();
    let acp = AcpConfig {
        continuation_key: Some(format!("{DRIVER}:{}", instance_id.as_str())),
        instance_id,
        launch: Launch::default(),
        default_model: None,
        enabled: true,
    };
    let agency = Agency {
        driver: driver(DRIVER),
        name: "The replay agent",
        minimum_version: None,
    };
    AcpAdapter::of(env, Arc::new(Theatre(config)), acp, agency)
}

struct Theatre(ReplayConfig);

impl McpSessions for Theatre {
    fn mcp_session<'a>(&'a self, _: &'a ThreadId) -> BoxFuture<'a, Option<McpSession>> {
        Box::pin(std::future::ready(None))
    }
}

impl AcpHost for Theatre {
    fn connect<'a>(
        &'a self,
        options: &'a SessionOptions,
    ) -> BoxFuture<'a, Result<(Agent, SessionInfo), vanish_acp::Error>> {
        let (ours, theirs) = tokio::io::duplex(PIPE);
        // Ends when the bridge drops its end.
        tokio::spawn(agent::run(theirs, self.0.longest_pause));
        let (read, write) = tokio::io::split(ours);
        Box::pin(Agent::connect(read, write, options))
    }

    fn attachments_dir(&self) -> PathBuf {
        self.0.attachments_dir.clone()
    }
}
