//! The result of a turn and the lifetime of its provider session are independent.
//! A provider instance or even a provider session id can serve more than one chat.

use vanish_contracts::{
    AgentSession, AgentSessionState as State, OrchestrationV2PendingBackgroundTask as Task,
    OrchestrationV2ProviderGoalStatus as Goal, OrchestrationV2ShellThreadStatus as Status,
    ReleaseSessionInput, ReleaseSessionOutcome, methods,
};

use super::thread::{Standing, Thread};
use crate::{
    ChatKey, ChatSnapshot, Client, Phase, ServerSnapshot, SyncStatus, ThreadShell, composer,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentTone {
    Finished,
    Working,
    Waiting,
    Failed,
    Stopped,
    Unknown,
}

/// The short line at the draft and what its details say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentLine {
    pub tone: AgentTone,
    pub title: &'static str,
    pub detail: String,
    pub explanation: String,
    pub release_after_run: Option<String>,
}

fn current(server: &ServerSnapshot) -> bool {
    server.connection.phase == Phase::Connected
        && server.chats.status == SyncStatus::Live
        && server.chats.error.is_none()
}

fn supports_sessions(server: &ServerSnapshot) -> bool {
    server
        .config
        .as_ref()
        .is_some_and(|c| c.environment.capabilities.agent_sessions)
}

fn attached<'a>(server: &'a ServerSnapshot, shell: &ThreadShell) -> Option<&'a AgentSession> {
    server
        .chats
        .agent_sessions
        .as_ref()?
        .iter()
        .find(|session| {
            session.thread_id == shell.id
                && Some(&session.provider_thread_id) == shell.active_provider_thread_id.as_ref()
        })
}

/// A pull-request watch is the host's own work, independent of the provider session.
pub(super) fn background(shell: &ThreadShell) -> bool {
    shell.running_subagent_count.unwrap_or(0) > 0
        || shell.blocked_on_thread_wait == Some(true)
        || goal(shell)
        || shell.pending_background_tasks.iter().any(|task|
            !matches!(task, Task::Monitor(watch) if watch.task_id.starts_with("pull-request-watch:")))
}

fn goal(shell: &ThreadShell) -> bool {
    shell
        .goal
        .as_ref()
        .and_then(Option::as_ref)
        .is_some_and(|g| g.status == Goal::Active)
}

pub(super) fn release_input(
    server: &ServerSnapshot,
    shell: &ThreadShell,
) -> Option<ReleaseSessionInput> {
    if !current(server)
        || !supports_sessions(server)
        || shell.status != Status::Completed
        || shell.active_run_id.is_some()
        || shell.activity_run_status.flatten().is_some()
        || shell.pending_runtime_request.is_some()
        || shell.latest_run_permission_denied.is_some()
        || background(shell)
    {
        return None;
    }
    let session = attached(server, shell)?;
    if session.state != State::Attached {
        return None;
    }
    Some(ReleaseSessionInput {
        thread_id: shell.id.clone(),
        provider_session_id: session.provider_session_id.clone(),
        provider_thread_id: session.provider_thread_id.clone(),
        latest_run_id: shell.latest_run_id.clone()?,
    })
}

/// The shell and chat arrive independently. Never show a finished state for a new prompt.
#[must_use]
pub fn agent_line(server: &ServerSnapshot, chat: &ChatSnapshot) -> Option<AgentLine> {
    let data = chat.data.as_deref()?;
    if data.runs.is_empty() || chat.status == SyncStatus::Deleted {
        return None;
    }
    let line = |tone, title, detail: &str, message: &str| AgentLine {
        tone,
        title,
        detail: detail.to_owned(),
        explanation: format!("{} · {message}", server.label),
        release_after_run: None,
    };
    if !current(server) || chat.status != SyncStatus::Live {
        let offline = server.connection.phase != Phase::Connected;
        return Some(line(
            AgentTone::Unknown,
            if offline { "Offline" } else { "Syncing" },
            "Status unknown",
            "The saved messages are available. Current activity needs a live connection.",
        ));
    }
    let shell = server.chats.threads.get(&chat.key.thread)?;
    let thread = Thread::new(shell, 0, server.connection.phase, false);
    if !chat.pending.is_empty() {
        return None;
    }
    match thread.standing() {
        Standing::Approval => {
            return Some(line(
                AgentTone::Waiting,
                "Waiting for approval",
                "",
                "Review the request before the agent continues.",
            ));
        }
        Standing::Input | Standing::Action => {
            return Some(line(
                AgentTone::Waiting,
                "Needs your input",
                "",
                "The agent is waiting for you.",
            ));
        }
        _ => {}
    }
    if shell.latest_run_stop_requested == Some(true) && shell.active_run_id.is_some() {
        return Some(line(
            AgentTone::Waiting,
            "Stopping",
            "",
            "Waiting for the provider to confirm the stop.",
        ));
    }
    if let Some(run) = composer::active_run(data) {
        let waiting = shell.blocked_on_thread_wait == Some(true)
            || run.status == vanish_contracts::OrchestrationV2RunStatus::Waiting;
        return Some(if waiting {
            line(
                AgentTone::Waiting,
                "Waiting",
                "",
                "The current turn is still open.",
            )
        } else {
            line(
                AgentTone::Working,
                "Working",
                "",
                "The agent is working on this reply.",
            )
        });
    }
    let run = shell.latest_run_id.as_ref()?;
    if shell.active_run_id.is_some() || !data.runs.contains_key(run.as_str()) {
        return None;
    }
    match shell.status {
        Status::Failed => {
            return Some(line(
                AgentTone::Failed,
                "Failed",
                "",
                "The last reply failed. See the error in the conversation.",
            ));
        }
        Status::Cancelled | Status::Interrupted => {
            return Some(line(
                AgentTone::Stopped,
                "Stopped",
                "",
                "The last turn ended before the reply was complete.",
            ));
        }
        Status::Completed if composer::is_last_answer(data, run.as_str()) => {}
        _ => return None,
    }
    Some(finished(server, shell))
}

fn finished(server: &ServerSnapshot, shell: &ThreadShell) -> AgentLine {
    let mut line = AgentLine {
        tone: AgentTone::Finished,
        title: "Finished",
        detail: String::new(),
        explanation: String::new(),
        release_after_run: None,
    };
    let children = shell.running_subagent_count.unwrap_or(0);
    let known = supports_sessions(server) && server.chats.agent_sessions.is_some();
    let state = attached(server, shell).map(|s| s.state);
    let active = background(shell);
    let confirmed = known
        && shell.active_provider_thread_id.is_some()
        && (state.is_some()
            || !server
                .chats
                .agent_sessions
                .as_ref()
                .is_some_and(|sessions| sessions.iter().any(|a| a.thread_id == shell.id)));
    let (detail, message) = if active {
        line.title = "Reply finished";
        line.tone = AgentTone::Working;
        let commands = shell
            .pending_background_tasks
            .iter()
            .filter(|task| matches!(task, Task::Command(_)))
            .count();
        let detail = match (children, commands) {
            (0, 0) if goal(shell) => "Goal active".to_owned(),
            (0, 0) => "Background work".to_owned(),
            (0, 1) => "1 command running".to_owned(),
            (0, count) => format!("{count} commands running"),
            (1, _) => "1 subagent working".to_owned(),
            (count, _) => format!("{count} subagents working"),
        };
        (
            detail,
            "Work associated with this chat is still open. Check its tasks before releasing the session.",
        )
    } else if !confirmed {
        line.title = "Reply finished";
        (
            String::new(),
            "The reply is saved. The host has not confirmed the provider session status.",
        )
    } else {
        match state {
            Some(State::InUse) => {
                line.title = "Reply finished";
                line.tone = AgentTone::Waiting;
                (
                    "Session in use".into(),
                    "The host is keeping this session for work that may still need it.",
                )
            }
            Some(State::Unknown) => {
                line.tone = AgentTone::Unknown;
                (
                    "Status unknown".into(),
                    "The host could not confirm the provider session status. Your reply is saved.",
                )
            }
            Some(State::Releasing) => (
                "Releasing session…".into(),
                "The host is closing this chat’s provider session. Your messages and draft stay here.",
            ),
            Some(State::Retained) => (
                "Session open".into(),
                "The session is still attached. The provider may need it to continue this conversation.",
            ),
            Some(State::Attached) => {
                line.release_after_run =
                    release_input(server, shell).map(|i| i.latest_run_id.to_string());
                (
                    "Session idle".into(),
                    "The provider is ready for a follow-up and can still use memory. Release keeps your messages and draft. The next reply may take longer to start.",
                )
            }
            None => (
                "Session released".into(),
                "This chat has no provider session attached. Your next message opens one again.",
            ),
        }
    };
    line.detail = detail;
    line.explanation = format!("{} · {message}", server.label);
    if confirmed && !active && matches!(state, Some(State::Attached) | None) {
        line.explanation
            .push_str(memory_note(server, shell, state.is_none()));
    }
    line
}

/// The host reports attachments, not a memory figure or the exit of a shared program.
fn memory_note(server: &ServerSnapshot, shell: &ThreadShell, released: bool) -> &'static str {
    let account = &shell.provider_instance_id;
    let driver = server.config.as_ref().and_then(|config| {
        config
            .providers
            .iter()
            .find(|p| p.instance_id == *account)
            .map(|p| p.driver.as_str())
    });
    let sibling = || {
        server
            .chats
            .agent_sessions
            .iter()
            .flat_map(|all| all.iter())
            .any(|a| {
                a.thread_id != shell.id
                    && !matches!(a.state, State::Unknown | State::Releasing)
                    && server
                        .chats
                        .threads
                        .get(a.thread_id.as_str())
                        .is_some_and(|other| {
                            other.provider_instance_id == *account
                                && other.active_provider_thread_id.as_ref()
                                    == Some(&a.provider_thread_id)
                        })
            })
    };
    match driver {
        Some("codex") if sibling() => {
            " Another chat on this Codex account is still connected. Its shared process can stay in memory."
        }
        Some("codex") if !released => " Codex can share a process across chats on this account.",
        Some("claudeAgent") if released => {
            " The shared Claude Code worker can stay in memory briefly. Other chats and terminals are independent."
        }
        Some("claudeAgent") => {
            " Claude Code uses a separate command-line process for each loaded chat."
        }
        _ if released => " Other chats, shared processes and terminals can still use memory.",
        _ => "",
    }
}

/// Recheck at selection time as well as on the server. No queued retry after a disconnect.
pub async fn release_session(client: &Client, chat: &ChatKey, after: &str) -> Result<(), String> {
    let changed = "This session changed or was already released. Check its current status.";
    let server = client.server(&chat.server).ok_or(changed)?;
    let shell = server.chats.threads.get(&chat.thread).ok_or(changed)?;
    let input = release_input(&server, shell)
        .filter(|i| i.latest_run_id.as_str() == after)
        .ok_or(changed)?;
    let result = client
        .call::<methods::ReleaseSession>(chat.server.clone(), &input)
        .await
        .map_err(|error| composer::error_text(&error))?;
    match result.outcome {
        ReleaseSessionOutcome::Released => Ok(()),
        ReleaseSessionOutcome::Changed => Err(changed.into()),
        ReleaseSessionOutcome::InUse => {
            Err("The session is still in use. Let its work finish first.".into())
        }
        ReleaseSessionOutcome::Unconfirmed => {
            Err("The host could not confirm release. Your messages are saved.".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::sample::{home, with_config};
    use serde_json::json;
    use std::sync::Arc;

    fn example() -> ServerSnapshot {
        let server = home(&[
            ("one", json!({"activeProviderThreadId":"p1"})),
            ("two", json!({"activeProviderThreadId":"p2"})),
        ]);
        let mut server = with_config(server, |config| {
            config["environment"]["capabilities"]["agentSessions"] = true.into()
        });
        server.chats.agent_sessions = Some(Arc::new(vec![AgentSession {
            thread_id: vanish_contracts::ThreadId::new("one").unwrap(),
            provider_session_id: vanish_contracts::ProviderSessionId::new("shared").unwrap(),
            provider_thread_id: vanish_contracts::ProviderThreadId::new("p1").unwrap(),
            state: State::Attached,
        }]));
        server
    }

    #[test]
    fn only_a_current_attachment_can_offer_release() {
        let mut server = example();
        let shell = server.chats.threads["one"].clone();
        let ready = finished(&server, &shell);
        assert_eq!(ready.detail, "Session idle");
        assert_eq!(ready.release_after_run.as_deref(), Some("run"));
        let other = finished(&server, &server.chats.threads["two"]);
        assert_eq!(other.detail, "Session released");
        assert!(other.release_after_run.is_none());
        for state in [
            State::InUse,
            State::Retained,
            State::Unknown,
            State::Releasing,
        ] {
            Arc::make_mut(server.chats.agent_sessions.as_mut().unwrap())[0].state = state;
            let line = finished(&server, &shell);
            assert_ne!(line.detail, "Session released");
            assert!(line.release_after_run.is_none());
        }
        server.chats.agent_sessions = None;
        let unknown = finished(&server, &shell);
        assert_eq!(unknown.title, "Reply finished");
        assert!(unknown.detail.is_empty() && unknown.release_after_run.is_none());
    }

    #[test]
    fn a_released_chat_does_not_claim_its_shared_program_exited() {
        let mut server = example();
        for shell in Arc::make_mut(&mut server.chats.threads).values_mut() {
            Arc::make_mut(shell).provider_instance_id =
                vanish_contracts::ProviderInstanceId::new("codex").unwrap();
        }
        let two = &server.chats.threads["two"];
        assert!(
            finished(&server, two)
                .explanation
                .contains("Another chat on this Codex account")
        );
        Arc::make_mut(server.chats.agent_sessions.as_mut().unwrap())[0].state = State::Unknown;
        assert!(!finished(&server, two).explanation.contains("Another chat"));
    }

    #[test]
    fn stale_lists_and_live_children_protect_a_completed_turn() {
        let mut server = example();
        let mut shell = (*server.chats.threads["one"]).clone();
        server.chats.status = SyncStatus::Cached;
        assert!(release_input(&server, &shell).is_none());
        server.chats.status = SyncStatus::Live;
        server.connection.phase = Phase::Reconnecting;
        assert!(release_input(&server, &shell).is_none());
        server.connection.phase = Phase::Connected;
        shell.running_subagent_count = Some(2);
        let line = finished(&server, &shell);
        assert_eq!(line.detail, "2 subagents working");
        assert!(line.release_after_run.is_none());
        assert!(release_input(&server, &shell).is_none());
        shell.running_subagent_count = None;
        shell.status = Status::Interrupted;
        assert!(release_input(&server, &shell).is_none());
    }
}
