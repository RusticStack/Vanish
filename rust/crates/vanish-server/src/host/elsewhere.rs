//! The tools of agents on the user's other computers: the way there for the chats of this server,
//! and the answer to those of another one.

use std::sync::Arc;
use std::time::Duration;

use http::{Method, Request, Response, StatusCode};
use hyper::body::Incoming;
use serde_json::json;
use vanish_contracts::{
    EnvironmentId, OrchestrationV2Subagent, OrchestratorMcpFailureCode as Code, ThreadHandoffError,
    ThreadHandoffErrorReason as Reason,
};
use vanish_core::model::BoxFuture;
use vanish_http::{Body, empty, json_response, read_body};
use vanish_mcp::elsewhere::{Elsewhere, MoveRequest, NoReply, Others, Question, Reply};
use vanish_mcp::error::Failure;
use vanish_mcp::protocol::Cancel;
use vanish_mcp::token::Origin;
use vanish_peers::{CallError, Directory, Moves, Proposal, Work, call};

use crate::server::Server;

pub(crate) const PATH: &str = "/api/peer/tools";
/// The longest text of a message with everything around it.
const MAX_QUESTION: usize = 2 * 1024 * 1024;
const READ_WITHIN: Duration = Duration::from_secs(60);

pub(crate) struct OtherComputers {
    pub(crate) directory: Directory,
    pub(crate) moves: Moves,
    pub(crate) work: Work,
}

fn unreadable(error: &vanish_core::model::Error) -> Failure {
    tracing::warn!(%error, "the list of other computers cannot be read");
    Failure::unavailable()
}

fn turned_down(error: ThreadHandoffError) -> Failure {
    let code = match error.reason {
        Reason::NotFound => Code::ThreadNotFound,
        Reason::Refused | Reason::ProjectRequired => Code::InvalidRequest,
        Reason::Failed => Code::OrchestrationError,
    };
    Failure::new(code, error.message)
}

impl Others for OtherComputers {
    fn list(&self) -> BoxFuture<'_, Result<Vec<Elsewhere>, Failure>> {
        Box::pin(async move {
            let all = self
                .directory
                .all()
                .await
                .map_err(|error| unreadable(&error))?;
            let shown = |computer: vanish_peers::Computer| Elsewhere {
                environment_id: computer.environment_id,
                label: computer.label,
                reachable: computer.address.is_some(),
            };
            Ok(all.into_iter().map(shown).collect())
        })
    }

    fn ask<'a>(
        &'a self,
        there: &'a EnvironmentId,
        question: &'a Question,
        within: Duration,
    ) -> BoxFuture<'a, Result<Reply, NoReply>> {
        Box::pin(async move {
            let found = self
                .directory
                .find(there)
                .await
                .map_err(|error| NoReply::Refused(unreadable(&error).message))?;
            let computer = found.ok_or(NoReply::Unknown)?;
            let Some(address) = &computer.address else {
                return Err(NoReply::Off(computer.label));
            };
            let asked = call(address, Method::POST, PATH, Some(question), within).await;
            asked.map_err(|error| match error {
                CallError::Off(_) => NoReply::Off(computer.label),
                CallError::Unreachable(_) => NoReply::Lost(computer.label),
                CallError::Refused {
                    status: StatusCode::NOT_FOUND,
                    ..
                } => NoReply::Refused(format!(
                    "Vanish on {} is too old for this. Update it there.",
                    computer.label
                )),
                CallError::Refused { message, .. } => NoReply::Refused(message),
            })
        })
    }

    fn cancel<'a>(
        &'a self,
        task: &'a OrchestrationV2Subagent,
        reason: Option<String>,
    ) -> BoxFuture<'a, Result<(), Failure>> {
        Box::pin(async move {
            self.work.cancel(task, reason).await.map_err(|error| {
                tracing::warn!(%error, task = %task.id, "a cancelled task was not recorded");
                Failure::new(
                    Code::OrchestrationError,
                    "Unable to record the cancellation.",
                )
            })
        })
    }

    fn propose_move<'a>(
        &'a self,
        chat: &'a Origin,
        request: MoveRequest,
    ) -> BoxFuture<'a, Result<Option<String>, Failure>> {
        let proposal = Proposal {
            environment_id: request.environment_id,
            project_id: request.project_id,
            continuation_prompt: request.continuation_prompt,
        };
        Box::pin(async move {
            let asked = self
                .moves
                .propose(&chat.thread_id, &chat.instance_id, proposal)
                .await;
            asked.map_err(turned_down)
        })
    }
}

/// Runs a tool for a chat of another server of the same person.
pub(crate) async fn answer(server: Arc<Server>, request: Request<Incoming>) -> Response<Body> {
    if request.method() != Method::POST {
        return empty(StatusCode::METHOD_NOT_ALLOWED);
    }
    let body = match read_body(request.into_body(), MAX_QUESTION, READ_WITHIN).await {
        Ok(body) => body,
        Err(error) => return error.response(),
    };
    let Ok(question) = serde_json::from_slice::<Question>(&body) else {
        return empty(StatusCode::BAD_REQUEST);
    };
    let Some(mcp) = server.mcp.get().cloned() else {
        return empty(StatusCode::SERVICE_UNAVAILABLE);
    };
    // Dropped with this future when the one who asked is gone.
    let (_asked, cancel) = Cancel::never();
    // On its own, so that a chat that is being started is not left half made.
    let running = server
        .tasks
        .spawn(async move { mcp.call_from(question, cancel).await });
    match running.await {
        Ok(reply) => json_response(StatusCode::OK, &json!(reply)),
        Err(error) => {
            tracing::error!(%error, "a tool for another computer broke off");
            empty(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}
