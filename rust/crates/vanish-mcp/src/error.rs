//! How a tool call fails.

use serde_json::{Value, json};
use vanish_contracts::OrchestratorMcpFailureCode as Code;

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

/// A read of the database failed.
impl From<vanish_core::model::Error> for Failure {
    fn from(error: vanish_core::model::Error) -> Self {
        tracing::warn!(tag = error.tag(), %error, "a tool call failed");
        Self::unavailable()
    }
}

impl From<vanish_core::model::Error> for ToolError {
    fn from(error: vanish_core::model::Error) -> Self {
        Self::Failure(error.into())
    }
}
