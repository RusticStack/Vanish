//! Work an agent gives to another computer. The chat there is an ordinary one; this side asks after
//! it until it ends, and keeps the task of the chat here up to date.

mod follow;
mod serve;

use serde::{Deserialize, Serialize};
use vanish_contracts::{
    CommandId, EnvironmentId, OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2ThreadReference, RunId, RuntimeRequestId, ThreadId,
};

pub use follow::Work;
pub(crate) use serve::Workplace;

/// The requests of this module are below this path.
pub(crate) const PATH: &str = "/api/peer/work/";
const LOOK: &str = "look";
const STOP: &str = "stop";

/// How long the other server keeps a question open while nothing happens. A computer that goes to
/// sleep in between is noticed after this time.
const HOLD_SECONDS: u64 = 120;

/// Asks after a chat, or one run of it, and what it delegated in turn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Look {
    thread_id: ThreadId,
    run_id: Option<RunId>,
    /// Answer as soon as the run has left the queue.
    until_started: bool,
    /// Its questions the asker knows of. Others end the wait.
    known: Vec<RuntimeRequestId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Seen {
    /// `None` for a chat without a run.
    status: Option<RunStatus>,
    /// The questions open now, when they are others than the known ones.
    questions: Option<Vec<RuntimeRequestId>>,
    /// Once everything has ended.
    report: Option<Report>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    run_id: RunId,
    status: RunStatus,
    text: String,
    executed_model: Option<String>,
}

/// Stops the work of one task. Safe to repeat with the same `command_id`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Halt {
    command_id: CommandId,
    thread_id: ThreadId,
    run_id: Option<RunId>,
    reason: Option<String>,
    by: OrchestrationV2ThreadReference,
}

/// Whose work it is, as the other computer shows it.
fn sender(
    here: &EnvironmentId,
    thread_id: ThreadId,
    title: Option<String>,
) -> OrchestrationV2ThreadReference {
    OrchestrationV2ThreadReference {
        thread_id,
        environment_id: Some(here.clone()),
        title,
    }
}
