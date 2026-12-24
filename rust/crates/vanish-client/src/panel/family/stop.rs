//! What stops an agent.

use vanish_contracts::{
    OrchestrationV2CreationSource as CreationSource, OrchestrationV2NativeRefStrength as Strength,
    OrchestrationV2SubagentOrigin as Origin, OrchestrationV2TurnItemStatus as Status,
};

use super::Stop;
use super::progress::{is_active, is_agent_chat};
use crate::ThreadShell;
use crate::chat::Subagent;

/// How an agent stops by itself, whether or not it works right now. Of the agents that a program
/// runs on its own, only those of Claude can.
pub(super) fn stop_alone(agent: &Subagent) -> Option<Stop> {
    let chat = agent.child_thread_id.as_ref();
    let is_own = agent.origin == Origin::AppOwned;
    let can_stop = if is_own {
        chat.is_some()
    } else {
        let task = agent.native_task_ref.as_ref();
        agent.driver.as_str() == "claudeAgent"
            && agent.run_id.is_some()
            && task
                .is_some_and(|task| task.strength == Strength::Strong && task.native_id.is_some())
    };
    can_stop.then(|| Stop::Agent {
        thread: agent.thread_id.as_str().into(),
        agent: agent.id.as_str().into(),
        run: agent.run_id.as_ref().map(|run| run.as_str().into()),
        child: chat.filter(|_| is_own).map(|chat| chat.as_str().into()),
    })
}

/// The id of a chat in which Vanish runs an agent. Those of an agent program cannot be stopped there.
pub(super) fn own_chat(chat: &ThreadShell) -> Option<&str> {
    let is_own = is_agent_chat(chat) && chat.creation_source != CreationSource::Provider;
    is_own.then(|| chat.id.as_str())
}

/// What stops an agent that has the `status`. `chat` is its own chat when Vanish runs it.
pub(super) fn stop(agent: Option<&Subagent>, chat: Option<&str>, status: Status) -> Option<Stop> {
    if let Some(agent) = agent {
        let is_native = agent.origin == Origin::ProviderNative;
        if agent.workflow.is_some() {
            let task = agent.native_task_ref.as_ref();
            let id = task.and_then(|task| task.native_id.as_deref());
            if agent.status == Status::Running
                && is_native
                && agent.driver.as_str() == "claudeAgent"
                && id.is_some_and(|id| !id.is_empty())
            {
                return Some(Stop::Workflow {
                    thread: agent.thread_id.as_str().into(),
                    agent: agent.id.as_str().into(),
                });
            }
        } else if is_active(agent.status)
            && let Some(stop) = stop_alone(agent)
        {
            return Some(stop);
        }
        if is_native {
            return None;
        }
    }
    chat.filter(|_| is_active(status)).map(|chat| Stop::Chat {
        thread: chat.into(),
    })
}
