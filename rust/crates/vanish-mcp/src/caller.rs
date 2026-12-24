//! Who calls a tool and what they may do (`McpToolAccess.ts`, `threadAccess.ts`). An agent may
//! do what its chat may: with full access that is everything the user may.

use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use vanish_contracts::{
    OrchestrationV2AppThreadLineageRelationshipToParent as Relationship,
    OrchestrationV2CreationSource, OrchestrationV2PendingBackgroundTask as BackgroundTask,
    OrchestrationV2Run, OrchestrationV2ThreadShell as Shell, OrchestratorMcpFailureCode as Code,
    ProjectId, ProviderInstanceId, ProviderInteractionMode, RuntimeMode, ThreadId,
};
use vanish_core::decide::View;
use vanish_core::decide::thread_state::is_active_run;
use vanish_core::model::{self, Command};
use vanish_core::threads::Threads;
use vanish_core::{Env, read};
use vanish_db::rusqlite::Connection;

use crate::arguments;
use crate::catalog::Tool;
use crate::error::{Failure, ToolError};
use crate::ids::Keys;
use crate::links::{has_links, linked_threads, thread_link};
use crate::modes::{resolve_interaction_mode, resolve_runtime_mode};
use crate::{Caller, Mcp};

/// One call of one tool.
#[derive(Clone, Copy)]
pub(crate) struct Call<'a> {
    pub mcp: &'a Mcp,
    pub caller: &'a Caller,
    pub tool: &'a Tool,
}

/// The parts of a command as the client sends them (`OrchestrationV2Command`).
pub(crate) fn command(value: Value) -> Result<Command, Failure> {
    serde_json::from_value(value).map_err(|error| Failure::internal(&error))
}

pub(crate) fn is_native_subagent(shell: &Shell) -> bool {
    shell.creation_source == OrchestrationV2CreationSource::Provider
        && shell.lineage.relationship_to_parent == Some(Relationship::Subagent)
}

fn background_subagent(tasks: &[BackgroundTask], instance: &ProviderInstanceId) -> bool {
    tasks.iter().any(|task| {
        matches!(task, BackgroundTask::Subagent(task)
            if task.provider_instance_id.as_ref() == Some(instance))
    })
}

/// A subagent in the background keeps calling after the turn that started it; an archived chat
/// and an account the chat left cannot act.
pub(crate) fn is_live(shell: &Shell, instance: &ProviderInstanceId) -> bool {
    shell.archived_at.is_none()
        && shell.provider_instance_id == *instance
        && (shell.active_run_id.is_some()
            || background_subagent(&shell.pending_background_tasks, instance))
}

pub(crate) fn within(shell: &Shell, target: &Shell) -> Result<(), Failure> {
    resolve_runtime_mode(shell.runtime_mode, Some(target.runtime_mode), None)
        .and_then(|_| {
            resolve_interaction_mode(shell.interaction_mode, Some(target.interaction_mode))
        })
        .map_err(|error| {
            Failure::new(
                error.code,
                format!(
                    "Thread \"{}\" runs in {}/{}, above this caller's {}/{} limit. This call does not create an approval request. Have the user act directly in the target thread through an authorized client.",
                    target.id,
                    target.runtime_mode,
                    target.interaction_mode,
                    shell.runtime_mode,
                    shell.interaction_mode,
                ),
            )
        })
        .map(|_| ())
}

impl<'a> Call<'a> {
    pub fn env(&self) -> &'a Env {
        self.mcp.threads.env()
    }

    pub fn input<T: DeserializeOwned>(
        &self,
        arguments: Map<String, Value>,
    ) -> Result<T, ToolError> {
        arguments::decode(self.tool, arguments)
    }

    pub fn keys(&self, key: Option<&str>) -> Keys {
        Keys::new(self.mcp.tokens.namespace(&self.caller.origin), key)
    }

    pub fn thread_id(&self) -> &'a ThreadId {
        &self.caller.origin.thread_id
    }

    pub fn instance_id(&self) -> &'a ProviderInstanceId {
        &self.caller.origin.instance_id
    }

    pub fn link(&self, thread: &ThreadId, title: &str) -> String {
        thread_link(&self.mcp.host.environment_id(), thread, title)
    }

    pub async fn read<T: Send + 'static>(
        &self,
        read: impl FnOnce(&Connection) -> Result<T, model::Error> + Send + 'static,
    ) -> Result<T, Failure> {
        Ok(self.env().store.read(read).await?)
    }

    pub async fn shell(&self, id: &ThreadId) -> Result<Option<Shell>, Failure> {
        let id = id.clone();
        self.read(move |conn| read::thread_shell(conn, &id)).await
    }

    /// The calling chat.
    pub async fn reads(&self) -> Result<Shell, Failure> {
        self.shell(self.thread_id())
            .await?
            .ok_or_else(|| Failure::new(Code::ThreadNotFound, "The calling thread was not found."))
    }

    /// The calling chat, which must still work: a program that outlived its turn changes nothing.
    pub async fn acts(&self) -> Result<Shell, Failure> {
        let shell = self.reads().await?;
        if is_live(&shell, self.instance_id()) {
            return Ok(shell);
        }
        Err(Failure::new(
            Code::ParentNotActive,
            "The calling provider no longer owns an active thread run.",
        ))
    }

    /// The calling chat and the way to write to others: refused for one that runs in modes above
    /// the caller's, also when the user raises them while the call runs.
    pub async fn acts_on(&self, targets: &[&ThreadId]) -> Result<(Shell, Threads), Failure> {
        let shell = self.acts().await?;
        for target in targets {
            if *target == self.thread_id() {
                continue;
            }
            if let Some(target) = self.shell(target).await? {
                within(&shell, &target)?;
            }
        }
        let threads = self
            .mcp
            .threads
            .within(shell.runtime_mode, shell.interaction_mode);
        Ok((shell, threads))
    }

    /// For what belongs to no chat: projects and settings.
    pub async fn acts_on_environment(&self) -> Result<Shell, Failure> {
        let shell = self.acts().await?;
        if has_full_access(&shell) {
            return Ok(shell);
        }
        Err(Failure::denied(
            "Changing projects or environment settings needs a live full-access/default calling thread.",
        ))
    }

    /// For work whose definition picks its own modes, such as a workflow.
    pub async fn acts_for_owner(&self, what: &str) -> Result<Shell, Failure> {
        let shell = self.acts().await?;
        if has_full_access(&shell) {
            return Ok(shell);
        }
        Err(Failure::denied(format!(
            "Only a caller with full-access/default access can {what}, because that work picks its own modes. This caller is limited to {}/{}.",
            shell.runtime_mode, shell.interaction_mode,
        )))
    }

    /// The chat a tool names, or the calling one.
    pub async fn target(&self, id: Option<&ThreadId>) -> Result<Shell, Failure> {
        let id = id.unwrap_or(self.thread_id());
        match self.shell(id).await? {
            Some(shell) => Ok(shell),
            None => Err(self.not_found(id, "The thread was not found.").await),
        }
    }

    /// Says that there is no such chat, and names the one a wrongly copied id meant. The id is
    /// never put right by itself: the caller must name what it acts on.
    pub async fn not_found(&self, id: &ThreadId, message: &str) -> Failure {
        let environment = self.mcp.host.environment_id();
        if id.as_str() == environment.as_str() {
            return Failure::new(
                Code::ThreadNotFound,
                format!(
                    "`{id}` is this environment's id, not a thread id. In `vanish-thread://v2/<environmentId>/<threadId>`, pass the final segment as `threadId`."
                ),
            );
        }
        let link = has_links(id.as_str());
        let candidates = if link {
            linked_threads(id.as_str(), &environment)
        } else {
            candidates(id)
        };
        let found = self
            .read(move |conn| {
                for candidate in candidates {
                    if read::thread_shell(conn, &candidate)?.is_some() {
                        return Ok(Some(candidate));
                    }
                }
                Ok(None)
            })
            .await
            .unwrap_or_default();
        Failure::new(
            Code::ThreadNotFound,
            match found {
                Some(found) if link => {
                    format!("`{id}` is a thread link, not a thread id. Pass `{found}` instead.")
                }
                Some(found) => format!("{message} Did you mean `{found}`?"),
                None => message.to_owned(),
            },
        )
    }

    pub fn project(&self, shell: &Shell, project: Option<&ProjectId>) -> ProjectId {
        project.unwrap_or(&shell.project_id).clone()
    }

    /// The running turn of the caller, which a new task or chat belongs to.
    pub async fn active_run(&self) -> Result<Option<OrchestrationV2Run>, Failure> {
        let id = self.thread_id().clone();
        self.read(move |conn| {
            let mut live = View::new(conn).live_runs(&id)?;
            live.retain(is_active_run);
            Ok(live.pop())
        })
        .await
    }
}

pub(crate) fn has_full_access(shell: &Shell) -> bool {
    shell.runtime_mode == RuntimeMode::FullAccess
        && shell.interaction_mode == ProviderInteractionMode::Default
}

const TASK_PREFIX: &str = "thread:delegated-task:";

fn encoded_task_thread(id: &ThreadId) -> Option<ThreadId> {
    let rest = id.as_str().strip_prefix(TASK_PREFIX)?;
    let encoded = crate::ids::encoded(rest);
    (encoded != rest)
        .then(|| ThreadId::new(format!("{TASK_PREFIX}{encoded}")).ok())
        .flatten()
}

/// The stored id of a task's chat that was copied with its colons decoded. Only for reads.
pub(crate) fn readable_task_thread(id: &ThreadId) -> Option<ThreadId> {
    let rest = id.as_str().strip_prefix(TASK_PREFIX)?;
    (rest.contains(':') && !rest.contains('%'))
        .then(|| encoded_task_thread(id))
        .flatten()
}

fn candidates(id: &ThreadId) -> Vec<ThreadId> {
    let suggested = |id: &ThreadId| {
        let text = id.as_str();
        if text.starts_with(TASK_PREFIX) {
            return encoded_task_thread(id);
        }
        let hash = text.len() == 64
            && text
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        ThreadId::new(format!("mcp:{}{text}", if hash { "launch:" } else { "" })).ok()
    };
    let mut all: Vec<ThreadId> = suggested(id).into_iter().collect();
    // The id of an attached chat, as a message shows it.
    if let Some(attached) = id
        .as_str()
        .strip_prefix("thread_")
        .and_then(|id| ThreadId::new(id).ok())
    {
        let more = suggested(&attached);
        all.push(attached);
        all.extend(more);
    }
    all
}
