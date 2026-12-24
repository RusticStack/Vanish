//! What an agent is told when a browser action does not work.

use std::sync::LazyLock;

use regex::Regex;
use vanish_contracts::PreviewAutomationControlReason as Reason;
use vanish_contracts::PreviewAutomationSnapshotStage as Stage;
use vanish_contracts::PreviewSessionLookupError;
use vanish_preview_wire::address::AddressError;

use crate::browsers::BrowserError;
use crate::cdp::CdpError;
use crate::control::Refusal;
use crate::page::PageError;
use crate::text::first_line;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OperationError {
    #[error("{message}")]
    Interrupted { message: String, reason: Reason },
    #[error("{message}")]
    Timeout {
        message: String,
        timeout_ms: Option<u64>,
        /// Set when the message may be shown to the agent as it is.
        reason: Option<String>,
        /// What a snapshot still waited for.
        stages: Option<Vec<Stage>>,
    },
    #[error("{message}")]
    Selector {
        message: String,
        /// A reference of an older snapshot.
        stale: bool,
    },
    #[error("{0}")]
    NotEditable(String),
    #[error("{0}")]
    NoTab(String),
    #[error("{0}")]
    UnknownProfile(String),
    #[error("{message}")]
    TooLarge { message: String, maximum: u64 },
    #[error("{0}")]
    NotRecording(String),
    #[error("{0}")]
    RecordingTooLarge(String),
    #[error("{0}")]
    Failed(String),
}

impl OperationError {
    pub(crate) fn interrupted(message: impl Into<String>, reason: Reason) -> Self {
        Self::Interrupted {
            message: message.into(),
            reason,
        }
    }

    pub(crate) fn timeout(message: impl Into<String>) -> Self {
        Self::Timeout {
            message: message.into(),
            timeout_ms: None,
            reason: None,
            stages: None,
        }
    }

    /// A timeout whose message says what the agent must know.
    pub(crate) fn late(message: impl Into<String>, timeout_ms: Option<u64>) -> Self {
        let message = message.into();
        Self::Timeout {
            reason: Some(message.clone()),
            message,
            timeout_ms,
            stages: None,
        }
    }

    pub(crate) fn failed(message: impl Into<String>) -> Self {
        Self::Failed(message.into())
    }
}

/// Playwright says why an element could not be used in its log.
pub(crate) fn with_last_state(message: &str, log: &[String]) -> String {
    let state = log
        .iter()
        .rev()
        .map(|line| line.trim())
        .find(|line| line.starts_with("- element is "))
        .and_then(|line| line.get(2..));
    match state {
        Some(state) => format!("{message} Playwright last saw: {state}."),
        None => message.to_owned(),
    }
}

impl From<PageError> for OperationError {
    fn from(error: PageError) -> Self {
        #[allow(clippy::unwrap_used)]
        static SELECTOR: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new("(?i)while parsing selector|Unknown engine|Unexpected token").unwrap()
        });
        #[allow(clippy::unwrap_used)]
        static FIELD: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new("(?i)not an <input>|not editable|not an editable").unwrap()
        });
        if let PageError::Timeout { message, log } = &error {
            return Self::timeout(with_last_state(first_line(message), log));
        }
        let text = error.to_string();
        let message = first_line(&text).to_owned();
        if matches!(error, PageError::Selector(_)) || SELECTOR.is_match(&text) {
            Self::Selector {
                message,
                stale: false,
            }
        } else if FIELD.is_match(&text) {
            Self::NotEditable(message)
        } else {
            Self::Failed(message)
        }
    }
}

impl From<CdpError> for OperationError {
    fn from(error: CdpError) -> Self {
        PageError::from(error).into()
    }
}

impl From<BrowserError> for OperationError {
    fn from(error: BrowserError) -> Self {
        Self::Failed(first_line(&error.to_string()).to_owned())
    }
}

impl From<AddressError> for OperationError {
    fn from(error: AddressError) -> Self {
        Self::Failed(error.to_string())
    }
}

impl From<PreviewSessionLookupError> for OperationError {
    fn from(error: PreviewSessionLookupError) -> Self {
        Self::Failed(format!(
            "Unknown preview session: thread={}, tab={}",
            error.thread_id, error.tab_id
        ))
    }
}

impl From<Refusal> for OperationError {
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::Interrupted { message, reason } => Self::interrupted(message, reason),
            Refusal::Expired => Self::timeout(refusal.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_errors_are_sorted_as_agents_know_them() {
        let timeout = PageError::Timeout {
            message: "locator.click: Timeout 100ms exceeded.\nCall log:".to_owned(),
            log: vec![
                "    - element is not visible".to_owned(),
                "      - element is not stable".to_owned(),
                "    - retrying click action".to_owned(),
            ],
        };
        assert_eq!(
            OperationError::from(timeout).to_string(),
            "locator.click: Timeout 100ms exceeded. Playwright last saw: element is not stable."
        );
        assert!(matches!(
            PageError::Script("Unknown engine \"x\" while parsing selector x=1".to_owned()).into(),
            OperationError::Selector { stale: false, .. }
        ));
        assert!(matches!(
            PageError::Element("Error: Element is not an <input>, <textarea>".to_owned()).into(),
            OperationError::NotEditable(_)
        ));
    }
}
