//! What source control asks of GitHub: which repository a checkout belongs to, the pull request
//! of a branch, checking one out, and looking up, cloning and publishing repositories.

mod branch;
mod provider;
pub mod remotes;
mod repositories;
mod template;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use vanish_git::{CommitDriver, Git, GitDriver};

use crate::GitHub;
use crate::cache::Bounded;
use crate::error::{ACCESS_HINT_STAKES, Error, access_hint};
use crate::flight::Cache;
use crate::time;

pub use branch::{BranchLookup, OpenOutcome, OpenRequest, matches_head};
pub use provider::{CloneUrls, PullRecord, checkout_branch_name};
pub use repositories::{
    CLONE_TIMEOUT, CloneInput, ClonePreparation, CloneProgress, CloneStage, Protocol, PublishInput,
    PublishResult, PublishStatus, RepositoryInfo, parse_progress_line, redact_url_credentials,
};

/// A source control operation that failed, in words meant for the person.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SourceError {
    #[error("Source control provider github failed in {operation}: {detail}")]
    Provider {
        operation: &'static str,
        /// `missing-tool`, `unauthenticated`, `rate-limited`, `not-found` or `forbidden`.
        reason: Option<&'static str>,
        detail: String,
    },
    #[error("Source control repository operation {operation} failed for github: {detail}")]
    Repository {
        operation: &'static str,
        detail: String,
    },
}

impl SourceError {
    #[must_use]
    pub fn detail(&self) -> &str {
        match self {
            Self::Provider { detail, .. } | Self::Repository { detail, .. } => detail,
        }
    }
}

pub type Result<T, E = SourceError> = std::result::Result<T, E>;

pub(crate) const PULL_REQUEST_NOT_FOUND: &str =
    "Pull request not found. Check the PR number or URL and try again.";

/// A failure before the operation it belongs to is known.
#[derive(Debug)]
pub(crate) struct Failed {
    reason: Option<&'static str>,
    detail: String,
}

impl Failed {
    pub(crate) fn new(detail: impl Into<String>) -> Self {
        Self {
            reason: None,
            detail: detail.into(),
        }
    }

    pub(crate) fn not_found(detail: impl Into<String>) -> Self {
        Self {
            reason: Some("not-found"),
            detail: detail.into(),
        }
    }

    pub(crate) fn during(operation: &'static str) -> impl Fn(Self) -> SourceError {
        move |failed| SourceError::Provider {
            operation,
            reason: failed.reason,
            detail: failed.detail,
        }
    }

    pub(crate) fn github(not_found: &str) -> impl Fn(Error) -> Self {
        move |error| {
            let (detail, reason) = match &error {
                Error::CliMissing { .. } => (
                    "No GitHub credential on the server. Set GH_TOKEN, or install the GitHub CLI and run `gh auth login`.".to_owned(),
                    Some("missing-tool"),
                ),
                Error::NotSignedIn { .. } => (error.to_string(), Some("unauthenticated")),
                Error::Authentication { .. } => (
                    "GitHub is not authenticated. Run `gh auth login` (or set GH_TOKEN) and retry.".to_owned(),
                    Some("unauthenticated"),
                ),
                Error::RateLimit { .. } | Error::Paused { .. } => (
                    format!(
                        "GitHub API rate limit exceeded. Requests resume {}.",
                        error.retry_at().map_or_else(
                            || "when the limit resets".to_owned(),
                            |at| format!("at {} UTC", time::iso(at).get(..19).unwrap_or_default().replace('T', " "))
                        )
                    ),
                    Some("rate-limited"),
                ),
                Error::NotFound {
                    host,
                    account,
                    repository_visible,
                    ..
                } => (
                    if *repository_visible {
                        not_found.to_owned()
                    } else {
                        format!(
                            "{not_found} {} {ACCESS_HINT_STAKES}",
                            access_hint(host, account.as_deref())
                        )
                    },
                    Some("not-found"),
                ),
                Error::Response { status, .. } => (
                    error.to_string(),
                    (*status == 403).then_some("forbidden"),
                ),
                _ => (error.to_string(), None),
            };
            Self { reason, detail }
        }
    }
}

struct Shared {
    /// Repository ids, which outlive a rename, by `host/owner/name`.
    ids: Mutex<Bounded<u64>>,
    lookups: Cache<String, branch::Looked>,
    /// Consecutive failed lookups, for the pause before the next.
    failures: Mutex<HashMap<String, u32>>,
    /// The pull request last read for a branch, shown while GitHub cannot be asked.
    known: Mutex<Bounded<Option<PullRecord>>>,
}

/// GitHub for one checkout or another. Clones share caches.
#[derive(Clone)]
pub struct SourceControl {
    github: GitHub,
    git: Git,
    driver: GitDriver,
    commits: CommitDriver,
    shared: Arc<Shared>,
}

impl SourceControl {
    #[must_use]
    pub fn new(github: GitHub, git: Git, driver: GitDriver, commits: CommitDriver) -> Self {
        Self {
            github,
            git,
            driver,
            commits,
            shared: Arc::new(Shared {
                ids: Mutex::new(Bounded::new(64, Some(Duration::from_secs(30 * 60)))),
                lookups: Cache::new(2_048),
                failures: Mutex::default(),
                known: Mutex::new(Bounded::new(2_048, None)),
            }),
        }
    }
}
