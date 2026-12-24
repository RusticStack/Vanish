//! How a tool call fails.

use serde_json::{Value, json};
use vanish_contracts::OrchestratorMcpFailureCode as Code;
use vanish_core::model::{Error, ModeKind};
use vanish_core::threads::{BackgroundWaitProblem, StopWorkflowProblem, ThreadError};

/// A failure a tool tells the model about: a result with `isError`.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{message}")]
pub struct Failure {
    pub code: Code,
    pub message: String,
}

impl Failure {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(Code::InvalidRequest, message)
    }

    pub fn denied(message: impl Into<String>) -> Self {
        Self::new(Code::CapabilityDenied, message)
    }

    /// What went wrong is not for the model; the log has it.
    #[must_use]
    pub fn unavailable() -> Self {
        Self::new(
            Code::OrchestrationError,
            "The operation could not be completed.",
        )
    }

    /// A fault of ours, which only the log can explain.
    pub(crate) fn internal(error: &dyn std::fmt::Display) -> Self {
        tracing::error!(%error, "a tool call failed");
        Self::unavailable()
    }

    #[must_use]
    pub fn json(&self) -> Value {
        json!({
            "_tag": "OrchestratorMcpFailure",
            "code": self.code,
            "message": self.message,
        })
    }
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ToolError {
    /// The arguments are not those of the tool.
    #[error("{0}")]
    Arguments(String),
    #[error("{0}")]
    Failure(#[from] Failure),
    #[error("{0}")]
    Text(String),
    /// A failure with its own fields, as some tools have.
    #[error("{0}")]
    Json(Value),
}

/// A read of the database failed, or the dispatcher refused the caller's modes.
impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        if let Error::ThreadAboveModeLimit { .. } = &error {
            return above_limit(
                &error,
                "above this caller's. Its user changed it while this call ran.",
            );
        }
        tracing::warn!(tag = error.tag(), %error, "a tool call failed");
        Self::unavailable()
    }
}

/// The user raised a chat above the caller's modes after the call was checked. `what` ends the
/// sentence.
#[must_use]
pub fn above_limit(error: &Error, what: &str) -> Failure {
    let Error::ThreadAboveModeLimit {
        thread_id,
        mode,
        runtime_mode,
        interaction_mode,
        ..
    } = error
    else {
        return Failure::new(Code::OrchestrationError, told(error));
    };
    Failure::new(
        match mode {
            ModeKind::Runtime => Code::RuntimeModeEscalationDenied,
            ModeKind::Interaction => Code::InteractionModeEscalationDenied,
        },
        format!("Thread {thread_id} now runs in {runtime_mode}/{interaction_mode} mode, {what}"),
    )
}

/// What a refused command tells the user.
#[must_use]
pub fn told(error: &Error) -> String {
    match error {
        Error::Dispatch { cause, .. }
        | Error::CommandRejected { cause, .. }
        | Error::Projection { cause, .. }
        | Error::ProviderAdapter { cause, .. } => cause.clone(),
        Error::CommandPreviouslyRejected { detail, .. } => Some(detail.clone()),
        _ => None,
    }
    .unwrap_or_else(|| error.to_string())
}

/// A command a tool sent for the user was refused (`dispatchFailure`).
#[must_use]
pub fn dispatch_failure(error: Error) -> Failure {
    let short = |text: &str| -> String { text.chars().take(1000).collect() };
    match &error {
        Error::ProviderSelectionBusy { .. } => Failure::invalid(error.to_string()),
        Error::SteerBlockedByQuestion { .. }
        | Error::SubagentThreadReadOnly { .. }
        | Error::ThreadMoved { .. } => Failure::new(Code::ThreadNotSendable, error.to_string()),
        Error::Dispatch {
            cause: Some(cause), ..
        }
        | Error::CommandRejected {
            cause: Some(cause), ..
        } if !cause.is_empty() => Failure::new(Code::OrchestrationError, short(cause)),
        Error::CommandPreviouslyRejected { detail, .. } => {
            Failure::new(Code::OrchestrationError, short(detail))
        }
        _ => error.into(),
    }
}

/// `threadManagementFailure`.
impl From<ThreadError> for Failure {
    fn from(error: ThreadError) -> Self {
        let code = match &error {
            ThreadError::NotFound { .. } => Code::ThreadNotFound,
            ThreadError::RunNotFound { .. } => Code::RunNotFound,
            ThreadError::Archived { .. } | ThreadError::WorktreeRestore { .. } => {
                Code::ThreadNotSendable
            }
            ThreadError::NoSteerableRun { .. } => {
                return Self::new(
                    Code::ThreadNotSendable,
                    format!(
                        "{error} Send with mode: \"auto\" or \"queue\" to start a new turn there."
                    ),
                );
            }
            // The agent wrote the value, so it is told what in it did not fit.
            ThreadError::OutputRejected {
                problem,
                cause: Some(cause),
                ..
            } => {
                let mut units = 0;
                let cause: String = cause
                    .chars()
                    .take_while(|letter| {
                        units += letter.len_utf16();
                        units <= 2000
                    })
                    .collect();
                return Self::invalid(format!("{problem}\n{cause}"));
            }
            ThreadError::OutputRejected { .. } | ThreadError::InstanceDisabled { .. } => {
                Code::InvalidRequest
            }
            ThreadError::NotInterruptible { .. } => Code::ThreadNotInterruptible,
            ThreadError::NoDurableRun { .. } => Code::OrchestrationError,
            ThreadError::BackgroundWait { problem, .. } => match problem {
                BackgroundWaitProblem::Unmatched => Code::TaskNotFound,
                BackgroundWaitProblem::Unsupported
                | BackgroundWaitProblem::UserActionUnsupported => Code::InvalidRequest,
                BackgroundWaitProblem::Unavailable | BackgroundWaitProblem::Failed => {
                    Code::OrchestrationError
                }
            },
            ThreadError::StopWorkflow { problem, .. } => match problem {
                StopWorkflowProblem::NotRunning | StopWorkflowProblem::Unsupported => {
                    Code::InvalidRequest
                }
                StopWorkflowProblem::Unavailable | StopWorkflowProblem::Failed => {
                    Code::OrchestrationError
                }
            },
            ThreadError::Core(Error::ThreadAboveModeLimit { .. }) => {
                let ThreadError::Core(error) = error else {
                    return Self::unavailable();
                };
                return error.into();
            }
            ThreadError::Core(error) => {
                return Self::new(Code::OrchestrationError, error.to_string());
            }
        };
        Self::new(code, error.to_string())
    }
}

impl From<ThreadError> for ToolError {
    fn from(error: ThreadError) -> Self {
        Self::Failure(error.into())
    }
}

impl From<Error> for ToolError {
    fn from(error: Error) -> Self {
        Self::Failure(error.into())
    }
}
