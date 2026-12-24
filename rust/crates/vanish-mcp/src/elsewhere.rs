//! The user's other computers. A tool that is given an `environmentId` runs on that computer, by
//! its own server and with the accounts signed in there. What the calling chat may do holds there
//! as it does here.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use vanish_contracts::{
    EnvironmentId, OrchestrationV2DelegatedFrom, OrchestrationV2Subagent,
    OrchestratorMcpFailureCode as Code, ProjectId, ProviderInteractionMode, RuntimeMode, ThreadId,
};
use vanish_core::model::BoxFuture;

use crate::error::{Failure, ToolError};
use crate::protocol::Cancel;
use crate::token::{Asker, Origin};
use crate::{Answer, Caller, Mcp};

/// Another computer of the user with a Vanish server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Elsewhere {
    pub environment_id: EnvironmentId,
    pub label: String,
    /// Whether it answers now.
    pub reachable: bool,
}

/// Who asks for a tool of another computer. It is what the asking server says about its chat;
/// both servers are the same person's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Visitor {
    pub environment_id: EnvironmentId,
    /// The asking chat, which a program Vanish did not start does not have.
    pub thread_id: Option<ThreadId>,
    pub title: Option<String>,
    /// Nothing the call does may go beyond these.
    pub runtime_mode: RuntimeMode,
    pub interaction_mode: ProviderInteractionMode,
    /// What tells its repeated calls from those of others.
    pub namespace: String,
    /// The chat the call starts works on a task of the asking chat.
    #[serde(default)]
    pub delegates: bool,
}

impl Visitor {
    /// The asking chat, as one on this computer names it.
    #[must_use]
    pub fn thread(&self) -> Option<OrchestrationV2DelegatedFrom> {
        let id = self.thread_id.clone()?;
        Some(OrchestrationV2DelegatedFrom {
            environment_id: self.environment_id.clone(),
            title: self.title.clone().unwrap_or_else(|| id.to_string()),
            thread_id: id,
        })
    }
}

/// A call of a tool on another computer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Question {
    pub tool: String,
    pub arguments: Map<String, Value>,
    pub from: Visitor,
}

/// What the tool answered there: a result, or one of the forms of [`ToolError`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "is", content = "with")]
pub enum Reply {
    Value(Value),
    Failure { code: Code, message: String },
    Arguments(String),
    Text(String),
    Json(Value),
}

impl From<Result<Answer, ToolError>> for Reply {
    fn from(result: Result<Answer, ToolError>) -> Self {
        match result {
            Ok(Answer::Value(value)) => Self::Value(value),
            // Its tools need a chat here, so none is ever asked for from elsewhere.
            Ok(Answer::Browser(_)) => Self::from(Err(Failure::unavailable().into())),
            Err(ToolError::Failure(Failure { code, message })) => Self::Failure { code, message },
            Err(ToolError::Arguments(text)) => Self::Arguments(text),
            Err(ToolError::Text(text)) => Self::Text(text),
            Err(ToolError::Json(value)) => Self::Json(value),
        }
    }
}

impl From<Reply> for Result<Value, ToolError> {
    fn from(reply: Reply) -> Self {
        Err(match reply {
            Reply::Value(value) => return Ok(value),
            Reply::Failure { code, message } => Failure::new(code, message).into(),
            Reply::Arguments(text) => ToolError::Arguments(text),
            Reply::Text(text) => ToolError::Text(text),
            Reply::Json(value) => ToolError::Json(value),
        })
    }
}

/// Why there is no reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoReply {
    /// No computer of the user has this id.
    Unknown,
    /// The computer with this name does not answer. Nothing was asked.
    Off(String),
    /// It stopped answering, so what was asked may have happened.
    Lost(String),
    /// It does not take the question, and says why.
    Refused(String),
}

/// What an agent suggests for a move of its chat to another computer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MoveRequest {
    pub environment_id: Option<EnvironmentId>,
    pub project_id: Option<ProjectId>,
    pub continuation_prompt: Option<String>,
}

/// The way to the user's other computers.
pub trait Others: Send + Sync {
    /// Every one that was ever found, also while it does not answer.
    fn list(&self) -> BoxFuture<'_, Result<Vec<Elsewhere>, Failure>>;

    /// Asks once. Dropping the future ends the call there too.
    fn ask<'a>(
        &'a self,
        there: &'a EnvironmentId,
        question: &'a Question,
        within: Duration,
    ) -> BoxFuture<'a, Result<Reply, NoReply>>;

    /// Ends a task that runs on another computer: here at once, there as soon as it answers.
    fn cancel<'a>(
        &'a self,
        task: &'a OrchestrationV2Subagent,
        reason: Option<String>,
    ) -> BoxFuture<'a, Result<(), Failure>>;

    /// Asks the user in the chat whether it should move. Gives the name of the computer.
    fn propose_move<'a>(
        &'a self,
        chat: &'a Origin,
        request: MoveRequest,
    ) -> BoxFuture<'a, Result<Option<String>, Failure>>;
}

impl Mcp {
    /// Runs a tool for a chat on another computer.
    pub async fn call_from(&self, question: Question, cancel: Cancel) -> Reply {
        let asker = Asker::Visitor(Box::new(question.from));
        let caller = Caller { asker, cancel };
        self.call(&caller, &question.tool, question.arguments)
            .await
            .into()
    }
}
