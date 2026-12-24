//! Usage-limit recovery (`UsageLimitRecoveryWorker.ts`): records the reset on a stopped thread,
//! and sends "Continue where you left off." once it passed. The candidates and the wake time come
//! from rows ([`crate::decide::limit_recovery`]).

use serde_json::json;
use vanish_contracts::{DateTimeUtc, OrchestrationV2Command, ThreadId};

use super::{Reactors, warned};
use crate::decide::limit_recovery::{self, CANDIDATES, Options, Step};
use crate::dispatch::CommandSink as _;
use crate::model::{Command, Error, IdRequest};
use crate::store::reads;

impl Reactors {
    /// Does what is due now and returns when to look again.
    pub(super) async fn limit_sweep(&self) -> Result<Option<DateTimeUtc>, Error> {
        let settings = self.env.settings.settings();
        let options = Options {
            auto_resume: settings.auto_resume_limited_threads,
            snooze: settings.snooze_limited_threads,
            include_pending_resumes: false,
        };
        let now = self.env.clock.now();
        let steps = self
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
                Ok(steps)
            })
            .await?;
        for (candidate, step) in steps {
            warned("usage-limit recovery", self.recover(&candidate, step).await);
        }
        self.env
            .store
            .read(move |conn| limit_recovery::wake_at(conn, now))
            .await
    }

    async fn recover(
        &self,
        candidate: &limit_recovery::Candidate,
        step: Step,
    ) -> Result<(), Error> {
        let thread_id = candidate.thread.id.clone();
        match step {
            Step::Arm {
                command_id,
                mut recovery,
            } => {
                // Stop or an explicit choice can have committed since the candidate was read.
                let armed = candidate
                    .thread
                    .limit_recovery
                    .as_ref()
                    .and_then(Option::as_ref);
                if armed.is_some_and(|armed| {
                    armed.run_id == recovery.run_id && armed.reset_at == recovery.reset_at
                }) {
                    return Ok(());
                }
                // An automatic arm never shortens a snooze the user chose.
                let snoozed_until = candidate.thread.snoozed_until.flatten();
                let keeps_snooze = snoozed_until
                    .zip(DateTimeUtc::parse(&recovery.reset_at))
                    .is_some_and(|(until, reset)| until > reset);
                if keeps_snooze {
                    recovery.snooze = Some(false);
                }
                let run_id = recovery.run_id.clone();
                let check_id = command_id.clone();
                let check_thread = thread_id.clone();
                let (used, stopped) = self
                    .view(move |view| {
                        Ok((
                            reads::receipt(view.conn(), &check_id)?.is_some(),
                            view.stop_reached(&check_thread, &run_id)?,
                        ))
                    })
                    .await?;
                // A used id cannot restore an arm an earlier settlement rejected or cleared.
                let command_id = if used {
                    super::command_id(self.env.ids.allocate(IdRequest::Command {
                        fixture_name: "usage-limit-recovery",
                        command_name: "retry-arm",
                    }))?
                } else {
                    command_id
                };
                if stopped {
                    recovery.auto_resume = false;
                    recovery.snooze = Some(false);
                }
                self.client(json!({
                    "type": "thread.metadata.update",
                    "commandId": command_id,
                    "threadId": thread_id,
                    "limitRecovery": recovery,
                }))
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
