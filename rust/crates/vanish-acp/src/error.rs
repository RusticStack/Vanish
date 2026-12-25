use std::io;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("could not start {command}")]
    Spawn {
        command: String,
        #[source]
        source: io::Error,
    },
    /// The agent process or its pipes stopped working.
    #[error("{0}")]
    Transport(String),
    #[error("{0}")]
    Protocol(String),
    #[error("{message}")]
    Rpc { code: i64, message: String },
    /// The agent is not signed in. Signing in is agy's own job: see [`crate::login`].
    #[error("{0}")]
    AuthRequired(String),
    #[error("Timed out waiting for Antigravity to answer {0}.")]
    Timeout(&'static str),
    /// The request cannot be made as asked; the message is for the user.
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

impl Error {
    /// The JSON-RPC error code, when the agent sent one.
    #[must_use]
    pub fn rpc_code(&self) -> Option<i64> {
        match self {
            Self::Rpc { code, .. } => Some(*code),
            _ => None,
        }
    }
}
