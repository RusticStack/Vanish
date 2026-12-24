//! What to know before the next message, and what can be done about it.

use vanish_contracts::{
    DateTimeUtc, OrchestrationV2ProviderFailureClass as FailureClass,
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2RuntimeRequestStatus as RequestStatus,
    OrchestrationV2ThreadHandoff as Handoff, ServerProviderAuthStatus as Auth,
};

use super::models::{Selection, provider, provider_label, provider_problem};
use super::turn::{active_run, root_failure, stop_request};
use super::words::server_words;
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
    /// Ends the processes of an agent that does not react to a stop.
    ForceStop {
        run: Id,
    },
    Resume,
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
}

impl Action {
    /// The name the screen sends back.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::ForceStop { .. } => "force-stop",
            Self::Resume => "resume",
            Self::AutoResume { .. } => "auto-resume",
            Self::Snooze { .. } => "snooze",
            Self::CancelHandoff { .. } => "cancel-handoff",
        }
    }
}

fn millis(at: &str) -> Option<i64> {
    DateTimeUtc::parse(at).map(|at| at.epoch_millis())
}

/// The agent does not react to a stop.
fn unresponsive(data: &ChatData) -> Option<Notice> {
    let run = active_run(data)?;
    let request = stop_request(data, run.id.as_str())?;
    request.unresponsive_at.as_ref()?;
    let run: Id = run.id.as_str().into();
    Some(Notice {
        id: format!("stop/{run}"),
        tone: Tone::Warning,
        title: "Agent not responding to Stop".to_owned(),
        detail: Detail::Text(
            "It may be short on memory. Force stop kills its processes.".to_owned(),
        ),
        actions: vec![(Action::ForceStop { run }, "Force stop")],
        dismissible: false,
    })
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

/// The chat moves to another machine, or has.
fn handoff(data: &ChatData) -> Option<Notice> {
    let notice = |id: &str, tone, title, detail, actions, dismissible| {
        Some(Notice {
            id: format!("handoff/{id}"),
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
            format!("Moving to {} when this turn ends", pending.label),
            Detail::None,
            vec![(
                Action::CancelHandoff {
                    handoff: pending.handoff_id.clone(),
                },
                "Stay here",
            )],
            false,
        ),
        Handoff::Departing(departing) => notice(
            &departing.handoff_id,
            Tone::Info,
            format!("Moving to {}", departing.label),
            Detail::None,
            Vec::new(),
            false,
        ),
        Handoff::Departed(departed) => notice(
            &departed.handoff_id,
            Tone::Info,
            format!("This chat continues on {}", departed.label),
            Detail::Text("This copy is read-only.".to_owned()),
            Vec::new(),
            false,
        ),
        Handoff::Failed(failed) => notice(
            &failed.handoff_id,
            Tone::Error,
            format!("Could not move to {}", failed.label),
            Detail::Text(server_words(&failed.last_error)),
            Vec::new(),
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
            Detail::Text("Turn it on in the settings, or choose another model.".to_owned()),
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
    Some(Notice {
        id: format!("account/{}", selection.instance),
        tone: Tone::Warning,
        title,
        detail,
        actions: Vec::new(),
        dismissible: true,
    })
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
        found.extend(unresponsive(data));
        if let Some((notice, at)) = usage_limit(data, now) {
            found.push(notice);
            next = at;
        }
        found.extend(handoff(data));
    }
    if let (Some(config), Some(selection)) = (config, selection) {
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
        Some(Handoff::Departing(departing)) => Some(format!("Moving to {}", departing.label)),
        Some(Handoff::Departed(departed)) => {
            Some(format!("This chat continues on {}", departed.label))
        }
        _ => None,
    }
}
