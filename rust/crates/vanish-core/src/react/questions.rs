//! A delegated task's question to its parent (`DelegatedTaskQuestionReactor.ts`): the parent is
//! told once, and the wake is withdrawn when the question is no longer open. The ids come from
//! the question, so a repeated reaction writes nothing twice.

use std::collections::BTreeSet;

use serde_json::json;
use vanish_contracts::{
    NodeId, OrchestrationV2ExecutionNode, OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2RuntimeRequest, OrchestrationV2RuntimeRequestResponseCapability as Capability,
    OrchestrationV2Subagent, OrchestrationV2SubagentOrigin,
    OrchestrationV2TurnItemStatus as ItemStatus, RuntimeRequestId, ThreadId,
};

use super::Reactors;
use crate::model::Error;

/// The longest a task's name gets in the summary.
const LABEL_LENGTH: usize = 80;

fn message_id(parent_id: &ThreadId, request_id: &RuntimeRequestId) -> String {
    format!(
        "message:delegated-task-question:{}:{}",
        parent_id.as_str(),
        request_id.as_str()
    )
}

impl Reactors {
    pub(super) async fn question_changed(
        &self,
        child_id: &ThreadId,
        request: &OrchestrationV2RuntimeRequest,
    ) -> Result<(), Error> {
        if request.kind.as_str() != "user_input" {
            return Ok(());
        }
        let id = child_id.clone();
        let request_id = request.id.clone();
        let found = self
            .view(move |view| {
                let Some(child) = view.thread(&id)? else {
                    return Ok(None);
                };
                let Some(parent_id) = child.lineage.parent_thread_id.clone() else {
                    return Ok(None);
                };
                let request =
                    view.record::<OrchestrationV2RuntimeRequest>("request", request_id.as_str())?;
                let Some(request) = request.filter(|request| request.status.as_str() == "pending")
                else {
                    return Ok(Some((parent_id, None)));
                };
                let runs = view.runs(&id)?;
                let node =
                    view.record::<OrchestrationV2ExecutionNode>("node", request.node_id.as_str())?;
                let run = node
                    .and_then(|node| node.run_id)
                    .and_then(|run_id| runs.iter().find(|run| run.id == run_id))
                    .or_else(|| runs.iter().max_by_key(|run| run.ordinal));
                let task_id = run
                    .and_then(|run| run.delegated_task_id.clone())
                    .or_else(|| match &child.forked_from {
                        Some(vanish_contracts::OrchestrationV2AppThreadForkedFrom::Node(node)) => {
                            Some(node.node_id.clone())
                        }
                        _ => None,
                    });
                let task = match task_id {
                    Some(task_id) => view.subagent(&task_id)?.filter(|task| {
                        task.thread_id == parent_id
                            && task.origin == OrchestrationV2SubagentOrigin::AppOwned
                    }),
                    None => None,
                };
                let Some(task) = task else {
                    return Ok(None);
                };
                let parent_open = view.thread(&parent_id)?.is_some_and(|parent| {
                    parent.archived_at.is_none() && parent.deleted_at.is_none()
                });
                // A blocking delegate_task wait delivers the question itself.
                let waited_for = is_settled_only(&task)
                    && matches!(request.response_capability, Capability::Live(_))
                    && match &task.run_id {
                        Some(run_id) => view.run(&parent_id, run_id)?.is_some_and(|run| {
                            matches!(
                                run.status,
                                RunStatus::Preparing | RunStatus::Starting | RunStatus::Running
                            )
                        }),
                        None => false,
                    };
                Ok((parent_open && !waited_for).then_some((parent_id, Some((task, request)))))
            })
            .await?;
        match found {
            Some((parent_id, Some((task, request)))) => {
                self.tell_parent(&parent_id, &task, &request).await
            }
            Some((parent_id, None)) => {
                self.withdraw(&parent_id, [request.id.clone()].into_iter().collect())
                    .await
            }
            None => Ok(()),
        }
    }

    /// A parent that stopped waiting is told of the questions its tasks still hold, and a task
    /// that ended takes its questions back.
    pub(super) async fn task_changed(
        &self,
        parent_id: &ThreadId,
        task: &OrchestrationV2Subagent,
    ) -> Result<(), Error> {
        let ended = matches!(
            task.status,
            ItemStatus::Completed
                | ItemStatus::Failed
                | ItemStatus::Cancelled
                | ItemStatus::Interrupted
        );
        let (Some(child_id), true) = (&task.child_thread_id, ended) else {
            return Ok(());
        };
        if task.origin != OrchestrationV2SubagentOrigin::AppOwned {
            return Ok(());
        }
        let child_id = child_id.clone();
        let task_id = task.id.clone();
        let questions = self
            .view(move |view| {
                let requests: Vec<OrchestrationV2RuntimeRequest> = view.bodies(
                    "records",
                    "SELECT body FROM records WHERE thread_id = ?1 AND kind = 'request'
                       AND json_extract(body, '$.kind') = 'user_input'",
                    [child_id.as_str()],
                )?;
                if requests.is_empty() {
                    return Ok(BTreeSet::new());
                }
                let first: Option<NodeId> = view.thread(&child_id)?.and_then(|child| match &child
                    .forked_from
                {
                    Some(vanish_contracts::OrchestrationV2AppThreadForkedFrom::Node(node)) => {
                        Some(node.node_id.clone())
                    }
                    _ => None,
                });
                let runs: BTreeSet<_> = view
                    .runs(&child_id)?
                    .iter()
                    .filter(|run| {
                        run.delegated_task_id.as_ref() == Some(&task_id)
                            || (run.delegated_task_id.is_none() && first.as_ref() == Some(&task_id))
                    })
                    .map(|run| run.id.clone())
                    .collect();
                let mut asked = BTreeSet::new();
                for request in requests {
                    let node = view
                        .record::<OrchestrationV2ExecutionNode>("node", request.node_id.as_str())?;
                    if node
                        .and_then(|node| node.run_id)
                        .is_some_and(|run_id| runs.contains(&run_id))
                    {
                        asked.insert(request.id);
                    }
                }
                Ok(asked)
            })
            .await?;
        self.withdraw(parent_id, questions).await
    }

    /// The questions its `settled_only` tasks hold, once a turn of the parent ended.
    pub(super) async fn catch_up_questions(
        &self,
        parent_id: &ThreadId,
        run_id: &vanish_contracts::RunId,
    ) -> Result<(), Error> {
        let parent = parent_id.clone();
        let run_id = run_id.clone();
        let asked = self
            .view(move |view| {
                if view.thread(&parent)?.is_none_or(|thread| {
                    thread.archived_at.is_some() || thread.deleted_at.is_some()
                }) {
                    return Ok(Vec::new());
                }
                let mut asked = Vec::new();
                for task in view.run_subagents(&parent, &run_id)? {
                    let open = matches!(
                        task.status,
                        ItemStatus::Idle
                            | ItemStatus::Pending
                            | ItemStatus::Running
                            | ItemStatus::Waiting
                    );
                    let disposed = task
                        .completion_delivery
                        .as_ref()
                        .is_some_and(|delivery| delivery.state.as_str() == "disposed");
                    let Some(child_id) = &task.child_thread_id else {
                        continue;
                    };
                    if !open
                        || disposed
                        || task.origin != OrchestrationV2SubagentOrigin::AppOwned
                        || !is_settled_only(&task)
                    {
                        continue;
                    }
                    let requests: Vec<OrchestrationV2RuntimeRequest> = view.bodies(
                        "records",
                        "SELECT body FROM records
                         WHERE thread_id = ?1 AND kind = 'request' AND status = 'pending'",
                        [child_id.as_str()],
                    )?;
                    asked.extend(
                        requests
                            .into_iter()
                            .filter(|request| {
                                request.kind.as_str() == "user_input"
                                    && matches!(request.response_capability, Capability::Live(_))
                            })
                            .map(|request| (task.clone(), request)),
                    );
                }
                Ok(asked)
            })
            .await?;
        for (task, request) in asked {
            self.tell_parent(parent_id, &task, &request).await?;
        }
        Ok(())
    }

    async fn tell_parent(
        &self,
        parent_id: &ThreadId,
        task: &OrchestrationV2Subagent,
        request: &OrchestrationV2RuntimeRequest,
    ) -> Result<(), Error> {
        let Some(child_id) = &task.child_thread_id else {
            return Ok(());
        };
        let name = task
            .title
            .as_deref()
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .unwrap_or(&task.prompt);
        let label = crate::decide::text::collapse_whitespace(name);
        let label = crate::decide::text::grapheme_prefix(&label, LABEL_LENGTH);
        let summary = if label.is_empty() {
            "Delegated task has a question".to_owned()
        } else {
            format!("Delegated task \"{label}\" has a question")
        };
        let task_id = task.id.as_str();
        let situation = if matches!(request.response_capability, Capability::Message(_)) {
            format!("Delegated task {task_id} asked a question and is still working.")
        } else {
            format!(
                "Delegated task {task_id} is blocked on a question and cannot continue until it is answered."
            )
        };
        let key = format!("{}:{}", parent_id.as_str(), request.id.as_str());
        self.client(json!({
            "type": "message.dispatch",
            "commandId": format!("server:delegated-task-question:{key}"),
            "threadId": parent_id,
            "messageId": message_id(parent_id, &request.id),
            "text": format!(
                "{situation} Read it with vanish_pending_request action read, threadId {}, and requestId {}. Answer it with action respond when the answer follows from the task or the user's instructions; otherwise ask the user, then answer it. If it is no longer pending, it was answered or dismissed.",
                child_id.as_str(),
                request.id.as_str()
            ),
            "notification": {
                "source": { "kind": "delegated_task", "taskIds": [task.id], "childThreadId": child_id },
                "outcome": "updated",
                "summary": summary,
            },
            "attachments": [],
            "dispatchMode": { "type": "queue_after_active" },
            "createdBy": "agent",
            "creationSource": "server",
        }))
        .await
    }

    /// Cancels the queued wakes of questions that are closed.
    pub(super) async fn withdraw(
        &self,
        parent_id: &ThreadId,
        requests: BTreeSet<RuntimeRequestId>,
    ) -> Result<(), Error> {
        if requests.is_empty() {
            return Ok(());
        }
        let parent = parent_id.clone();
        let queued = self
            .view(move |view| Ok(view.run_window(&parent, &[])?))
            .await?;
        for request_id in requests {
            let wake = message_id(parent_id, &request_id);
            let Some(run) = queued.iter().find(|run| {
                run.status == RunStatus::Queued && run.user_message_id.as_str() == wake
            }) else {
                continue;
            };
            let key = format!("{}:{}", parent_id.as_str(), request_id.as_str());
            self.client(json!({
                "type": "queued-run.cancel",
                "commandId": format!("server:delegated-task-question-cancel:{key}"),
                "threadId": parent_id,
                "runId": run.id,
            }))
            .await?;
        }
        Ok(())
    }
}

fn is_settled_only(task: &OrchestrationV2Subagent) -> bool {
    task.completion_wake
        .is_some_and(|wake| wake.as_str() == "settled_only")
}
