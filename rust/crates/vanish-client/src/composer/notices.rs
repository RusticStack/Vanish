//! What to know before the next message, and what can be done about it.

use vanish_contracts::{
    DateTimeUtc, OrchestrationV2ProviderFailureClass as FailureClass,
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2RuntimeRequestStatus as RequestStatus,
    OrchestrationV2ThreadHandoff as Handoff, OrchestrationV2ThreadHandoffStep as MoveStep,
    ServerProviderAuthStatus as Auth,
};

use super::models::{Selection, limited_until, provider, provider_label, provider_problem};
use super::turn::{active_run, resumable_run, root_failure};
use crate::chat::ChatData;
use crate::{Id, ServerConfig, SyncStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Info,
    Warning,
    Error,
}

/// The second line of a notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Detail {
    None,
    Text(String),
    /// A point in time after some words, in the user's own clock: `Resets 14:00`.
    Time {
        before: &'static str,
        at: i64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub id: String,
    pub tone: Tone,
    pub title: String,
    pub detail: Detail,
    pub actions: Vec<(Action, &'static str)>,
    pub dismissible: bool,
}

/// What a notice offers to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Resume,
    RetryImport,
    /// Lets the server go on by itself when the limit resets.
    AutoResume {
        run: Id,
        reset_at: String,
        on: bool,
    },
    /// Puts the chat out of sight until then.
    Snooze {
        run: Id,
        reset_at: String,
        on: bool,
    },
    CancelHandoff {
        handoff: String,
    },
    /// Opens the chat where it went on. The screen does it.
    OpenMoved,
    /// Asks again where the chat should go on. The screen does it.
    MoveAgain,
    /// Shows the accounts of the server. The screen does it.
    SetUp,
    /// Looks at the program of an account again.
    CheckAgain {
        instance: String,
    },
}

impl Action {
    /// The name the screen sends back.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::Resume => "resume",
            Self::RetryImport => "retry-import",
            Self::AutoResume { .. } => "auto-resume",
            Self::Snooze { .. } => "snooze",
            Self::CancelHandoff { .. } => "cancel-handoff",
            Self::OpenMoved => "open-moved",
            Self::MoveAgain => "move-again",
            Self::SetUp => "set-up",
            Self::CheckAgain { .. } => "check-again",
        }
    }
}

fn millis(at: &str) -> Option<i64> {
    DateTimeUtc::parse(at).map(|at| at.epoch_millis())
}

/// The last turn ended at a limit of the account.
fn usage_limit(data: &ChatData, now: i64) -> Option<(Notice, Option<i64>)> {
    if active_run(data).is_some() {
        return None;
    }
    let run = data
        .runs
        .values()
        .rev()
        .find(|run| !matches!(run.status, RunStatus::Queued | RunStatus::RolledBack))?;
    let failure = root_failure(data, run).filter(|failure| {
        run.status == RunStatus::Failed && failure.class == FailureClass::UsageLimit
    })?;
    let id: Id = run.id.as_str().into();
    let stopped = run.completed_at.map_or(0, |at| at.epoch_millis());
    let reset = failure.reset_at.clone().flatten();
    let reset = reset.and_then(|text| Some((millis(&text)?, text)));
    let mut notice = Notice {
        id: format!("limit/{id}"),
        tone: Tone::Warning,
        title: "Usage limit reached".to_owned(),
        detail: Detail::Text("When it resets is not known. Try again later.".to_owned()),
        actions: Vec::new(),
        dismissible: true,
    };
    let Some((at, reset_at)) = reset else {
        return Some((notice, None));
    };
    let passed = at <= now;
    let thread = &data.thread;
    let recovery = thread
        .limit_recovery
        .iter()
        .flatten()
        .find(|recovery| recovery.run_id == run.id && recovery.reset_at == reset_at);
    let resumes = recovery.is_some_and(|recovery| recovery.auto_resume);
    let snoozed = !passed
        && recovery.is_some_and(|recovery| recovery.snooze == Some(true))
        && thread
            .snoozed_until
            .flatten()
            .map(|until| until.epoch_millis())
            == Some(at);
    notice.detail = Detail::Time {
        before: match (resumes, passed) {
            (true, false) => "Resumes",
            (_, true) => "Reset",
            _ => "Resets",
        },
        at,
    };
    let waits = data
        .runtime_requests
        .values()
        .any(|request| request.status == RequestStatus::Pending);
    // The server takes no plan for a chat that waits for the user.
    if !waits && at > stopped {
        if passed {
            notice.actions.push((Action::Resume, "Resume now"));
        } else {
            notice.actions.push((
                Action::AutoResume {
                    run: id.clone(),
                    reset_at: reset_at.clone(),
                    on: !resumes,
                },
                if resumes {
                    "Cancel auto-resume"
                } else {
                    "Resume at reset"
                },
            ));
            notice.actions.push((
                Action::Snooze {
                    run: id,
                    reset_at,
                    on: !snoozed,
                },
                if snoozed {
                    "Wake now"
                } else {
                    "Snooze until reset"
                },
            ));
        }
    }
    Some((notice, (!passed).then_some(at)))
}

/// Moving the checkout, accepting an instruction and starting a provider are separate steps.
fn incoming(data: &ChatData) -> Option<Notice> {
    let thread = &data.thread;
    if !thread.id.as_str().starts_with("thread:import:") || thread.handoff.is_some() {
        return None;
    }
    let mut notice = Notice {
        id: format!("import/{}", thread.id),
        tone: Tone::Info,
        title: "Imported".to_owned(),
        detail: Detail::None,
        actions: Vec::new(),
        dismissible: false,
    };
    if let Some(Some(pending)) = &thread.imported_turn {
        if let Some(problem) = &pending.problem {
            notice.title = "Imported · Needs attention".to_owned();
            notice.tone = Tone::Warning;
            let reason = if pending
                .target
                .as_ref()
                .is_some_and(|target| target.identity.is_some())
                && pending.worktree_path.is_some()
                && pending.worktree_path == thread.worktree_path
            {
                notice
                    .actions
                    .push((Action::RetryImport, "Retry first turn"));
                problem.as_str()
            } else {
                "Review the account and folder, then send a new instruction."
            };
            notice.detail = Detail::Text(format!("{reason}\n\n{}", pending.text));
        } else {
            notice.detail =
                Detail::Text("Waiting for this computer to accept the first turn.".to_owned());
        }
        return Some(notice);
    }
    let run = data.runs.values().next_back()?;
    if run.import_destination.is_none()
        && run.user_message_id.as_str().strip_suffix(":continue") != Some(thread.id.as_str())
    {
        return None;
    }
    notice.title = match run.status {
        RunStatus::Queued | RunStatus::Preparing | RunStatus::Starting => "First turn queued",
        RunStatus::Running => "First turn running",
        RunStatus::Waiting => "First turn needs attention",
        RunStatus::Failed => {
            notice.tone = Tone::Warning;
            notice.detail = root_failure(data, run).map_or_else(
                || Detail::Text("Check the provider and resume the turn when ready.".to_owned()),
                |failure| Detail::Text(failure.message.clone()),
            );
            if resumable_run(data).is_some() {
                notice.actions.push((Action::Resume, "Resume"));
            }
            "First turn needs attention"
        }
        _ => return None,
    }
    .to_owned();
    notice.dismissible = true;
    notice.id.push_str(&notice.title);
    Some(notice)
}

/// How the id of a notice about a move begins. The id of the move follows.
pub(super) const MOVE_NOTICE: &str = "handoff/";

/// The chat moves to another machine, or has.
fn handoff(data: &ChatData) -> Option<Notice> {
    let notice = |id: &str, tone, title, detail, actions, dismissible| {
        Some(Notice {
            id: format!("{MOVE_NOTICE}{id}"),
            tone,
            title,
            detail,
            actions,
            dismissible,
        })
    };
    match data.thread.handoff.as_ref()? {
        Handoff::Pending(pending) => notice(
            &pending.handoff_id,
            Tone::Info,
            if pending.stop_first {
                format!(
                    "Waiting for the agent to stop before moving to {}",
                    pending.label
                )
            } else {
                format!("Moving to {} when this turn ends", pending.label)
            },
            Detail::Text("Sending another instruction cancels this move.".to_owned()),
            vec![(
                Action::CancelHandoff {
                    handoff: pending.handoff_id.clone(),
                },
                "Cancel move",
            )],
            false,
        ),
        Handoff::Departing(departing) if departing.cancel_requested.is_some() => notice(
            &departing.handoff_id,
            Tone::Warning,
            format!("Cancellation pending on {}", departing.label),
            Detail::Text(format!(
                "This chat stays read-only until {} confirms where it can continue. Reconnect that computer and update Vanish there if needed.",
                departing.label
            )),
            vec![(
                Action::CancelHandoff {
                    handoff: departing.handoff_id.clone(),
                },
                "Check again",
            )],
            false,
        ),
        Handoff::Departing(departing) => notice(
            &departing.handoff_id,
            Tone::Info,
            format!("Moving to {}", departing.label),
            match departing.step {
                None => Detail::None,
                Some(step) => Detail::Text(match step {
                    MoveStep::Packing => "Collecting its files and changes.".to_owned(),
                    MoveStep::Sending => "Sending its files and changes.".to_owned(),
                    MoveStep::Arriving => format!("Setting it up on {}.", departing.label),
                    MoveStep::Waiting if departing.confirming_import.is_none() => {
                        format!(
                            "Waiting for connection to {}. Reconnect it or cancel the move.",
                            departing.label
                        )
                    }
                    MoveStep::Waiting => {
                        format!(
                            "Waiting for {} to confirm. This copy stays read-only.",
                            departing.label
                        )
                    }
                }),
            },
            vec![(
                Action::CancelHandoff {
                    handoff: departing.handoff_id.clone(),
                },
                "Stay here",
            )],
            false,
        ),
        Handoff::Departed(departed) => notice(
            &departed.handoff_id,
            Tone::Info,
            format!("Moved to {}", departed.label),
            Detail::Text(
                "This copy is read-only. Check the first turn on the destination.".to_owned(),
            ),
            vec![(Action::OpenMoved, "Open it there")],
            false,
        ),
        Handoff::Failed(failed) => notice(
            &failed.handoff_id,
            Tone::Error,
            format!("Move to {} needs attention", failed.label),
            Detail::Text(failed.last_error.clone()),
            if data.runs.values().next_back().is_some_and(|run| {
                matches!(
                    run.status,
                    RunStatus::Queued
                        | RunStatus::Preparing
                        | RunStatus::Starting
                        | RunStatus::Running
                        | RunStatus::Waiting
                )
            }) {
                vec![]
            } else {
                vec![(Action::MoveAgain, "Try again")]
            },
            true,
        ),
    }
}

/// The chosen account cannot work now.
fn account(config: &ServerConfig, selection: &Selection, computer: &str) -> Option<Notice> {
    let provider = provider(config, &selection.instance)?;
    let problem = provider_problem(provider)?;
    let label = provider_label(provider);
    let (title, detail) = if !provider.enabled {
        (
            format!("{label} is turned off on {computer}"),
            Detail::Text("Turn it on, or choose another model.".to_owned()),
        )
    } else if !provider.installed {
        (
            format!("{label} is not installed on {computer}"),
            Detail::Text("Install it there, or choose another model.".to_owned()),
        )
    } else if provider.auth.status == Auth::Unauthenticated {
        (
            format!("{label} is not signed in on {computer}"),
            Detail::Text("Sign in to use it here, or choose another model.".to_owned()),
        )
    } else {
        (
            format!("{label} is not available on {computer}"),
            Detail::Text(problem),
        )
    };
    let mut actions = vec![(Action::SetUp, "Set up")];
    if provider.enabled {
        let instance = selection.instance.clone();
        actions.push((Action::CheckAgain { instance }, "Check again"));
    }
    Some(Notice {
        id: format!("account/{}", selection.instance),
        tone: Tone::Warning,
        title,
        detail,
        actions,
        dismissible: true,
    })
}

/// The chosen account has no usage left. The chat keeps it: only the user takes another one.
fn account_limit(config: &ServerConfig, selection: &Selection, now: i64) -> Option<(Notice, i64)> {
    let provider = provider(config, &selection.instance)?;
    let at = limited_until(provider, now)?;
    let notice = Notice {
        id: format!("account-limit/{}/{at}", selection.instance),
        tone: Tone::Warning,
        title: format!("{} has reached its usage limit", provider_label(provider)),
        detail: Detail::Time {
            before: "Resets",
            at,
        },
        actions: Vec::new(),
        dismissible: true,
    };
    Some((notice, at))
}

/// Everything to know at `now`, and when it reads differently although nothing happened.
#[must_use]
pub fn notices(
    data: Option<&ChatData>,
    config: Option<&ServerConfig>,
    selection: Option<&Selection>,
    computer: &str,
    now: i64,
) -> (Vec<Notice>, Option<i64>) {
    let mut found = Vec::new();
    let mut next = None;
    if let Some(data) = data {
        if let Some((notice, at)) = usage_limit(data, now) {
            found.push(notice);
            next = at;
        }
        found.extend(handoff(data));
        found.extend(incoming(data));
    }
    if let (Some(config), Some(selection)) = (config, selection) {
        // The turn that ended at the limit says it already, unless it was another account's.
        let told = next.is_some()
            && data.is_some_and(|data| {
                data.thread.model_selection.instance_id.as_str() == selection.instance
            });
        if !told && let Some((notice, at)) = account_limit(config, selection, now) {
            found.push(notice);
            next = Some(next.map_or(at, |next| next.min(at)));
        }
        found.extend(account(config, selection, computer));
    }
    (found, next)
}

/// Why nothing can be sent to a chat now.
#[must_use]
pub fn blocked(status: SyncStatus, data: Option<&ChatData>) -> Option<String> {
    if status == SyncStatus::Deleted {
        return Some("This chat was deleted".to_owned());
    }
    let Some(data) = data else {
        return Some("Messages loading".to_owned());
    };
    match data.thread.handoff.as_ref() {
        Some(Handoff::Departing(departing)) if departing.cancel_requested.is_some() => Some(
            format!("Waiting for {} to confirm cancellation", departing.label),
        ),
        Some(Handoff::Departing(departing)) => Some(format!("Moving to {}", departing.label)),
        Some(Handoff::Departed(departed)) => Some(format!("This chat moved to {}", departed.label)),
        _ => None,
    }
}
