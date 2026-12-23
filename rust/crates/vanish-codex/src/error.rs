//! What can go wrong talking to `codex app-server`.

use std::io;
use std::sync::Arc;

use serde_json::Value;

/// JSON-RPC code for a method the peer does not implement.
pub const METHOD_NOT_FOUND: i64 = -32601;

/// A failed Codex call. Messages are shown to people.
#[derive(Debug, Clone, thiserror::Error)]
pub enum Error {
    #[error("Failed to spawn Codex App Server process for command: {command}")]
    Spawn {
        command: String,
        #[source]
        source: Arc<io::Error>,
    },
    #[error("{}", exit_message(*.code, *.signal, .stderr.as_deref()))]
    Exited {
        code: Option<i32>,
        signal: Option<i32>,
        /// The line of stderr that best explains the exit.
        stderr: Option<String>,
    },
    #[error("Codex App Server input stream ended.")]
    InputEnded,
    #[error("Codex App Server transport operation '{operation}' failed.")]
    Transport {
        operation: &'static str,
        #[source]
        source: Arc<io::Error>,
    },
    #[error("Codex App Server protocol operation '{operation}' failed for method '{method}'.")]
    Protocol {
        operation: &'static str,
        method: String,
    },
    /// Codex answered with a JSON-RPC error.
    #[error("{message}")]
    Request {
        method: String,
        code: i64,
        message: String,
        data: Option<Box<Value>>,
    },
    #[error("Codex app-server did not answer initialize within 30 seconds.")]
    InitializeTimeout,
    #[error("Codex app-server did not answer {method} within 2 minutes.")]
    Timeout { method: String },
    /// A call timed out earlier, so the process takes no more work.
    #[error("Codex app-server was retired and accepts no new work.")]
    Retired,
    /// The history pages of a thread never ended.
    #[error("Thread history pagination repeated a cursor.")]
    RepeatedCursor,
    #[error("Turn {turn_id} is not in Codex thread {thread_id}.")]
    UnknownTurn { thread_id: String, turn_id: String },
    #[error("Codex background terminal {process_id} remained active after termination.")]
    Terminal { process_id: String },
    /// The request the caller answers is no longer open.
    #[error("Codex is no longer waiting for request {request_id}.")]
    UnknownRequest { request_id: String },
    #[error("Codex did not accept the API key.")]
    ApiKeyRejected,
}

impl Error {
    /// Whether Codex rejected the call because it does not know the method.
    pub fn is_method_not_found(&self) -> bool {
        matches!(self, Self::Request { code, .. } if *code == METHOD_NOT_FOUND)
    }

    pub(crate) fn transport(operation: &'static str, source: io::Error) -> Self {
        Self::Transport {
            operation,
            source: Arc::new(source),
        }
    }

    pub(crate) fn decode(method: &str) -> Self {
        Self::Protocol {
            operation: "decode-payload",
            method: method.to_owned(),
        }
    }
}

fn exit_message(code: Option<i32>, signal: Option<i32>, stderr: Option<&str>) -> String {
    let mut message = match (signal, code) {
        (Some(signal), _) => format!("Codex App Server process exited after signal {signal}"),
        (None, Some(code)) => format!("Codex App Server process exited with code {code}"),
        (None, None) => "Codex App Server process exited".to_owned(),
    };
    if let Some(stderr) = stderr {
        message.push_str(": ");
        message.push_str(stderr);
    }
    message
}
