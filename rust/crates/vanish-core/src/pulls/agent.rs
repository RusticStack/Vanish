//! What the agents' own shell commands do to pull requests: they link what they created, take the
//! answer of a watch back when they push, and end a pull request without being told so.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use vanish_contracts::{
    OrchestrationV2TurnItemCommandExecution, OrchestrationV2TurnItemStatus as Status, RunId,
    ThreadId, TurnItemId,
};
use vanish_github::pull::PullRef;

use super::links::Chat;
use super::shell::{self, Closures};
use crate::read::tool::command_failed;

/// What an update of a shell command asks for.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Did {
    Created(Vec<(PullRef, String)>),
    Pushed,
    /// It merged or closed one: the thread's pull requests are read again.
    Closed,
}

struct End {
    closed: Closures,
    run_id: Option<RunId>,
    /// It succeeded, and counts until the read it asked for is done.
    done: bool,
}

/// The merge and close commands of each thread, while they matter.
#[derive(Default)]
pub(super) struct Agents {
    ends: Mutex<HashMap<ThreadId, HashMap<TurnItemId, End>>>,
}

fn is_active(status: &Status) -> bool {
    matches!(status, Status::Pending | Status::Running | Status::Waiting)
}

impl Agents {
    fn ends(&self) -> MutexGuard<'_, HashMap<ThreadId, HashMap<TurnItemId, End>>> {
        self.ends.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// An update of a shell command. Every kind of answer but the first comes once, when the
    /// command ends.
    pub(super) fn command(
        &self,
        item: &OrchestrationV2TurnItemCommandExecution,
        chats: &[Chat],
    ) -> Vec<Did> {
        let input = &item.input;
        if !input.contains("gh") && !input.contains("gt") && !input.contains("push") {
            return Vec::new();
        }
        let ended = !is_active(&item.status);
        let mut did = Vec::new();
        if let Some(mut closed) = shell::closed(input) {
            let linked = chats
                .iter()
                .find(|chat| chat.id == item.thread_id)
                .into_iter()
                .flat_map(|chat| &chat.links)
                .map(|link| &link.pull);
            closed.resolve(linked);
            let mut ends = self.ends();
            let commands = ends.entry(item.thread_id.clone()).or_default();
            let known = commands.get(&item.id).is_some_and(|end| end.done);
            if !ended {
                commands.insert(
                    item.id.clone(),
                    End {
                        closed,
                        run_id: item.run_id.clone(),
                        done: false,
                    },
                );
            } else if !known {
                // Some providers report a command that failed as completed.
                let failed = item.status != Status::Completed
                    || command_failed(
                        item.exit_code,
                        item.output_indicates_failure == Some(true),
                        item.output.as_deref(),
                    );
                if failed {
                    commands.remove(&item.id);
                } else {
                    commands.insert(
                        item.id.clone(),
                        End {
                            closed,
                            run_id: item.run_id.clone(),
                            done: true,
                        },
                    );
                }
                did.push(Did::Closed);
            }
            ends.retain(|_, commands| !commands.is_empty());
        }
        if ended {
            let created = shell::created(input, item.output.as_deref().unwrap_or_default());
            if !created.is_empty() {
                did.push(Did::Created(created));
            }
            if shell::pushes(input) {
                did.push(Did::Pushed);
            }
        }
        did
    }

    /// A run can stop before its command reports that it ended.
    pub(super) fn run_ended(&self, thread_id: &ThreadId, run_id: &RunId) {
        let mut ends = self.ends();
        if let Some(commands) = ends.get_mut(thread_id) {
            commands.retain(|_, end| end.done || end.run_id.as_ref() != Some(run_id));
        }
        ends.retain(|_, commands| !commands.is_empty());
    }

    pub(super) fn ended_by_agent(&self, thread_id: &ThreadId, pull: &PullRef) -> bool {
        self.ends()
            .get(thread_id)
            .is_some_and(|commands| commands.values().any(|end| end.closed.covers(pull)))
    }

    /// The commands that ended before a read starts; [`Self::forget`] them once it is done.
    pub(super) fn done(&self) -> Vec<TurnItemId> {
        self.ends()
            .values()
            .flat_map(|commands| commands.iter())
            .filter(|(_, end)| end.done)
            .map(|(id, _)| id.clone())
            .collect()
    }

    pub(super) fn forget(&self, items: &[TurnItemId]) {
        if items.is_empty() {
            return;
        }
        let mut ends = self.ends();
        for commands in ends.values_mut() {
            commands.retain(|id, _| !items.contains(id));
        }
        ends.retain(|_, commands| !commands.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gitea_commands_belong_to_one_thread_and_instance() -> Result<(), serde_json::Error> {
        let agents = Agents::default();
        let url = "https://forge.example:3443/Team/T/Kit/pulls/9";
        let mut item: OrchestrationV2TurnItemCommandExecution =
            serde_json::from_value(serde_json::json!({
                "id": "item:1", "threadId": "thread:1", "runId": "run:1", "nodeId": null,
                "providerThreadId": null, "providerTurnId": null, "nativeItemRef": null,
                "parentItemId": null, "ordinal": 1, "status": "completed", "title": null,
                "startedAt": null, "completedAt": null, "updatedAt": "2026-01-01T00:00:00Z",
                "type": "command_execution", "input": "gt pr create --title fix", "output": url,
                "exitCode": 0,
            }))?;
        let pull = PullRef::new("https://forge.example:3443/Team", "t/kit", 9);
        assert_eq!(
            agents.command(&item, &[]),
            [Did::Created(vec![(pull.clone(), url.to_owned())])]
        );
        item.input = format!("gt pr merge {url} --squash");
        item.output = None;
        item.status = Status::Running;
        assert!(agents.command(&item, &[]).is_empty());
        assert!(agents.ended_by_agent(&item.thread_id, &pull));
        for host in [
            "github.com",
            "https://forge.example:3443/team",
            "https://forge.example/Team",
        ] {
            assert!(!agents.ended_by_agent(&item.thread_id, &PullRef::new(host, "t/kit", 9)));
        }
        let other: ThreadId = serde_json::from_str(r#""thread:2""#)?;
        assert!(!agents.ended_by_agent(&other, &pull));
        item.status = Status::Completed;
        item.exit_code = Some(1);
        assert_eq!(agents.command(&item, &[]), [Did::Closed]);
        assert!(!agents.ended_by_agent(&item.thread_id, &pull));
        item.input = "gt pr close 9 --host https://forge.example:3443/Team --repo T/Kit".to_owned();
        item.exit_code = Some(0);
        assert_eq!(agents.command(&item, &[]), [Did::Closed]);
        assert!(agents.ended_by_agent(&item.thread_id, &pull));
        assert!(!agents.ended_by_agent(&item.thread_id, &PullRef::new(&pull.host, "t/other", 9)));
        agents.forget(&agents.done());
        assert!(!agents.ended_by_agent(&item.thread_id, &pull));
        Ok(())
    }
}
