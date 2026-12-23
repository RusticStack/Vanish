//! What the server offers about pull requests: which project a request is for, what is cached and
//! for how long, what a change invalidates, and who may do what.
//!
//! Ported from `PullRequestService.ts` and the GitHub provider around it.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use vanish_git::Git;

use crate::cache::lock;
use crate::error::Error;
use crate::flight::Cache;
use crate::model::{Activity, Artifacts, Checks, DiffSlice, FilesViewed, Preview, Summary};
use crate::pr::checks::Revalidator;
use crate::pr::decode::WatchFingerprint;
use crate::pr::listing::Listings;
use crate::pr::{PullApi, Target};
use crate::time;

const DETAIL_TTL: Duration = Duration::from_secs(60);
const MERGED_DETAIL_TTL: Duration = Duration::from_secs(600);
pub(crate) const CHECKS_TTL: Duration = Duration::from_secs(15);
pub(crate) const FILES_VIEWED_TTL: Duration = Duration::from_secs(15);
pub(crate) const LIST_TTL: Duration = Duration::from_secs(30);
pub(crate) const STATS_TTL: Duration = Duration::from_secs(60);
pub(crate) const DIFF_TTL: Duration = Duration::from_secs(60);
pub(crate) const COMMIT_DIFF_TTL: Duration = Duration::from_secs(600);
pub(crate) const DIFF_STALE: Duration = Duration::from_secs(600);
pub(crate) const DIFF_BUDGET: usize = 32 * 1024 * 1024;

/// A repository one of the user's projects is checked out from. The core supplies these.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRepository {
    pub project_id: String,
    pub project_title: String,
    pub cwd: PathBuf,
    pub host: String,
    /// `owner/name`
    pub repository: String,
}

impl ProjectRepository {
    pub(crate) fn cursor_key(&self) -> String {
        format!(
            "{} {}",
            self.host.to_lowercase(),
            self.repository.to_lowercase()
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestRef {
    pub project_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    pub repository: String,
    pub number: u64,
}

/// The two errors clients know, with the fields the TypeScript server sends.
#[derive(Debug, Clone, thiserror::Error)]
pub enum ServiceError {
    #[error("{message}")]
    Unavailable {
        /// `cli-missing`, `cli-unauthenticated` or `provider-unsupported`.
        reason: &'static str,
        message: String,
    },
    #[error("Pull request operation {operation} failed: {detail}")]
    Operation {
        operation: &'static str,
        detail: String,
        not_found: bool,
    },
}

const CLI_MISSING: &str = "No GitHub credential on the server. Install the GitHub CLI (https://cli.github.com/) and run `gh auth login`.";
const CLI_UNAUTHENTICATED: &str =
    "GitHub has no working credential for this host. Run `gh auth login`.";

pub(crate) fn unsupported() -> ServiceError {
    ServiceError::Unavailable {
        reason: "provider-unsupported",
        message: "Change requests cannot be browsed for this project's host yet.".to_owned(),
    }
}

pub(crate) fn refuse(operation: &'static str, detail: impl Into<String>) -> ServiceError {
    ServiceError::Operation {
        operation,
        detail: detail.into(),
        not_found: false,
    }
}

/// How a failed GitHub request reads to a client.
pub(crate) fn failed(operation: &'static str) -> impl Fn(Error) -> ServiceError {
    move |error| match &error {
        Error::CliMissing { .. } => ServiceError::Unavailable {
            reason: "cli-missing",
            message: CLI_MISSING.to_owned(),
        },
        Error::NotSignedIn { .. } | Error::Authentication { .. } => ServiceError::Unavailable {
            reason: "cli-unauthenticated",
            message: CLI_UNAUTHENTICATED.to_owned(),
        },
        Error::NotFound { .. } => ServiceError::Operation {
            operation,
            // The message already names the credential and how to change it.
            detail: error.to_string(),
            not_found: true,
        },
        _ => refuse(operation, error.to_string()),
    }
}

pub type Result<T, E = ServiceError> = std::result::Result<T, E>;

/// Told to clients so they read again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshEvent {
    pub revision: u64,
    pub stream_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<RefreshScope>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshScope {
    pub project_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference: Option<PullRequestRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeEvent {
    pub project_id: String,
    pub repository: String,
    pub number: u64,
    pub merged_at: String,
}

/// A pull request whose open, draft, closed or merged state was seen to change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateChange {
    pub host: String,
    pub repository: String,
    pub number: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Key {
    pub project: String,
    pub host: String,
    pub repository: String,
    pub number: u64,
    /// What distinguishes two reads of the same pull request.
    pub extra: String,
}

impl Key {
    pub(crate) fn with(&self, extra: impl Into<String>) -> Self {
        Self {
            extra: extra.into(),
            ..self.clone()
        }
    }
}

/// A pull request a request named, and the checkout that answers for it.
#[derive(Debug, Clone)]
pub(crate) struct Resolved {
    pub project: ProjectRepository,
    pub target: Target,
    pub key: Key,
}

pub(crate) struct Caches {
    pub detail: Cache<Key, crate::model::Detail>,
    pub summary: Cache<Key, Summary>,
    pub preview: Cache<Key, Preview>,
    pub checks: Cache<Key, Checks>,
    pub fingerprint: Cache<Key, Option<WatchFingerprint>>,
    pub activity: Cache<Key, Activity>,
    pub diff: Cache<Key, DiffSlice>,
    pub files_viewed: Cache<Key, FilesViewed>,
    pub artifacts: Cache<Key, Artifacts>,
    pub breakdown: Cache<Key, Option<super::breakdown::ChangeBreakdown>>,
    pub stats: Cache<Key, (u64, u64)>,
    pub lists: Cache<String, super::reads::ListResult>,
    /// Whether search indexes a repository, by `host owner/name`.
    pub coverage: Cache<String, bool>,
}

/// Host, repository and number of a pull request.
type Numbered = (String, String, u64);
/// Its state and whether it is a draft.
type Seen = (crate::model::State, bool);

pub(crate) struct Inner {
    pub api: PullApi,
    pub git: Git,
    pub listings: Listings,
    pub revalidator: Revalidator,
    pub projects: RwLock<Arc<Vec<ProjectRepository>>>,
    pub caches: Caches,
    stream_id: String,
    revision: AtomicU64,
    latest: Mutex<Option<RefreshEvent>>,
    refreshes: broadcast::Sender<RefreshEvent>,
    pub merges: broadcast::Sender<MergeEvent>,
    pub state_changes: broadcast::Sender<StateChange>,
    /// The last state each pull request was seen in, to notice a change.
    states: Mutex<BTreeMap<Numbered, Seen>>,
}

/// The pull request service. Cheap to clone; all clones share one set of caches.
#[derive(Clone)]
pub struct PullRequests {
    pub(crate) inner: Arc<Inner>,
}

impl PullRequests {
    #[must_use]
    pub fn new(api: PullApi, git: Git) -> Self {
        Self {
            inner: Arc::new(Inner {
                listings: Listings::new(api.clone()),
                revalidator: Revalidator::new(api.clone()),
                api,
                git,
                projects: RwLock::default(),
                caches: Caches {
                    detail: Cache::new(128),
                    summary: Cache::new(128),
                    preview: Cache::new(128),
                    checks: Cache::new(128),
                    fingerprint: Cache::new(128),
                    activity: Cache::new(128),
                    diff: Cache::new(128),
                    files_viewed: Cache::new(128),
                    artifacts: Cache::new(16),
                    breakdown: Cache::new(128),
                    stats: Cache::new(2048),
                    lists: Cache::new(64),
                    coverage: Cache::new(4096),
                },
                stream_id: format!("{:x}-{:x}", time::now_ms(), std::process::id()),
                revision: AtomicU64::new(0),
                latest: Mutex::new(None),
                refreshes: broadcast::Sender::new(64),
                merges: broadcast::Sender::new(64),
                state_changes: broadcast::Sender::new(64),
                states: Mutex::default(),
            }),
        }
    }

    #[must_use]
    pub fn api(&self) -> &PullApi {
        &self.inner.api
    }

    /// Replaces the repositories of the user's projects. Cached answers for them stay valid.
    pub fn set_projects(&self, projects: Vec<ProjectRepository>) {
        let projects = Arc::new(projects);
        let mut held = self
            .inner
            .projects
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *held != projects {
            *held = projects;
            drop(held);
            self.inner.caches.lists.forget(|_| true);
        }
    }

    pub(crate) fn projects(&self) -> Arc<Vec<ProjectRepository>> {
        Arc::clone(
            &self
                .inner
                .projects
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    /// The project a reference belongs to. With a host, any project on it can read another
    /// repository there.
    pub(crate) fn resolve(&self, reference: &PullRequestRef) -> Result<Resolved> {
        let projects = self.projects();
        let host = reference.host.as_deref().map(str::trim);
        let on_host =
            |project: &ProjectRepository| host.is_none_or(|h| project.host.eq_ignore_ascii_case(h));
        let mut own = projects
            .iter()
            .filter(|project| project.project_id == reference.project_id)
            .peekable();
        if own.peek().is_none() {
            return Err(unsupported());
        }
        let exact = own.find(|project| {
            on_host(project)
                && project
                    .repository
                    .eq_ignore_ascii_case(reference.repository.trim())
        });
        let project = match exact {
            Some(project) => project.clone(),
            None => {
                let checkout = host.and_then(|_| {
                    projects
                        .iter()
                        .find(|p| p.project_id == reference.project_id && on_host(p))
                        .or_else(|| projects.iter().find(|p| on_host(p)))
                });
                let (Some(checkout), Some(_)) = (checkout, host) else {
                    return Err(refuse(
                        "resolveRepository",
                        "The change request does not belong to the selected project.",
                    ));
                };
                let own = projects
                    .iter()
                    .find(|p| p.project_id == reference.project_id)
                    .unwrap_or(checkout);
                ProjectRepository {
                    project_id: own.project_id.clone(),
                    project_title: own.project_title.clone(),
                    cwd: own.cwd.clone(),
                    host: checkout.host.clone(),
                    repository: reference.repository.trim().to_owned(),
                }
            }
        };
        let target = Target::new(
            project.host.to_lowercase(),
            project.repository.clone(),
            reference.number,
        );
        let key = Key {
            project: project.project_id.clone(),
            host: target.host.clone(),
            repository: target.repository.to_lowercase(),
            number: reference.number,
            extra: String::new(),
        };
        Ok(Resolved {
            project,
            target,
            key,
        })
    }

    // ---- invalidation ----

    fn forget_where(&self, matches: impl Fn(&Key) -> bool) {
        let caches = &self.inner.caches;
        caches.detail.forget(&matches);
        caches.summary.forget(&matches);
        caches.preview.forget(&matches);
        caches.checks.forget(&matches);
        caches.fingerprint.forget(&matches);
        caches.activity.forget(&matches);
        caches.diff.forget(&matches);
        caches.files_viewed.forget(&matches);
        caches.artifacts.forget(&matches);
        caches.breakdown.forget(&matches);
        caches.stats.forget(&matches);
    }

    pub(crate) fn forget_listings(&self) {
        self.inner.caches.lists.forget(|_| true);
        self.inner.listings.forget();
    }

    /// Forgets what was read about one pull request, in whichever project it was read.
    pub(crate) fn forget_pull_request(&self, host: &str, repository: &str, number: u64) {
        let repository = repository.to_lowercase();
        self.forget_where(|key| {
            key.number == number && key.host == host && key.repository == repository
        });
    }

    pub(crate) fn forget_files_viewed(&self, key: &Key) {
        self.inner.caches.files_viewed.forget(|held| {
            held.number == key.number && held.host == key.host && held.repository == key.repository
        });
    }

    /// After something wrote to a pull request: forget it and the lists, and tell the clients.
    pub(crate) fn changed(&self, resolved: &Resolved, reason: &'static str) {
        let target = &resolved.target;
        self.forget_pull_request(&target.host, &target.repository, target.number);
        self.forget_listings();
        self.emit(
            Some(RefreshScope {
                project_id: resolved.project.project_id.clone(),
                reference: Some(PullRequestRef {
                    project_id: resolved.project.project_id.clone(),
                    host: Some(target.host.clone()),
                    repository: target.repository.clone(),
                    number: target.number,
                }),
            }),
            Some(reason),
        );
    }

    fn emit(&self, scope: Option<RefreshScope>, reason: Option<&'static str>) {
        let event = RefreshEvent {
            revision: self.inner.revision.fetch_add(1, Ordering::Relaxed) + 1,
            stream_id: self.inner.stream_id.clone(),
            scope,
            reason,
        };
        *lock(&self.inner.latest) = Some(event.clone());
        // Nobody listening is not an error.
        let _ = self.inner.refreshes.send(event);
    }

    /// Forgets everything, or one pull request. A client's refresh button.
    pub fn invalidate(&self, reference: Option<&PullRequestRef>, notify_readers: bool) {
        match reference.map(|reference| (reference, self.resolve(reference))) {
            Some((_, Ok(resolved))) => {
                let target = &resolved.target;
                self.forget_pull_request(&target.host, &target.repository, target.number);
                if notify_readers {
                    self.changed(&resolved, "invalidate");
                }
            }
            Some((reference, Err(_))) => {
                if notify_readers {
                    let scope = RefreshScope {
                        project_id: reference.project_id.clone(),
                        reference: Some(reference.clone()),
                    };
                    self.emit(Some(scope), Some("invalidate"));
                }
            }
            None => {
                self.forget_where(|_| true);
                self.forget_listings();
                if notify_readers {
                    self.emit(None, Some("invalidate"));
                }
            }
        }
    }

    /// After an agent turn, which may have changed anything in the project's repositories.
    pub fn refresh_after_turn(&self, project_id: &str, pushed: bool) {
        let projects = self.projects();
        let repositories: Vec<(String, String)> = projects
            .iter()
            .filter(|project| project.project_id == project_id)
            .map(|p| (p.host.to_lowercase(), p.repository.to_lowercase()))
            .collect();
        self.forget_where(|key| {
            key.project == project_id
                || repositories
                    .iter()
                    .any(|(host, repository)| *host == key.host && *repository == key.repository)
        });
        self.inner.caches.detail.forget(|_| true);
        if pushed {
            self.forget_listings();
        }
        let scope = (!pushed).then(|| RefreshScope {
            project_id: project_id.to_owned(),
            reference: None,
        });
        self.emit(scope, Some(if pushed { "turn-pushed" } else { "turn" }));
    }

    /// The newest refresh, for a subscriber that just arrived, and the ones after it.
    #[must_use]
    pub fn subscribe_refreshes(&self) -> (Option<RefreshEvent>, broadcast::Receiver<RefreshEvent>) {
        let receiver = self.inner.refreshes.subscribe();
        (lock(&self.inner.latest).clone(), receiver)
    }

    #[must_use]
    pub fn subscribe_merges(&self) -> broadcast::Receiver<MergeEvent> {
        self.inner.merges.subscribe()
    }

    #[must_use]
    pub fn subscribe_state_changes(&self) -> broadcast::Receiver<StateChange> {
        self.inner.state_changes.subscribe()
    }

    /// Records the state a read saw and announces a change of it.
    pub fn report_state(
        &self,
        host: &str,
        repository: &str,
        number: u64,
        state: crate::model::State,
        draft: bool,
    ) {
        let key = (host.to_lowercase(), repository.to_lowercase(), number);
        let changed = {
            let mut states = lock(&self.inner.states);
            if states.len() >= 2048 && !states.contains_key(&key) {
                states.pop_first();
            }
            states.insert(key, (state, draft)) != Some((state, draft))
        };
        if changed {
            let _ = self.inner.state_changes.send(StateChange {
                host: host.to_owned(),
                repository: repository.to_owned(),
                number,
            });
        }
    }

    pub(crate) fn detail_ttl(state: crate::model::State) -> Duration {
        if state == crate::model::State::Merged {
            MERGED_DETAIL_TTL
        } else {
            DETAIL_TTL
        }
    }
}
