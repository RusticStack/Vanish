//! Issues of the repositories the projects are on.

mod templates;
mod tracker;

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub use templates::{IssueTemplate, TemplateList, read_templates};
pub use tracker::{Candidates, CreateResult, IssueKey, LinkMetadata};

use crate::GitHub;
use crate::api::interactive;
use crate::cache::lock;
use crate::error::Error;
use crate::flight::Cache;
use crate::model::{Actor, Label, Reaction, ReactionGroup, State};
use crate::pr::checks::join_all;
use crate::pr::service::ProjectRepository;

const DEFAULT_LIST_LIMIT: usize = 50;
const SCOPE_CONCURRENCY: usize = 4;
const DETAIL_TTL: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueState {
    /// `open` or `closed`.
    pub category: &'static str,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub close_reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueSummary {
    pub key: String,
    pub display_key: String,
    pub title: String,
    pub url: String,
    pub author: Option<Actor>,
    pub state: IssueState,
    pub created_at: String,
    pub updated_at: String,
    pub closed_at: Option<String>,
    pub assignees: Vec<Actor>,
    pub labels: Vec<Label>,
    pub comment_count: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueComment {
    pub id: String,
    pub author: Option<Actor>,
    pub body: String,
    pub created_at: String,
    pub url: Option<String>,
    pub reactions: Vec<ReactionGroup>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EventReference {
    pub repository: String,
    pub number: u64,
    /// `issue` or `pull-request`.
    pub kind: &'static str,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueEvent {
    pub id: String,
    pub kind: &'static str,
    pub actor: Option<Actor>,
    pub created_at: String,
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference: Option<EventReference>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkedPullRequest {
    pub repository: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub state: State,
    pub is_draft: bool,
    pub closes_issue: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct IssuePermissions {
    #[serde(rename = "setState")]
    pub set_state: bool,
    pub comment: bool,
    pub edit: bool,
    pub labels: bool,
    pub assignees: bool,
}

/// An issue as GitHub tells it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackedIssue {
    #[serde(flatten)]
    pub summary: IssueSummary,
    pub body: String,
    pub viewer: Option<String>,
    pub viewer_permissions: IssuePermissions,
    pub states: Vec<IssueState>,
    pub reactions: Vec<ReactionGroup>,
    pub comments: Vec<IssueComment>,
    pub comments_cursor: Option<String>,
    pub events: Vec<IssueEvent>,
    pub linked_pull_requests: Vec<LinkedPullRequest>,
}

/// Which issue, of which project.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct IssueScope {
    pub project_id: String,
    pub host: Option<String>,
    /// `owner/name`.
    pub scope: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct IssueRef {
    #[serde(flatten)]
    pub at: IssueScope,
    pub key: String,
}

/// An issue with where it was read from.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueDetail {
    #[serde(flatten)]
    pub issue: TrackedIssue,
    pub tracker: &'static str,
    pub host: String,
    pub scope: String,
    pub project_id: String,
    pub project_title: String,
    pub writable: bool,
    pub capabilities: Capabilities,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub create: bool,
    pub edit: bool,
    pub comment: bool,
    pub labels: bool,
    pub assignees: bool,
    pub reactions: bool,
    pub templates: bool,
    pub linked_pull_requests: bool,
    pub events: bool,
    pub search: bool,
}

pub const CAPABILITIES: Capabilities = Capabilities {
    create: true,
    edit: true,
    comment: true,
    labels: true,
    assignees: true,
    reactions: true,
    templates: true,
    linked_pull_requests: true,
    events: true,
    search: true,
};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct IssueListInput {
    /// `all`, `open` or `closed`.
    pub state: String,
    /// `all`, `assigned`, `authored` or `mentioned`.
    pub involvement: Option<String>,
    pub project_id: Option<String>,
    pub exclude_project_ids: Vec<String>,
    pub host: Option<String>,
    pub limit: Option<usize>,
    pub cursors: Option<BTreeMap<String, String>>,
    pub query: Option<String>,
    pub labels: Vec<String>,
    pub assignee: Option<String>,
    /// `updated` or `created`.
    pub sort: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueListEntry {
    #[serde(flatten)]
    pub summary: IssueSummary,
    pub tracker: &'static str,
    pub host: String,
    pub scope: String,
    pub project_id: String,
    pub project_title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackerSummary {
    pub tracker: &'static str,
    pub host: String,
    pub project_count: usize,
    pub capabilities: Option<Capabilities>,
    pub configured: bool,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueListError {
    pub project_id: String,
    pub project_title: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueListResult {
    pub viewers: BTreeMap<String, String>,
    pub trackers: Vec<TrackerSummary>,
    pub entries: Vec<IssueListEntry>,
    pub errors: Vec<IssueListError>,
    pub next_cursors: BTreeMap<String, String>,
    pub scopes: Vec<IssueScopeSeen>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueScopeSeen {
    pub project_id: String,
    pub tracker: &'static str,
    pub host: String,
    pub scope: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct IssueChange {
    pub title: Option<String>,
    pub body: Option<String>,
    pub labels: Option<Vec<String>>,
    pub assignees: Option<Vec<String>>,
}

/// An issue a pasted URL names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedIssue {
    pub project_id: String,
    pub tracker: &'static str,
    pub host: String,
    pub scope: String,
    pub key: String,
    pub writable: bool,
}

/// The two errors clients know.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IssueError {
    #[error("{message}")]
    Unavailable {
        /// `tool-missing`, `unauthenticated` or `tracker-unsupported`.
        reason: &'static str,
        message: &'static str,
    },
    #[error("Issue operation {operation} failed: {detail}")]
    Operation {
        operation: &'static str,
        detail: String,
        /// `not-found`, `read-only` or `rate-limited`.
        reason: Option<&'static str>,
        retry_at: Option<i64>,
    },
}

pub type Result<T, E = IssueError> = std::result::Result<T, E>;

fn unsupported_project() -> IssueError {
    IssueError::Unavailable {
        reason: "tracker-unsupported",
        message: "Issues cannot be browsed for this project yet.",
    }
}

pub(crate) fn refuse(operation: &'static str, detail: impl Into<String>) -> IssueError {
    IssueError::Operation {
        operation,
        detail: detail.into(),
        reason: None,
        retry_at: None,
    }
}

pub(crate) fn missing(operation: &'static str) -> IssueError {
    IssueError::Operation {
        operation,
        detail: "GitHub could not find the requested issue.".to_owned(),
        reason: Some("not-found"),
        retry_at: None,
    }
}

pub(crate) fn failed(operation: &'static str) -> impl Fn(Error) -> IssueError {
    move |error| {
        let (detail, reason) = match &error {
            Error::CliMissing { .. } => {
                return IssueError::Unavailable {
                    reason: "tool-missing",
                    message: "The tool this tracker is read through is not installed or set up.",
                };
            }
            Error::NotSignedIn { .. } | Error::Authentication { .. } => {
                return IssueError::Unavailable {
                    reason: "unauthenticated",
                    message: "This tracker has no working credentials.",
                };
            }
            Error::RateLimit { .. } | Error::Paused { .. } => (
                "GitHub API rate limit exceeded.".to_owned(),
                Some("rate-limited"),
            ),
            Error::NotFound { .. } => (
                "GitHub could not find the requested issue.".to_owned(),
                Some("not-found"),
            ),
            Error::Read { .. } => (
                format!("GitHub returned an unreadable {operation} response."),
                None,
            ),
            _ => ("The GitHub issue request failed.".to_owned(), None),
        };
        IssueError::Operation {
            operation,
            detail,
            reason,
            retry_at: error.retry_at(),
        }
    }
}

struct Shared {
    projects: Mutex<Vec<ProjectRepository>>,
    details: Cache<String, TrackedIssue>,
}

/// Issues across the projects. Clones share the cache.
#[derive(Clone)]
pub struct Issues {
    github: GitHub,
    shared: Arc<Shared>,
}

struct Served {
    project: ProjectRepository,
    scope: String,
    writable: bool,
}

impl Issues {
    #[must_use]
    pub fn new(github: GitHub) -> Self {
        Self {
            github,
            shared: Arc::new(Shared {
                projects: Mutex::default(),
                details: Cache::new(512),
            }),
        }
    }

    /// The projects and the repositories they are on.
    pub fn set_projects(&self, projects: Vec<ProjectRepository>) {
        *lock(&self.shared.projects) = projects;
    }

    fn serve(&self, at: &IssueScope) -> Result<Served> {
        let host = at.host.as_deref().map(|host| host.trim().to_lowercase());
        let scope = at.scope.trim();
        let projects = lock(&self.shared.projects);
        let mut on_host = projects.iter().filter(|project| {
            project.project_id == at.project_id
                && host
                    .as_deref()
                    .is_none_or(|host| project.host.eq_ignore_ascii_case(host))
        });
        let first = on_host.clone().next();
        let own = on_host.find(|project| project.repository.eq_ignore_ascii_case(scope));
        let project = own.or(first).ok_or_else(unsupported_project)?;
        Ok(Served {
            project: project.clone(),
            scope: scope.to_owned(),
            writable: own.is_some(),
        })
    }

    fn writable(&self, at: &IssueScope, operation: &'static str) -> Result<Served> {
        let served = self.serve(at)?;
        if served.writable {
            Ok(served)
        } else {
            Err(IssueError::Operation {
                operation,
                detail: "This issue belongs to a repository outside the selected project and cannot be changed from here.".to_owned(),
                reason: Some("read-only"),
                retry_at: None,
            })
        }
    }

    fn cache_key(served: &Served, key: &str) -> String {
        format!("{} {} {key}", served.project.host, served.scope).to_lowercase()
    }

    fn detail_of(served: Served, issue: TrackedIssue) -> IssueDetail {
        IssueDetail {
            issue,
            tracker: "github",
            host: served.project.host.to_lowercase(),
            scope: served.scope,
            project_id: served.project.project_id,
            project_title: served.project.project_title,
            writable: served.writable,
            capabilities: CAPABILITIES,
        }
    }

    pub async fn detail(&self, issue: &IssueRef, refresh: bool) -> Result<IssueDetail> {
        let served = self.serve(&issue.at)?;
        let key = Self::cache_key(&served, &issue.key);
        if refresh {
            self.shared.details.forget(|held| *held == key);
        }
        let host = served.project.host.clone();
        let read = self
            .shared
            .details
            .get(
                &key,
                |_| DETAIL_TTL,
                tracker::issue(&self.github, &host, &served.scope, &issue.key),
            )
            .await?;
        Ok(Self::detail_of(served, read))
    }

    pub async fn link_metadata(&self, issue: &IssueRef) -> Result<LinkMetadata> {
        let served = self.serve(&issue.at)?;
        tracker::link_metadata(
            &self.github,
            &served.project.host,
            &served.scope,
            &issue.key,
        )
        .await
    }

    /// The comments before `cursor`.
    pub async fn comments(
        &self,
        issue: &IssueRef,
        cursor: &str,
    ) -> Result<(Vec<IssueComment>, Option<String>)> {
        let served = self.serve(&issue.at)?;
        let host = &served.project.host;
        tracker::comments(&self.github, host, &served.scope, &issue.key, cursor).await
    }

    pub async fn templates(&self, at: &IssueScope) -> Result<TemplateList> {
        let served = self.serve(at)?;
        tracker::templates(&self.github, &served.project.host, &served.scope).await
    }

    pub async fn candidates(&self, at: &IssueScope) -> Result<Candidates> {
        let served = self.serve(at)?;
        interactive(tracker::candidates(
            &self.github,
            &served.project.host,
            &served.scope,
        ))
        .await
    }

    pub async fn create(
        &self,
        at: &IssueScope,
        title: &str,
        body: &str,
        labels: &[String],
        assignees: &[String],
    ) -> Result<CreateResult> {
        let served = self.writable(at, "create")?;
        interactive(tracker::create(
            &self.github,
            &served.project.host,
            &served.scope,
            title,
            body,
            labels,
            assignees,
        ))
        .await
    }

    pub async fn comment(&self, issue: &IssueRef, body: &str) -> Result<()> {
        let served = self.writable(&issue.at, "comment")?;
        if body.trim().is_empty() {
            return Err(refuse("comment", "A comment needs some text."));
        }
        let host = &served.project.host;
        let result = interactive(tracker::comment(
            &self.github,
            host,
            &served.scope,
            &issue.key,
            body,
        ))
        .await;
        self.forget(&served, &issue.key);
        result
    }

    pub async fn update(&self, issue: &IssueRef, change: &IssueChange) -> Result<()> {
        let served = self.writable(&issue.at, "update")?;
        if change.title.is_none()
            && change.body.is_none()
            && change.labels.is_none()
            && change.assignees.is_none()
        {
            return Err(refuse("update", "Nothing to change."));
        }
        let host = &served.project.host;
        let result = interactive(tracker::update(
            &self.github,
            host,
            &served.scope,
            &issue.key,
            change,
        ))
        .await;
        self.forget(&served, &issue.key);
        result
    }

    pub async fn set_state(&self, issue: &IssueRef, state: &str) -> Result<()> {
        let served = self.writable(&issue.at, "setState")?;
        let host = &served.project.host;
        let result = interactive(tracker::set_state(
            &self.github,
            host,
            &served.scope,
            &issue.key,
            state,
        ))
        .await;
        self.forget(&served, &issue.key);
        result
    }

    pub async fn react(
        &self,
        issue: &IssueRef,
        subject_id: Option<&str>,
        content: Reaction,
        reacted: bool,
    ) -> Result<()> {
        let served = self.writable(&issue.at, "react")?;
        let host = &served.project.host;
        let result = interactive(tracker::react(
            &self.github,
            host,
            &served.scope,
            &issue.key,
            subject_id,
            content,
            reacted,
        ))
        .await;
        self.forget(&served, &issue.key);
        result
    }

    fn forget(&self, served: &Served, issue: &str) {
        let key = Self::cache_key(served, issue);
        self.shared.details.forget(|held| *held == key);
    }

    pub async fn list(&self, input: &IssueListInput) -> Result<IssueListResult> {
        let limit = input.limit.unwrap_or(DEFAULT_LIST_LIMIT);
        let involvement = input.involvement.as_deref().unwrap_or("all");
        let sort = input.sort.as_deref().unwrap_or("updated");
        let host = input.host.as_deref().map(|host| host.trim().to_lowercase());
        let projects: Vec<ProjectRepository> = lock(&self.shared.projects)
            .iter()
            .filter(|project| {
                input
                    .project_id
                    .as_ref()
                    .is_none_or(|id| *id == project.project_id)
                    && !input.exclude_project_ids.contains(&project.project_id)
                    && host
                        .as_deref()
                        .is_none_or(|host| project.host.eq_ignore_ascii_case(host))
            })
            .cloned()
            .collect();

        let mut result = IssueListResult::default();
        let mut seen = HashSet::new();
        let scopes: Vec<&ProjectRepository> = projects
            .iter()
            .filter(|project| seen.insert(project.cursor_key()))
            .collect();
        let mut counted = HashSet::new();
        for project in &projects {
            let host = project.host.to_lowercase();
            if !counted.insert((host.clone(), project.project_id.clone())) {
                continue;
            }
            match result.trackers.iter_mut().find(|held| held.host == host) {
                Some(held) => held.project_count += 1,
                None => result.trackers.push(TrackerSummary {
                    tracker: "github",
                    host,
                    project_count: 1,
                    capabilities: Some(CAPABILITIES),
                    configured: true,
                    detail: None,
                }),
            }
        }
        result.scopes = scopes
            .iter()
            .map(|project| IssueScopeSeen {
                project_id: project.project_id.clone(),
                tracker: "github",
                host: project.host.to_lowercase(),
                scope: project.repository.clone(),
            })
            .collect();

        // Who "me" is on each host, asked once.
        let mut viewers: HashMap<String, Result<String>> = HashMap::new();
        if involvement != "all" {
            for project in &scopes {
                let host = project.host.to_lowercase();
                if let Entry::Vacant(slot) = viewers.entry(host) {
                    let viewer = tracker::viewer(&self.github, slot.key()).await;
                    if let Ok(viewer) = &viewer {
                        result.viewers.insert(slot.key().clone(), viewer.clone());
                    }
                    slot.insert(viewer);
                }
            }
        }

        let mut reads = Vec::new();
        for project in &scopes {
            let key = project.cursor_key();
            let cursor = match &input.cursors {
                Some(cursors) => match cursors.get(&key) {
                    Some(cursor) => Some(cursor.clone()),
                    None => continue,
                },
                None => None,
            };
            let viewer = viewers.get(&project.host.to_lowercase()).cloned();
            reads.push((*project, key, cursor, viewer));
        }
        let mut unusable: HashMap<String, String> = HashMap::new();
        let mut usable = HashSet::new();
        for chunk in reads.chunks(SCOPE_CONCURRENCY) {
            let pages = join_all(
                chunk
                    .iter()
                    .map(|(project, _, cursor, viewer)| async {
                        let viewer = viewer.clone().transpose()?;
                        let search = tracker::Search {
                            scope: &project.repository,
                            state: &input.state,
                            involvement: viewer.as_deref().map(|viewer| (involvement, viewer)),
                            labels: &input.labels,
                            assignee: input.assignee.as_deref(),
                            query: input.query.as_deref(),
                            sort,
                        };
                        tracker::search(
                            &self.github,
                            &project.host,
                            &search,
                            cursor.as_deref(),
                            limit,
                        )
                        .await
                    })
                    .collect(),
            )
            .await;
            for ((project, key, cursor, _), page) in chunk.iter().zip(pages) {
                let host = project.host.to_lowercase();
                match page {
                    Ok((items, next)) => {
                        usable.insert(host.clone());
                        result
                            .entries
                            .extend(items.into_iter().map(|summary| IssueListEntry {
                                summary,
                                tracker: "github",
                                host: host.clone(),
                                scope: project.repository.clone(),
                                project_id: project.project_id.clone(),
                                project_title: project.project_title.clone(),
                            }));
                        if let Some(next) = next {
                            result.next_cursors.insert(key.clone(), next);
                        }
                    }
                    Err(error) => {
                        if let Some(cursor) = cursor {
                            result.next_cursors.insert(key.clone(), cursor.clone());
                        }
                        let message = match &error {
                            IssueError::Unavailable { message, .. } => {
                                unusable.insert(host.clone(), (*message).to_owned());
                                (*message).to_owned()
                            }
                            IssueError::Operation { detail, .. } => {
                                usable.insert(host.clone());
                                detail.clone()
                            }
                        };
                        let forked = projects.iter().any(|other| {
                            other.project_id == project.project_id
                                && other.repository != project.repository
                        });
                        result.errors.push(IssueListError {
                            project_id: project.project_id.clone(),
                            project_title: if forked {
                                format!("{} ({})", project.project_title, project.repository)
                            } else {
                                project.project_title.clone()
                            },
                            message,
                        });
                    }
                }
            }
        }
        for tracker in &mut result.trackers {
            if !usable.contains(&tracker.host)
                && let Some(detail) = unusable.get(&tracker.host)
            {
                tracker.configured = false;
                tracker.detail = Some(detail.clone());
            }
        }
        let time = |entry: &IssueListEntry| {
            let at = if sort == "created" {
                &entry.summary.created_at
            } else {
                &entry.summary.updated_at
            };
            (crate::time::parse_ms(at).unwrap_or(i64::MIN), at.clone())
        };
        result
            .entries
            .sort_by_cached_key(|entry| std::cmp::Reverse(time(entry)));
        Ok(result)
    }

    /// The project that serves an issue URL, preferring `preferred`.
    pub fn resolve_url(&self, url: &str, preferred: Option<&str>) -> Result<ResolvedIssue> {
        let unknown = || IssueError::Operation {
            operation: "resolveUrl",
            detail: "This is not a recognised issue URL.".to_owned(),
            reason: Some("not-found"),
            retry_at: None,
        };
        let parsed = url::Url::parse(url).map_err(|_| unknown())?;
        let mut host = parsed.host_str().ok_or_else(unknown)?.to_lowercase();
        if let Some(port) = parsed.port() {
            host = format!("{host}:{port}");
        }
        let parts: Vec<&str> = parsed.path().split('/').collect();
        let (scope, key) = match parts.as_slice() {
            ["", owner, name, "issues", key, ..] if key.parse::<u64>().is_ok_and(|key| key > 0) => {
                (format!("{owner}/{name}"), (*key).to_owned())
            }
            _ => return Err(unknown()),
        };
        let projects = lock(&self.shared.projects);
        let on_host: Vec<&ProjectRepository> = projects
            .iter()
            .filter(|project| project.host.eq_ignore_ascii_case(&host))
            .collect();
        if on_host.is_empty() && !crate::source::remotes::is_github_host(&host) {
            return Err(unknown());
        }
        let pick = |candidates: &[&ProjectRepository]| {
            candidates
                .iter()
                .find(|project| Some(project.project_id.as_str()) == preferred)
                .or_else(|| candidates.first())
                .map(|project| (*project).clone())
        };
        let own: Vec<&ProjectRepository> = on_host
            .iter()
            .copied()
            .filter(|project| project.repository.eq_ignore_ascii_case(&scope))
            .collect();
        let writable = !own.is_empty();
        let lender = pick(&own).or_else(|| pick(&on_host)).ok_or_else(|| {
            refuse(
                "resolveUrl",
                format!(
                    "No project in T3 Code is on {host}. Add any {host} project to read its issues."
                ),
            )
        })?;
        Ok(ResolvedIssue {
            scope: if writable { lender.repository } else { scope },
            project_id: lender.project_id,
            tracker: "github",
            host,
            key,
            writable,
        })
    }
}
