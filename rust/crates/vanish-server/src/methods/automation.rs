//! `workflows.*` and `scheduledTasks.*`.

use std::sync::Arc;

use vanish_contracts::{
    Empty, Never, ScheduledTaskDeleteInput, ScheduledTaskDeleteResult, ScheduledTaskError,
    ScheduledTaskGetWebhookDeliveryInput, ScheduledTaskGetWebhookDeliveryResult, ScheduledTaskId,
    ScheduledTaskListWebhookDeliveriesInput, ScheduledTaskListWebhookDeliveriesResult,
    ScheduledTaskMutationResult, ScheduledTaskRotateWebhookTokenInput, ScheduledTaskRunNowInput,
    ScheduledTaskRunNowResult, ScheduledTaskSetEnabledInput, ScheduledTaskUpsertInput,
    WorkflowAnswerInput, WorkflowDefinitionChangeResult, WorkflowDefinitionDeleteInput,
    WorkflowDefinitionFiles, WorkflowDefinitionProblem, WorkflowDefinitionSaveInput,
    WorkflowRequestError, WorkflowRunCancelInput, WorkflowRunDetail, WorkflowRunGetInput,
    WorkflowRunResumeInput, WorkflowRunsSubscribeInput, methods as m,
};
use vanish_workflows::tasks::TaskError;
use vanish_workflows::workflow::Error;

use crate::rpc::{End, Out};
use crate::server::Server;

/// Names the person behind an answer to the other clients.
const ANSWERED_BY: &str = "Vanish client";

fn refused(error: &Error) -> WorkflowRequestError {
    WorkflowRequestError {
        tag: Default::default(),
        message: error.to_string(),
    }
}

fn failed(error: TaskError) -> ScheduledTaskError {
    ScheduledTaskError {
        tag: Default::default(),
        message: error.message,
        task_id: error.task_id.and_then(|id| ScheduledTaskId::new(id).ok()),
        cause: None,
    }
}

pub(super) async fn runs(
    server: Arc<Server>,
    input: WorkflowRunsSubscribeInput,
    mut out: Out<m::WorkflowsSubscribe>,
) -> Result<(), End<Never>> {
    let mut watcher = server.workflows.watch(input.changes == Some(true));
    while let Some(update) = watcher.next().await {
        match update {
            Ok(update) => out.send(&update).await?,
            // Workflows are off, or their rows cannot be read: the next change may help.
            Err(error) => tracing::debug!(%error, "no workflow runs to show"),
        }
    }
    Ok(())
}

pub(super) async fn counts(
    server: Arc<Server>,
    _: WorkflowRunsSubscribeInput,
    mut out: Out<m::WorkflowsCounts>,
) -> Result<(), End<Never>> {
    let mut changes = server.workflows.subscribe_changes();
    let mut sent = None;
    loop {
        changes.borrow_and_update();
        if let Ok(counts) = server.workflows.counts().await
            && sent.as_ref() != Some(&counts)
        {
            out.send(&counts).await?;
            sent = Some(counts);
        }
        if changes.changed().await.is_err() {
            return Ok(());
        }
    }
}

pub(super) async fn run(
    server: Arc<Server>,
    input: WorkflowRunGetInput,
) -> Result<WorkflowRunDetail, WorkflowRequestError> {
    let found = server.workflows.get(&input.run_id).await;
    found.map_err(|error| refused(&error))
}

pub(super) async fn answer(
    server: Arc<Server>,
    input: WorkflowAnswerInput,
) -> Result<(), WorkflowRequestError> {
    let answered = server
        .workflows
        .answer(input, Some(ANSWERED_BY.to_owned()), None)
        .await;
    answered.map(drop).map_err(|error| refused(&error))
}

pub(super) async fn resume(
    server: Arc<Server>,
    input: WorkflowRunResumeInput,
) -> Result<(), WorkflowRequestError> {
    let resumed = server.workflows.resume(&input.run_id).await;
    resumed.map_err(|error| refused(&error))
}

pub(super) async fn cancel(
    server: Arc<Server>,
    input: WorkflowRunCancelInput,
) -> Result<(), WorkflowRequestError> {
    let cancelled = server.workflows.cancel(&input.run_id, input.reason).await;
    cancelled.map_err(|error| refused(&error))
}

pub(super) async fn definitions(
    server: Arc<Server>,
    _: Empty,
) -> Result<WorkflowDefinitionFiles, Never> {
    Ok(server.workflows.definitions())
}

fn changed(
    result: Result<WorkflowDefinitionChangeResult, Error>,
) -> WorkflowDefinitionChangeResult {
    result.unwrap_or_else(|error| WorkflowDefinitionChangeResult {
        changed: false,
        problems: vec![WorkflowDefinitionProblem {
            message: error.to_string(),
            file: None,
            line: None,
        }],
    })
}

pub(super) async fn save_definition(
    server: Arc<Server>,
    input: WorkflowDefinitionSaveInput,
) -> Result<WorkflowDefinitionChangeResult, Never> {
    Ok(changed(server.workflows.save_definition(input).await))
}

pub(super) async fn delete_definition(
    server: Arc<Server>,
    input: WorkflowDefinitionDeleteInput,
) -> Result<WorkflowDefinitionChangeResult, Never> {
    Ok(changed(server.workflows.delete_definition(input).await))
}

pub(super) async fn tasks(
    server: Arc<Server>,
    _: Empty,
    mut out: Out<m::ScheduledTasksSubscribe>,
) -> Result<(), End<ScheduledTaskError>> {
    let mut changes = server.scheduled.subscribe();
    loop {
        changes.borrow_and_update();
        let list = server.scheduled.list().await;
        out.send(&list.map_err(|error| End::Failed(failed(error)))?)
            .await?;
        if changes.changed().await.is_err() {
            return Ok(());
        }
    }
}

macro_rules! task_methods {
    ($($name:ident($input:ty) -> $output:ty = $method:ident;)*) => {$(
        pub(super) async fn $name(
            server: Arc<Server>,
            input: $input,
        ) -> Result<$output, ScheduledTaskError> {
            server.scheduled.$method(input).await.map_err(failed)
        }
    )*};
}

task_methods! {
    upsert_task(ScheduledTaskUpsertInput) -> ScheduledTaskMutationResult = upsert;
    enable_task(ScheduledTaskSetEnabledInput) -> ScheduledTaskMutationResult = set_enabled;
    delete_task(ScheduledTaskDeleteInput) -> ScheduledTaskDeleteResult = delete;
    rotate_token(ScheduledTaskRotateWebhookTokenInput) -> ScheduledTaskMutationResult
        = rotate_webhook_token;
    deliveries(ScheduledTaskListWebhookDeliveriesInput)
        -> ScheduledTaskListWebhookDeliveriesResult = list_webhook_deliveries;
    delivery(ScheduledTaskGetWebhookDeliveryInput) -> ScheduledTaskGetWebhookDeliveryResult
        = get_webhook_delivery;
}

pub(super) async fn run_task(
    server: Arc<Server>,
    input: ScheduledTaskRunNowInput,
) -> Result<ScheduledTaskRunNowResult, ScheduledTaskError> {
    let started = server.scheduled.run_now(input).await;
    started.map(|(result, _)| result).map_err(failed)
}
