//! The parts of usage-limit recovery that need the thread's lock (`autoArmLimitRecovery` and the
//! end of `replayCommandReceipt`). [`crate::react`] decides when to look.

use serde_json::json;
use vanish_contracts::{
    CommandId, DateTimeUtc, OrchestrationV2Command,
    OrchestrationV2CommandMessageDispatch as MessageDispatch, OrchestrationV2LimitRecovery,
    ThreadId,
};

use super::Dispatcher;
use super::command::Waiting;
use crate::decide::View;
use crate::decide::limit_recovery::{self, Options};
use crate::model::{Command, DispatchOptions, Error, IdRequest};
use crate::store::reads;

fn update(
    command_id: &CommandId,
    thread_id: &ThreadId,
    recovery: &OrchestrationV2LimitRecovery,
) -> Result<Command, Error> {
    let command: OrchestrationV2Command = serde_json::from_value(json!({
        "type": "thread.metadata.update",
        "commandId": command_id,
        "threadId": thread_id,
        "limitRecovery": {
            "runId": recovery.run_id,
            "resetAt": recovery.reset_at,
            "autoResume": recovery.auto_resume,
            "snooze": recovery.snooze,
        },
    }))
    .map_err(|error| Error::StoredRecord {
        table: "threads",
        cause: error.to_string(),
    })?;
    Ok(Command::Client(Box::new(command)))
}

impl Dispatcher {
    /// Records on a thread what happens at the reset of the limit that stopped it. A Stop or the
    /// user's own choice can commit after the candidate was read, so both are looked at here.
    pub(crate) async fn arm_limit_recovery(
        &self,
        command_id: CommandId,
        thread_id: &ThreadId,
        mut recovery: OrchestrationV2LimitRecovery,
    ) -> Result<(), Error> {
        let _lock = self.lock_thread(thread_id).await;
        let (id, used_id, run_id) = (
            thread_id.clone(),
            command_id.clone(),
            recovery.run_id.clone(),
        );
        let (known, used, stopped) = self
            .env
            .store
            .read(move |conn| {
                let view = View::new(conn);
                let known = view.thread(&id)?.map(|thread| {
                    let recovery = thread.limit_recovery.clone().flatten();
                    (recovery, thread.snoozed_until.clone().flatten())
                });
                Ok((
                    known,
                    reads::receipt(conn, &used_id)?.is_some(),
                    view.stop_reached(&id, &run_id)?,
                ))
            })
            .await?;
        let Some((known, snoozed_until)) = known else {
            return Ok(());
        };
        if known.is_some_and(|known| {
            known.run_id == recovery.run_id && known.reset_at == recovery.reset_at
        }) {
            return Ok(());
        }
        // An automatic arm never shortens a snooze the user chose.
        let sleeps_longer = snoozed_until
            .zip(DateTimeUtc::parse(&recovery.reset_at))
            .is_some_and(|(until, reset)| until > reset);
        if sleeps_longer {
            recovery.snooze = Some(false);
        }
        // A Stop that came before the limit was stored had nothing to disarm.
        if stopped {
            recovery.auto_resume = false;
            recovery.snooze = Some(false);
        }
        // A used id cannot restore an arm that an earlier settlement rejected or cleared.
        let command_id = if used {
            self.limit_command_id("retry-arm")?
        } else {
            command_id
        };
        self.dispatch_locked(
            update(&command_id, thread_id, &recovery)?,
            DispatchOptions::default(),
            Waiting::default(),
        )
        .await?;
        Ok(())
    }

    /// The receipt of a continuation that was not wanted when it came (an archive refuses it)
    /// answers for its command id ever after. When it is wanted again and was never sent, the
    /// recovery gets a new request id, and with it the continuation a new command id.
    pub(super) async fn renew_refused_continuation(
        &self,
        message: &MessageDispatch,
    ) -> Result<(), Error> {
        let (thread_id, message_id) = (message.thread_id.clone(), message.message_id.clone());
        let now = self.env.clock.now();
        let (candidate, sent) = self
            .env
            .store
            .read(move |conn| {
                Ok((
                    limit_recovery::candidate(conn, &thread_id, Options::default(), now)?,
                    View::new(conn).message(&message_id)?.is_some(),
                ))
            })
            .await?;
        let recovery = candidate.and_then(|candidate| candidate.thread.limit_recovery.flatten());
        let Some(recovery) = recovery.filter(|recovery| {
            recovery.auto_resume
                && Some(&recovery.run_id) == message.usage_limit_continuation_of_run_id.as_ref()
                && recovery.request_id == message.usage_limit_recovery_request_id
                && !sent
        }) else {
            return Ok(());
        };
        let renewed = OrchestrationV2LimitRecovery {
            snooze: Some(false),
            ..recovery
        };
        let command = update(
            &self.limit_command_id("rotate-archive")?,
            &message.thread_id,
            &renewed,
        )?;
        // Boxed: this runs inside a dispatch.
        Box::pin(self.dispatch_locked(command, DispatchOptions::default(), Waiting::default()))
            .await?;
        Ok(())
    }

    fn limit_command_id(&self, name: &str) -> Result<CommandId, Error> {
        let id = self.env.ids.allocate(IdRequest::Command {
            fixture_name: "usage-limit-recovery",
            command_name: name,
        });
        CommandId::new(id.as_str()).map_err(|error| Error::StoredRecord {
            table: "receipts",
            cause: error.to_string(),
        })
    }
}
