//! The computer the work is done on.

use std::time::Duration;

use http::{Method, Request, Response, StatusCode};
use hyper::body::Incoming;
use serde_json::json;
use vanish_contracts::{OrchestrationV2Command, OrchestrationV2CommandThreadStop, lit};
use vanish_core::store::reads;
use vanish_core::threads::{
    Interrupt, Interrupted, StopTasks, ThreadError, Threads, Wait, is_terminal_run,
    question_digest, run_outcome,
};
use vanish_http::{Body, empty, json_response};

use super::{HOLD_SECONDS, Halt, LOOK, Look, PATH, Report, STOP, Seen};
use crate::http::{answer_json, read_json, refuse};

/// What a server does for the agents of another one.
pub(crate) struct Workplace(pub(crate) Threads);

/// A chat or a run that is gone stays gone; anything else may work later.
fn refused(error: &ThreadError) -> Response<Body> {
    let gone = matches!(
        error,
        ThreadError::NotFound { .. } | ThreadError::RunNotFound { .. }
    );
    if !gone {
        tracing::warn!(%error, "could not answer another computer about its task");
    }
    let status = if gone {
        StatusCode::GONE
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    };
    refuse(status, &error.to_string())
}

impl Workplace {
    pub(crate) async fn answer(&self, request: Request<Incoming>) -> Response<Body> {
        if request.method() != Method::POST {
            return empty(StatusCode::METHOD_NOT_ALLOWED);
        }
        let path = request
            .uri()
            .path()
            .strip_prefix(PATH)
            .unwrap_or_default()
            .to_owned();
        match path.as_str() {
            LOOK => match read_json(request.into_body()).await {
                Ok(look) => {
                    let seen = self.look(look).await;
                    seen.map_or_else(|error| refused(&error), |seen| answer_json(&seen))
                }
                Err(response) => response,
            },
            STOP => match read_json(request.into_body()).await {
                Ok(halt) => {
                    let stopped = self.stop(halt).await;
                    let done = |()| json_response(StatusCode::OK, &json!({}));
                    stopped.map_or_else(|error| refused(&error), done)
                }
                Err(response) => response,
            },
            _ => empty(StatusCode::NOT_FOUND),
        }
    }

    async fn look(&self, look: Look) -> Result<Seen, ThreadError> {
        let wait = Wait {
            thread_id: look.thread_id,
            run_id: look.run_id,
            until_started: look.until_started,
            until_output: false,
            until_delegated_work_settled: !look.until_started,
            question_cursor: Some(question_digest(&look.known)),
            timeout: Duration::from_secs(HOLD_SECONDS),
        };
        let waited = self.0.wait(wait).await?;
        let status = waited.run.as_ref().map(|run| run.status);
        let ended = !waited.timed_out
            && waited.pending_questions.is_none()
            && status.is_some_and(is_terminal_run);
        let report = match waited.result_run.or(waited.run).filter(|_| ended) {
            Some(run) => Some(Report {
                text: self.0.reply(&run).await?,
                executed_model: self.0.executed_model(&run).await?,
                status: run_outcome(&run),
                run_id: run.id,
            }),
            None => None,
        };
        Ok(Seen {
            status,
            questions: waited.pending_questions,
            report,
        })
    }

    /// Stops the chat as its Stop button does. When the task is one of several in the chat and does
    /// not run now, only its own run is taken out.
    async fn stop(&self, halt: Halt) -> Result<(), ThreadError> {
        let Halt {
            command_id,
            thread_id,
            run_id,
            reason,
            by,
        } = halt;
        let id = thread_id.clone();
        let (thread, runs) = self
            .0
            .env()
            .store
            .read(move |conn| Ok((reads::thread(conn, &id)?, reads::live_runs(conn, &id)?)))
            .await?;
        if thread.is_none() {
            return Err(ThreadError::NotFound {
                project_id: None,
                thread_id,
            });
        }
        let working = runs.iter().find(|run| run.status.as_str() != "queued");
        let own = run_id.filter(|id| working.is_some_and(|run| run.id != *id));
        if let Some(run_id) = own {
            let interrupt = Interrupt {
                thread_id,
                command_id,
                run_id: Some(run_id),
                reason,
                stopped_by: Some(by),
                follow_restart: true,
            };
            return match self.0.interrupt(interrupt).await? {
                Interrupted::Requested { .. }
                | Interrupted::NoActiveRun
                | Interrupted::AlreadyEnded(_) => Ok(()),
            };
        }
        let stop = OrchestrationV2Command::ThreadStop(OrchestrationV2CommandThreadStop {
            r#type: lit::ThreadStop,
            command_id: command_id.clone(),
            thread_id: thread_id.clone(),
            reason: reason.clone(),
            stopped_by: Some(by.clone()),
            stop_delegated_tasks: Some(false),
        });
        self.0.dispatch(stop).await?;
        let tasks = StopTasks {
            thread_id,
            command_id,
            reason,
            stopped_by: Some(by),
        };
        self.0.stop_tasks(&tasks).await
    }
}
