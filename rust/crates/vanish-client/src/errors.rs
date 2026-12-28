//! Why a command or a request did not succeed, with the text people see.

use vanish_contracts::Rpc;
use vanish_rpc::{CallError, Cause};

/// The server's own refusal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub tag: Option<String>,
    pub message: String,
}

/// The message of the first failure the server declared, or of its defect.
pub(crate) fn refusal<M: Rpc>(error: &CallError) -> Option<Refusal> {
    let CallError::Failed(causes) = error else {
        return None;
    };
    let declared = causes.iter().find_map(|cause| match cause {
        Cause::Fail { error } => Some(error),
        _ => None,
    });
    if let Some(error) = declared {
        let value: serde_json::Value = vanish_contracts::json::from_str(error.get()).ok()?;
        let named = |name| value.get(name)?.as_str().map(str::to_owned);
        let tag = named("failure").or_else(|| named("_tag"));
        let message = vanish_contracts::json::from_str::<M::Error>(error.get())
            .ok()
            .map(|error| error.to_string())
            .or_else(|| {
                value
                    .get("message")
                    .and_then(|message| message.as_str())
                    .map(str::to_owned)
            })?;
        return Some(Refusal { tag, message });
    }
    causes.iter().find_map(|cause| {
        let Cause::Die { defect } = cause else {
            return None;
        };
        let value: serde_json::Value = vanish_contracts::json::from_str(defect.get()).ok()?;
        let message = value
            .as_str()
            .or_else(|| value.get("message")?.as_str())?
            .to_owned();
        Some(Refusal { tag: None, message })
    })
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CommandError {
    #[error("{0} is not connected.")]
    NotConnected(String),
    /// The command may or may not have been applied.
    #[error("The connection dropped before this finished.")]
    ConnectionLost,
    /// The command may or may not have been applied.
    #[error("{0} did not confirm the message within 60 seconds.")]
    Unconfirmed(String),
    /// The server's typed refusal; `tag` is the reason its error gives (`failure`), else its `_tag`.
    #[error("{message}")]
    Refused {
        tag: Option<String>,
        message: String,
    },
    /// The answer could not be understood.
    #[error("{0}")]
    Unreadable(String),
    #[error("Vanish is busy. Please try again.")]
    Busy,
    #[error("The client has stopped.")]
    Stopped,
}

impl CommandError {
    pub(crate) fn from_call<M: Rpc>(error: &CallError) -> Self {
        if let Some(refusal) = refusal::<M>(error) {
            return Self::Refused {
                tag: refusal.tag,
                message: refusal.message,
            };
        }
        match error {
            CallError::Disconnected(_) => Self::ConnectionLost,
            other => Self::Unreadable(other.to_string()),
        }
    }
}
