//! Failures of GitHub requests, with the messages the TypeScript server shows.

use serde::Deserialize;
use serde_json::Value;

use crate::time;

/// Follows the access hint in errors an agent reads. Without it an agent that gets the work done
/// through gh in a shell says nothing, and the repository stays unreachable from the app.
pub const ACCESS_HINT_STAKES: &str = "Until then T3 Code's own features stay broken for this repository, even if gh in a shell works, so the user needs to know.";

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
    /// `repository.pullRequest.baseRef.compare`, with list indexes as numbers.
    #[must_use]
    pub fn path_text(&self) -> String {
        self.path
            .iter()
            .map(|segment| match segment {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            })
            .collect::<Vec<_>>()
            .join(".")
    }

    fn described(&self) -> String {
        if self.path.is_empty() {
            self.message.clone()
        } else {
            format!("{} (at {})", self.message, self.path_text())
        }
    }
}

/// Whether every error is a NOT_FOUND on a lookup rather than on one field of a found object.
#[must_use]
pub fn is_not_found_only(errors: &[GqlError]) -> bool {
    !errors.is_empty()
        && errors.iter().all(|error| {
            error.kind.as_deref() == Some("NOT_FOUND")
                && (error.path.is_empty()
                    || error.path.iter().skip(1).all(Value::is_number)
                    || (error.path.len() == 2
                        && error.path[0] == "repository"
                        && matches!(
                            error.path[1].as_str(),
                            Some("issue" | "pullRequest" | "issueOrPullRequest")
                        )))
        })
}

/// Why a GitHub request, or a read built on it, failed.
#[derive(Debug, Clone, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error(
        "No GitHub credential for {host}: set GH_TOKEN, or install the GitHub CLI and run `gh auth login`."
    )]
    CliMissing { host: String },
    #[error("No GitHub credential for {host}: run `gh auth login --hostname {host}`.")]
    NotSignedIn { host: String },
    #[error("Could not reach GitHub at {host}.")]
    Request {
        host: String,
        operation: &'static str,
        detail: String,
    },
    #[error(
        "GitHub refused the credential for {host}. Run `gh auth login --hostname {host}` and retry."
    )]
    Authentication { host: String },
    #[error("GitHub API rate limit exceeded.")]
    RateLimit {
        host: String,
        retry_at: Option<i64>,
        resource: Option<String>,
    },
    /// Nothing was sent: a rate limit is being waited out.
    #[error("github requests to {host} are paused due to a rate limit. {}", time::retry_hint(*.retry_at))]
    Paused {
        host: String,
        retry_at: i64,
        resource: Option<String>,
    },
    #[error("{}", not_found_message(.host, .github_errors, .account.as_deref(), *.repository_visible))]
    NotFound {
        host: String,
        operation: &'static str,
        github_errors: Vec<String>,
        account: Option<String>,
        /// GitHub read the repository and missed something in it, so the credential is not why.
        repository_visible: bool,
    },
    #[error("{}", response_message(*.status, .errors))]
    Response {
        host: String,
        operation: &'static str,
        status: u16,
        errors: Vec<GqlError>,
        /// What GitHub answered next to the errors.
        data: Option<Box<Value>>,
    },
    #[error("GitHub returned an unreadable {operation} response.")]
    Read {
        operation: &'static str,
        detail: String,
    },
    /// A refusal or failure whose message is meant for the person, with a stable name.
    #[error("{detail}")]
    Refused { kind: &'static str, detail: String },
}

fn said(errors: &[String]) -> String {
    if errors.is_empty() {
        String::new()
    } else {
        format!(" GitHub said: {}", errors.join("; "))
    }
}

/// Which credential a refused request carried and how to change it.
#[must_use]
pub fn access_hint(host: &str, account: Option<&str>) -> String {
    match account {
        Some(account) => format!(
            "T3 Code used the gh account {account} for {host}. If another account can see it, switch to it with `gh auth switch --hostname {host}`."
        ),
        None => format!(
            "T3 Code used the active gh account for {host}. If another account can see it, switch to it with `gh auth switch --hostname {host}`."
        ),
    }
}

fn not_found_message(
    host: &str,
    errors: &[String],
    account: Option<&str>,
    repository_visible: bool,
) -> String {
    if repository_visible {
        return format!(
            "GitHub could not find the requested resource.{}",
            said(errors)
        );
    }
    format!(
        "GitHub could not find the requested resource, or the credential cannot see it.{} {} {ACCESS_HINT_STAKES}",
        said(errors),
        access_hint(host, account)
    )
}

fn response_message(status: u16, errors: &[GqlError]) -> String {
    if errors.is_empty() {
        format!("GitHub returned HTTP {status}.")
    } else {
        format!(
            "GitHub returned an error: {}",
            errors
                .iter()
                .map(GqlError::described)
                .collect::<Vec<_>>()
                .join("; ")
        )
    }
}

impl Error {
    #[must_use]
    pub fn refused(kind: &'static str, detail: impl Into<String>) -> Self {
        Self::Refused {
            kind,
            detail: detail.into(),
        }
    }

    #[must_use]
    pub fn read(operation: &'static str, detail: impl std::fmt::Display) -> Self {
        Self::Read {
            operation,
            detail: detail.to_string(),
        }
    }

    /// The `_tag` the TypeScript server gives this error.
    #[must_use]
    pub fn tag(&self) -> &'static str {
        match self {
            Self::CliMissing { .. } => "GitHubCliMissingError",
            Self::NotSignedIn { .. } => "GitHubNotSignedInError",
            Self::Request { .. } => "GitHubApiRequestError",
            Self::Authentication { .. } => "GitHubApiAuthenticationError",
            Self::RateLimit { .. } => "GitHubApiRateLimitError",
            Self::Paused { .. } => "SourceControlRateLimitPausedError",
            Self::NotFound { .. } => "GitHubApiNotFoundError",
            Self::Response { .. } => "GitHubApiResponseError",
            Self::Read { .. } => "GitHubPullRequestReadError",
            Self::Refused { kind, .. } => kind,
        }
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

    /// The HTTP status of a refusal.
    #[must_use]
    pub fn status(&self) -> Option<u16> {
        match self {
            Self::Response { status, .. } => Some(*status),
            _ => None,
        }
    }

    #[must_use]
    pub fn is_not_found(&self) -> bool {
        matches!(self, Self::NotFound { .. })
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
