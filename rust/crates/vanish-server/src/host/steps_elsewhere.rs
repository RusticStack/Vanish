//! Agent steps of workflows on another computer of the user. The server there does for the step what
//! it does for those of its own workflows; the run with its time limits and tries stays here.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use http::{Method, Request, Response, StatusCode};
use hyper::body::Incoming;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;
use vanish_contracts::{EnvironmentId, OrchestrationV2Run, RunId, ThreadId};
use vanish_core::store::reads;
use vanish_core::threads::{ThreadError, Wait};
use vanish_http::{Body, empty, json_response, read_body};
use vanish_peers::{CallError, Directory, call};
use vanish_workflows::host::{AgentEnd, AgentLaunch, AgentStart, AgentTurn, HostError};

use super::agents;
use crate::server::Server;

pub(crate) const PATH: &str = "/api/peer/steps";
const MAX_QUESTION: usize = 2 * 1024 * 1024;
const READ_WITHIN: Duration = Duration::from_secs(60);
/// How long the other server keeps a question open while the turn goes on. A computer that goes to
/// sleep in between is noticed after this time.
const HOLD: Duration = Duration::from_secs(120);
const ANSWER_WITHIN: Duration = Duration::from_secs(30);
/// A new chat may first get a worktree of a large repository.
const START_WITHIN: Duration = Duration::from_secs(10 * 60);
const FIRST_PAUSE: Duration = Duration::from_secs(2);
const LONGEST_PAUSE: Duration = Duration::from_secs(5 * 60);
/// Together about a minute: someone who starts a run may be waiting.
const STARTS: u32 = 5;

/// All of them can be asked again: the ids of a start come from its key.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "ask")]
enum Question {
    Start {
        step: Box<AgentStart>,
        /// Where the run is.
        run_on: EnvironmentId,
    },
    Wait {
        thread_id: ThreadId,
        run_id: Option<RunId>,
        until_output: bool,
        millis: u64,
    },
    /// What came out of a turn that has ended.
    End {
        run_id: RunId,
    },
    Stop {
        turn: AgentTurn,
    },
    CancelLaunch {
        launch: AgentLaunch,
    },
}

/// What a wait gives.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Waited {
    pub(super) run: Option<OrchestrationV2Run>,
    pub(super) timed_out: bool,
}

enum Trouble {
    /// Asking again cannot help.
    Final(String),
    Later(String),
    Lost(String),
}

impl From<Trouble> for HostError {
    fn from(trouble: Trouble) -> Self {
        let (Trouble::Final(message) | Trouble::Later(message) | Trouble::Lost(message)) = trouble;
        Self::Failed(message)
    }
}

/// The computer a step names.
pub(super) struct There<'a> {
    directory: &'a Directory,
    id: EnvironmentId,
}

impl<'a> There<'a> {
    pub(super) fn new(directory: &'a Directory, id: &str) -> Result<Self, HostError> {
        let id = EnvironmentId::new(id).map_err(|error| HostError::Failed(error.to_string()))?;
        Ok(Self { directory, id })
    }

    async fn ask<T: DeserializeOwned>(
        &self,
        question: &Question,
        within: Duration,
    ) -> Result<T, Trouble> {
        let found = self.directory.find(&self.id).await;
        let Some(computer) = found.map_err(|error| Trouble::Later(error.to_string()))? else {
            return Err(Trouble::Final(format!(
                "None of your computers has the id {}.",
                self.id
            )));
        };
        let label = computer.label;
        let off = || Trouble::Later(format!("{label} does not answer. It may be asleep or off."));
        let Some(address) = computer.address else {
            return Err(off());
        };
        if let Question::Start { step, .. } = question
            && step.cancelled.load(Ordering::Acquire)
        {
            return Err(Trouble::Final("Its workflow run was cancelled.".to_owned()));
        }
        let asked = call(&address, Method::POST, PATH, Some(question), within).await;
        asked.map_err(|error| match error {
            CallError::Off(_) => off(),
            CallError::Refused { status, .. } if status == StatusCode::NOT_FOUND => Trouble::Final(
                format!("Vanish on {label} is too old for this. Update it there."),
            ),
            CallError::Refused { status, message } if status.is_client_error() => {
                Trouble::Final(message)
            }
            error => Trouble::Lost(error.to_string()),
        })
    }

    /// Asks until there is an answer, however long the other computer sleeps. Whoever has a time
    /// limit drops this.
    async fn ask_on<T: DeserializeOwned>(
        &self,
        question: &Question,
        within: Duration,
    ) -> Result<T, HostError> {
        let mut pause = FIRST_PAUSE;
        loop {
            match self.ask(question, within).await {
                Ok(answer) => return Ok(answer),
                Err(Trouble::Later(why) | Trouble::Lost(why)) => {
                    tracing::debug!(why, there = %self.id, "a step elsewhere is asked after again");
                    tokio::time::sleep(pause).await;
                    pause = (pause * 2).min(LONGEST_PAUSE);
                }
                Err(trouble) => return Err(trouble.into()),
            }
        }
    }

    pub(super) async fn start(
        &self,
        step: AgentStart,
        run_on: EnvironmentId,
    ) -> Result<AgentTurn, HostError> {
        let step = Box::new(step);
        let question = Question::Start { step, run_on };
        let mut pause = FIRST_PAUSE;
        let mut retries = STARTS;
        let mut uncertain = false;
        loop {
            let trouble = match self.ask::<AgentTurn>(&question, START_WITHIN).await {
                Ok(turn) => return Ok(self.own(turn)),
                Err(trouble) => trouble,
            };
            // Going offline after a lost reply doesn't mean that the first request failed.
            uncertain |= matches!(trouble, Trouble::Lost(_));
            if retries == 0 || matches!(trouble, Trouble::Final(_)) {
                let error = HostError::from(trouble);
                return Err(if uncertain {
                    HostError::Unconfirmed(error.to_string())
                } else {
                    error
                });
            }
            tokio::time::sleep(pause).await;
            retries -= 1;
            pause *= 2;
        }
    }

    fn own(&self, turn: AgentTurn) -> AgentTurn {
        AgentTurn {
            environment_id: Some(self.id.to_string()),
            ..turn
        }
    }

    /// As [`vanish_core::threads::Threads::wait`], in pieces.
    pub(super) async fn wait(&self, wait: &Wait) -> Result<Waited, HostError> {
        let mut left = wait.timeout;
        loop {
            let piece = left.min(HOLD);
            let question = Question::Wait {
                thread_id: wait.thread_id.clone(),
                run_id: wait.run_id.clone(),
                until_output: wait.until_output,
                millis: u64::try_from(piece.as_millis()).unwrap_or(u64::MAX),
            };
            let waited: Waited = self.ask_on(&question, piece + ANSWER_WITHIN).await?;
            left -= piece;
            if !waited.timed_out || left.is_zero() {
                return Ok(waited);
            }
        }
    }

    pub(super) async fn end_of(&self, run_id: RunId) -> Result<AgentEnd, HostError> {
        self.ask_on(&Question::End { run_id }, ANSWER_WITHIN).await
    }

    /// Once: whoever stops a turn tries again.
    pub(super) async fn stop(&self, turn: &AgentTurn) -> Result<(), HostError> {
        let turn = turn.clone();
        Ok(self.ask(&Question::Stop { turn }, ANSWER_WITHIN).await?)
    }

    pub(super) async fn cancel_launch(&self, launch: &AgentLaunch) -> Result<(), HostError> {
        let launch = launch.clone();
        Ok(self
            .ask(&Question::CancelLaunch { launch }, ANSWER_WITHIN)
            .await?)
    }
}

fn refuse(status: StatusCode, message: &str) -> Response<Body> {
    json_response(status, &json!({ "message": message }))
}

/// What failed may work later.
fn answered(result: Result<impl Serialize, HostError>) -> Response<Body> {
    match result {
        Ok(value) => json_response(StatusCode::OK, &json!(value)),
        Err(error) => refuse(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    }
}

/// Does what the server of another workflow run asks.
pub(crate) async fn answer(server: Arc<Server>, request: Request<Incoming>) -> Response<Body> {
    if request.method() != Method::POST {
        return empty(StatusCode::METHOD_NOT_ALLOWED);
    }
    let body = match read_body(request.into_body(), MAX_QUESTION, READ_WITHIN).await {
        Ok(body) => body,
        Err(error) => return error.response(),
    };
    let Some(question) = std::str::from_utf8(&body)
        .ok()
        .and_then(|text| vanish_contracts::json::from_str::<Question>(text).ok())
    else {
        return empty(StatusCode::BAD_REQUEST);
    };
    let here = |id: Option<&str>| id.map(str::trim) == Some(server.steps.environment_id.as_str());
    let addressed_here = match &question {
        Question::Start { step, .. } => here(step.environment.as_deref()),
        Question::Stop { turn } => here(turn.environment_id.as_deref()),
        Question::CancelLaunch { launch } => here(launch.environment.as_deref()),
        Question::Wait { .. } | Question::End { .. } => true,
    };
    if !addressed_here {
        return refuse(
            StatusCode::CONFLICT,
            "That step belongs to another computer.",
        );
    }
    match question {
        Question::Start { step, run_on } => {
            // On its own, so that a chat that is being started is not left half made.
            let steps = Arc::clone(&server.steps);
            let started = server
                .tasks
                .spawn(async move { steps.start_step(*step, run_on).await });
            match started.await {
                Ok(Err(error)) => refuse(StatusCode::UNPROCESSABLE_ENTITY, &error.to_string()),
                Ok(started) => answered(started),
                Err(_) => empty(StatusCode::INTERNAL_SERVER_ERROR),
            }
        }
        Question::Wait {
            thread_id,
            run_id,
            until_output,
            millis,
        } => {
            let within = Duration::from_millis(millis).min(HOLD);
            let mut wait = Wait::for_run(thread_id, run_id, within);
            wait.until_output = until_output;
            match server.threads.wait(wait).await {
                Ok(waited) => answered(Ok(Waited {
                    run: waited.run,
                    timed_out: waited.timed_out,
                })),
                // A chat or a run that is gone stays gone.
                Err(error @ (ThreadError::NotFound { .. } | ThreadError::RunNotFound { .. })) => {
                    refuse(StatusCode::GONE, &error.to_string())
                }
                Err(error) => answered(Err::<(), _>(HostError::Failed(error.to_string()))),
            }
        }
        Question::End { run_id } => {
            let store = &server.threads.env().store;
            let end = match store.read(move |conn| reads::run(conn, &run_id)).await {
                Ok(Some(run)) => agents::end_of(&server.threads, run).await,
                Ok(None) => return refuse(StatusCode::GONE, "The turn no longer exists."),
                Err(error) => Err(HostError::Failed(error.to_string())),
            };
            answered(end)
        }
        Question::Stop { turn } => answered(agents::interrupt(&server.threads, &turn).await),
        Question::CancelLaunch { launch } => {
            answered(agents::cancel_launch(&server.threads, &launch).await)
        }
    }
}
