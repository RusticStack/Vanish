//! Usage-limit recovery (`UsageLimitRecoveryWorker.ts`): records the reset on a stopped thread,
//! and sends "Continue where you left off." once it passed. The candidates and the wake time come
//! from rows ([`crate::decide::limit_recovery`]).

use std::time::Duration;

use serde_json::json;
use vanish_contracts::{DateTimeUtc, OrchestrationV2Command, ThreadId};

use super::{Reactors, after, warned};
use crate::decide::items::TurnItemExt as _;
use crate::decide::limit_recovery::{self, CANDIDATES, Options, Step};
use crate::dispatch::CommandSink as _;
use crate::model::{Command, DomainEvent, Error, EventExt as _};

/// How long the recovery rests after it did something, doubling while it goes on to.
const REST: Duration = Duration::from_secs(5);
const LONGEST_REST: Duration = Duration::from_secs(5 * 60);

/// When the recovery looks at the stopped threads.
#[derive(Default)]
pub(super) struct Recovery {
    /// A reset, a thread or a setting may have changed since the last look.
    changed: bool,
    /// The next reset or end of a snooze.
    wake: Option<DateTimeUtc>,
    /// No look before this. What a look does changes threads, which asks for the next one: two
    /// that disagree about a thread must not chase each other.
    rests_until: Option<DateTimeUtc>,
    /// Looks in a row that did something, or failed.
    busy: u32,
}

impl Recovery {
    pub(super) fn look_again(&mut self) {
        self.changed = true;
    }

    /// Whether the event can make a thread a candidate or change what is done with it.
    pub(super) fn follow(&mut self, event: &DomainEvent) {
        let kind = event.event_type();
        self.changed |= match event {
            DomainEvent::TurnItemUpdated(event) => event.payload.item_type() == "error",
            DomainEvent::ThreadVisitRecorded(_) => false,
            _ => {
                kind.starts_with("thread.")
                    || kind.starts_with("provider-session.")
                    || matches!(
                        kind,
                        "run.created" | "run.updated" | "runtime-request.updated"
                    )
            }
        };
    }

    /// When to look, if anything asks for it.
    pub(super) fn due(&self) -> Option<DateTimeUtc> {
        if self.changed {
            Some(self.rests_until.unwrap_or_default())
        } else {
            self.wake
        }
    }

    /// Whether the time for a look has come; the caller then looks.
    fn take(&mut self, now: DateTimeUtc) -> bool {
        let due = self.due().is_some_and(|at| at <= now);
        if due {
            self.changed = false;
            self.wake = None;
        }
        due
    }
}

/// What a look at the stopped threads found.
struct Look {
    acted: bool,
    /// The next reset or end of a snooze.
    wake: Option<DateTimeUtc>,
}

impl Reactors {
    /// Does what is due now, if it is time to look.
    pub(super) async fn recover_limits(&self, recovery: &mut Recovery) {
        let now = self.env.clock.now();
        if !recovery.take(now) {
            return;
        }
        match warned("usage-limit recovery", self.limit_sweep(now).await) {
            Some(Look { acted: false, wake }) => {
                recovery.busy = 0;
                recovery.rests_until = None;
                recovery.wake = wake;
            }
            // What was done, or could not be, is looked at once more.
            _ => {
                let rest = REST * (1 << recovery.busy.min(6));
                recovery.busy = recovery.busy.saturating_add(1);
                recovery.rests_until = Some(after(now, rest.min(LONGEST_REST)));
                recovery.changed = true;
            }
        }
    }

    async fn limit_sweep(&self, now: DateTimeUtc) -> Result<Look, Error> {
        let settings = self.env.settings.settings();
        let options = Options {
            auto_resume: settings.auto_resume_limited_threads,
            snooze: settings.snooze_limited_threads,
            include_pending_resumes: false,
        };
        let (steps, wake) = self
            .env
            .store
            .read(move |conn| {
                let mut statement = conn.prepare_cached(CANDIDATES)?;
                let ids = statement
                    .query_map([], |row| row.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                let mut steps = Vec::new();
                for id in ids {
                    let Ok(thread_id) = ThreadId::new(id) else {
                        continue;
                    };
                    let Some(candidate) =
                        limit_recovery::candidate(conn, &thread_id, options, now)?
                    else {
                        continue;
                    };
                    if let Some(step) =
                        limit_recovery::step(&candidate, options.auto_resume, options.snooze, now)
                    {
                        steps.push((candidate, step));
                    }
                }
                Ok((steps, limit_recovery::wake_at(conn, now)?))
            })
            .await?;
        let mut acted = false;
        for (candidate, step) in steps {
            match self.recover(&candidate, step).await {
                // Asking again gets the same answer until the thread changes.
                Err(Error::CommandPreviouslyRejected { .. }) => {}
                done => {
                    acted = true;
                    warned("usage-limit recovery", done);
                }
            }
        }
        Ok(Look { acted, wake })
    }

    async fn recover(
        &self,
        candidate: &limit_recovery::Candidate,
        step: Step,
    ) -> Result<(), Error> {
        let thread_id = &candidate.thread.id;
        match step {
            Step::Arm {
                command_id,
                recovery,
            } => {
                self.dispatcher
                    .arm_limit_recovery(command_id, thread_id, recovery)
                    .await
            }
            Step::Resume {
                command_id,
                request_id,
            } => {
                let mut command = json!({
                    "type": "message.dispatch",
                    "commandId": command_id,
                    "messageId": command_id,
                    "threadId": thread_id,
                    "usageLimitContinuationOfRunId": candidate.run.id,
                    "text": "Continue where you left off.",
                    "attachments": [],
                    "dispatchMode": { "type": "start_immediately" },
                    "createdBy": "agent",
                    "creationSource": "server",
                });
                if let Some(request_id) = request_id {
                    command["usageLimitRecoveryRequestId"] = json!(request_id);
                }
                self.client(command).await
            }
        }
    }

    /// Sends a command as a client would.
    pub(super) async fn client(&self, command: serde_json::Value) -> Result<(), Error> {
        let command: OrchestrationV2Command =
            serde_json::from_value(command).map_err(|error| Error::StoredRecord {
                table: "outbox",
                cause: error.to_string(),
            })?;
        self.dispatcher
            .dispatch(Command::Client(Box::new(command)))
            .await?;
        Ok(())
    }
}
