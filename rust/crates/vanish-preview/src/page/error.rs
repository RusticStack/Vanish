use crate::cdp::CdpError;

/// Why something asked of a page did not happen. The texts are Playwright's.
#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum PageError {
    /// `log` is what was tried until then.
    #[error("{message}")]
    Timeout { message: String, log: Vec<String> },
    /// Thrown by a script: trying again changes nothing.
    #[error("{0}")]
    Script(String),
    #[error("{0}")]
    Selector(String),
    #[error("{0}")]
    Element(String),
    #[error("{0}")]
    Navigation(String),
    #[error(transparent)]
    Closed(CdpError),
    /// Mostly a document that went away meanwhile.
    #[error("{0}")]
    Other(String),
}

impl From<CdpError> for PageError {
    fn from(error: CdpError) -> Self {
        if error.is_closed() {
            Self::Closed(error)
        } else {
            Self::Other(error.to_string())
        }
    }
}

impl PageError {
    #[must_use]
    pub fn closed() -> Self {
        Self::Closed(CdpError::Closed)
    }

    #[must_use]
    pub fn is_timeout(&self) -> bool {
        matches!(self, Self::Timeout { .. })
    }

    pub(crate) fn may_retry(&self) -> bool {
        matches!(self, Self::Other(_))
    }

    /// Names the action in front, as Playwright's client does.
    #[must_use]
    pub(crate) fn of(self, action: &str) -> Self {
        let named = |message: String| format!("{action}: {message}");
        match self {
            Self::Timeout { message, log } => Self::Timeout {
                message: named(message),
                log,
            },
            Self::Script(message) => Self::Script(named(message)),
            Self::Selector(message) => Self::Selector(named(message)),
            Self::Element(message) => Self::Element(named(message)),
            Self::Navigation(message) => Self::Navigation(named(message)),
            Self::Other(message) => Self::Other(named(message)),
            Self::Closed(error) => Self::Closed(error),
        }
    }
}
