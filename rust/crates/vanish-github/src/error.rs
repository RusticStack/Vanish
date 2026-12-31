//! Failures, with the messages shown to people.

use serde::Deserialize;
use serde_json::Value;

use crate::time;

/// One entry of a GraphQL `errors` array.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct GqlError {
    #[serde(default)]
    pub message: String,
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
    #[serde(default)]
    pub path: Vec<Value>,
}

impl GqlError {
    pub(crate) fn is_not_found(&self) -> bool {
        self.kind.as_deref() == Some("NOT_FOUND")
    }
}

#[derive(Debug, Clone, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("The Gitea CLI is unavailable. Install gt on the server.")]
    GiteaCliMissing,
    #[error(
        "No active Gitea account matches this address. Check gt auth status and run gt auth login for that instance."
    )]
    GiteaNotSignedIn,
    #[error("No GitHub credential for {host}: install the GitHub CLI and run `gh auth login`.")]
    CliMissing { host: String },
    #[error("No GitHub credential for {host}: run `gh auth login --hostname {host}`.")]
    NotSignedIn { host: String },
    #[error("Could not reach GitHub at {host}.")]
    Request { host: String, detail: String },
    #[error(
        "GitHub refused the credential for {host}. Run `gh auth login --hostname {host}` and retry."
    )]
    Authentication { host: String },
    #[error("GitHub API rate limit exceeded.")]
    RateLimit { host: String, retry_at: Option<i64> },
    /// Nothing was sent: a rate limit is being waited out.
    #[error("github requests to {host} are paused due to a rate limit. {}", time::retry_hint(*.retry_at))]
    Paused { host: String, retry_at: i64 },
    #[error(
        "GitHub could not find the requested resource, or the credential cannot see it.{} Vanish used the active gh account for {host}. If another account can see it, switch to it with `gh auth switch --hostname {host}`. Until then Vanish's own features stay broken for this repository, even if gh in a shell works, so the user needs to know.",
        said(.github_errors)
    )]
    NotFound {
        host: String,
        github_errors: Vec<String>,
    },
    #[error("{}", response_message(*.status, .errors))]
    Response { status: u16, errors: Vec<String> },
    #[error("Pull request not found. Check the PR number or URL and try again.")]
    PullRequestMissing,
    #[error("GitHub returned an unreadable {operation} response.")]
    Read { operation: &'static str },
    /// A git step or a refusal, in words meant for the person.
    #[error("{0}")]
    Failed(String),
}

fn said(errors: &[String]) -> String {
    if errors.is_empty() {
        String::new()
    } else {
        format!(" GitHub said: {}", errors.join("; "))
    }
}

fn response_message(status: u16, errors: &[String]) -> String {
    if errors.is_empty() {
        format!("GitHub returned HTTP {status}.")
    } else {
        format!("GitHub returned an error: {}", errors.join("; "))
    }
}

impl Error {
    #[must_use]
    pub fn failed(detail: impl Into<String>) -> Self {
        Self::Failed(detail.into())
    }

    /// When a rate-limited request may be tried again, in epoch milliseconds.
    #[must_use]
    pub fn retry_at(&self) -> Option<i64> {
        match self {
            Self::RateLimit { retry_at, .. } => *retry_at,
            Self::Paused { retry_at, .. } => Some(*retry_at),
            _ => None,
        }
    }

    #[must_use]
    pub fn is_rate_limited(&self) -> bool {
        matches!(self, Self::RateLimit { .. } | Self::Paused { .. })
    }

    /// Whether a watch that keeps failing this way should be given up. A rate limit and a host
    /// that cannot be reached pass, so the watch stays.
    #[must_use]
    pub fn ends_watch(&self) -> bool {
        matches!(
            self,
            Self::CliMissing { .. }
                | Self::GiteaCliMissing
                | Self::GiteaNotSignedIn
                | Self::NotSignedIn { .. }
                | Self::Authentication { .. }
                | Self::NotFound { .. }
                | Self::PullRequestMissing
                | Self::Response { status: 403, .. }
        )
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
