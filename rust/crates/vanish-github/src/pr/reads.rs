//! The reads a client or an agent makes, with their caching.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::api::{interactive, is_interactive};
use crate::error::Error;
use crate::model::{
    Activity, Actor, Artifacts, Check, CheckLog, CheckReference, CheckRerun, CheckStatus, Checks,
    ChecksState, Detail, DiffSlice, FileContents, FilesViewed, Involvement, Label, ListFilters,
    ListItem, ListState, Mergeability, Page, Preview, ReferenceCandidate, ReviewDecision, Stack,
    StackMembership, State, Summary, ThreadCommentsPage,
};
use crate::pr::api::WorkflowRun;
use crate::pr::breakdown::{ChangeBreakdown, summarize};
use crate::pr::checks::join_all;
use crate::pr::decode::{self, WatchFingerprint};
use crate::pr::listing::ListQuery;
use crate::pr::service::{
    self as ttl, Key, ProjectRepository, PullRequestRef, PullRequests, Resolved, Result, failed,
    refuse,
};
use crate::time;

const DEFAULT_LIST_LIMIT: usize = 99;
const SEARCH_CHUNK: usize = 100;
const FILTERED_LIST_READS: usize = 5;
const DEFAULT_CHECK_LOGS: usize = 5;
const SEARCH_COVERAGE_TTL: Duration = Duration::from_secs(3600);
const MERGEABILITY_DELAY: Duration = Duration::from_millis(350);
const MERGEABILITY_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ListInput {
    pub state: ListState,
    pub involvement: Option<Involvement>,
    pub filters: Option<ListFilters>,
    pub project_id: Option<String>,
    pub project_ids: Option<Vec<String>>,
    pub host: Option<String>,
    pub limit: Option<usize>,
    pub query: Option<String>,
    pub cursors: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListEntry {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stack: Option<StackMembership>,
    pub viewer: String,
    pub provider: &'static str,
    pub host: String,
    pub project_id: String,
    pub project_title: String,
    pub repository: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub author: Option<Actor>,
    pub head_branch: String,
    pub base_branch: String,
    pub state: State,
    pub is_draft: bool,
    pub mergeability: Mergeability,
    pub additions: u64,
    pub deletions: u64,
    pub created_at: String,
    pub updated_at: String,
    pub observed_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checks_state: Option<ChecksState>,
    pub viewer_review_requested: bool,
    pub labels: Vec<Label>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_decision: Option<ReviewDecision>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListError {
    pub project_id: String,
    pub project_title: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSummary {
    pub host: String,
    pub kind: &'static str,
    pub searches_on_host: bool,
    pub actions: Vec<&'static str>,
    pub project_count: usize,
    pub configured: bool,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListResult {
    pub viewers: BTreeMap<String, String>,
    pub providers: Vec<ProviderSummary>,
    pub entries: Vec<ListEntry>,
    pub errors: Vec<ListError>,
    pub truncated: bool,
    pub next_cursors: BTreeMap<String, String>,
}

const ACTIONS: [&str; 11] = [
    "merge",
    "ready",
    "draft",
    "close",
    "reopen",
    "enable-auto-merge",
    "disable-auto-merge",
    "revert",
    "approve-workflows",
    "update-branch",
    "delete-branch",
];

/// Where a list stopped: `updatedBefore|delivered|numbers at that time`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Cursor {
    updated_before: String,
    delivered: u64,
    seen_at: Vec<u64>,
}

impl Cursor {
    fn parse(raw: &str) -> Option<Self> {
        let mut parts = raw.split('|');
        let updated_before = parts.next()?;
        time::parse_ms(updated_before)?;
        let number = |text: &str| {
            (text.len() <= 9 && text.bytes().all(|b| b.is_ascii_digit()))
                .then(|| text.parse::<u64>().ok())
                .flatten()
        };
        let delivered = number(parts.next()?)?;
        let seen = parts.next()?;
        let seen_at = if seen.is_empty() {
            Vec::new()
        } else {
            seen.split(',').map(number).collect::<Option<Vec<_>>>()?
        };
        Some(Self {
            updated_before: updated_before.to_owned(),
            delivered,
            seen_at,
        })
    }

    /// The cursor after `fetched`, of which `delivered` rows were new.
    fn after(previous: Option<&Self>, fetched: &[&ListItem], delivered: usize) -> Option<String> {
        let boundary = fetched.iter().map(|item| item.updated_at.as_str()).min()?;
        let mut seen: Vec<u64> = previous
            .filter(|cursor| cursor.updated_before == boundary)
            .map(|cursor| cursor.seen_at.clone())
            .unwrap_or_default();
        for item in fetched.iter().filter(|item| item.updated_at == boundary) {
            if !seen.contains(&item.number) {
                seen.push(item.number);
            }
        }
        let seen: Vec<String> = seen.iter().map(u64::to_string).collect();
        Some(format!(
            "{boundary}|{}|{}",
            previous.map_or(0, |c| c.delivered) + delivered as u64,
            seen.join(",")
        ))
    }

    fn repeats(&self, item: &ListItem) -> bool {
        item.updated_at == self.updated_before && self.seen_at.contains(&item.number)
    }
}

/// What the search itself cannot be trusted to have filtered.
fn matches_filters(item: &ListItem, filters: Option<&ListFilters>, viewer: &str) -> bool {
    let Some(filters) = filters else { return true };
    let draft = match filters.draft.as_deref() {
        Some("only") => item.is_draft,
        Some("hide") => !item.is_draft,
        _ => true,
    };
    let author = filters
        .author
        .as_deref()
        .map(str::trim)
        .is_none_or(|wanted| {
            let wanted = wanted.strip_prefix('@').unwrap_or(wanted);
            let wanted = if wanted.eq_ignore_ascii_case("me") {
                viewer
            } else {
                wanted
            };
            wanted.is_empty()
                || item
                    .author
                    .as_ref()
                    .is_some_and(|author| author.login.eq_ignore_ascii_case(wanted))
        });
    let has = |name: &String| {
        item.labels
            .iter()
            .any(|l| l.name.eq_ignore_ascii_case(name))
    };
    draft
        && author
        && filters
            .labels
            .iter()
            .flatten()
            .all(|group| group.iter().any(has))
        && !filters.excluded_labels.iter().flatten().any(has)
}

fn entry(project: &ProjectRepository, item: ListItem, viewer: &str, observed_at: i64) -> ListEntry {
    let own = item
        .author
        .as_ref()
        .is_some_and(|author| author.login.eq_ignore_ascii_case(viewer));
    let requested = !own
        && item
            .review_request_logins
            .iter()
            .any(|login| login.eq_ignore_ascii_case(viewer));
    ListEntry {
        stack: item.stack,
        viewer: viewer.to_owned(),
        provider: "github",
        host: project.host.to_lowercase(),
        project_id: project.project_id.clone(),
        project_title: project.project_title.clone(),
        repository: project.repository.clone(),
        number: item.number,
        title: item.title,
        url: item.url,
        author: item
            .author
            .map(|author| with_avatar(author, None, &project.host)),
        head_branch: item.head_branch,
        base_branch: item.base_branch,
        state: item.state,
        is_draft: item.is_draft,
        mergeability: item.mergeability,
        additions: item.additions,
        deletions: item.deletions,
        created_at: item.created_at,
        updated_at: item.updated_at,
        observed_at,
        checks_state: item.checks_state,
        viewer_review_requested: requested,
        labels: item.labels,
        review_decision: item.review_decision,
    }
}

/// GitHub serves an avatar for every user login; app logins have no profile page.
pub(crate) fn with_avatar(
    mut actor: Actor,
    known: Option<(&HashMap<String, String>, &HashSet<String>)>,
    host: &str,
) -> Actor {
    if actor.avatar_url.is_some() {
        return actor;
    }
    if let Some((avatars, bots)) = known {
        if let Some(url) = avatars.get(&actor.login) {
            actor.avatar_url = Some(url.clone());
            return actor;
        }
        if bots.contains(&actor.login) {
            return actor;
        }
    }
    let login = &actor.login;
    let plain = !login.is_empty()
        && login.len() <= 39
        && !login.starts_with('-')
        && login
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if plain && actor.is_bot != Some(true) {
        actor.avatar_url = Some(format!("https://{host}/{login}.png?size=80"));
    }
    actor
}

fn read_message(repository: &str, error: &Error) -> (String, Option<&'static str>) {
    let reason = match error {
        Error::CliMissing { .. } => Some("missing-tool"),
        Error::NotSignedIn { .. } | Error::Authentication { .. } => Some("unauthenticated"),
        Error::RateLimit { .. } | Error::Paused { .. } => Some("rate-limited"),
        Error::NotFound { .. } => Some("not-found"),
        Error::Response { status: 403, .. } => Some("forbidden"),
        _ => None,
    };
    let message = match (error.retry_at(), error) {
        (Some(retry_at), _) if error.is_rate_limited() => format!(
            "Reads of {repository} are paused due to a rate limit. {}",
            time::retry_hint(retry_at)
        ),
        (
            _,
            Error::NotFound {
                host,
                account,
                repository_visible: false,
                ..
            },
        ) => format!(
            "{repository} could not be read. {}",
            crate::error::access_hint(host, account.as_deref())
        ),
        _ => format!("{repository} could not be read."),
    };
    (message, reason)
}

struct Batch {
    key: String,
    entries: Vec<ListEntry>,
    error: Option<ListError>,
    truncated: bool,
    next: Option<String>,
}

#[derive(Clone)]
struct Listing<'a> {
    input: &'a ListInput,
    cursors: BTreeMap<String, Cursor>,
}

impl Listing<'_> {
    fn query(&self, viewer: &str, cursor: Option<&Cursor>, seen: Vec<(String, u64)>) -> ListQuery {
        ListQuery {
            state: self.input.state,
            involvement: self.input.involvement.unwrap_or_default(),
            viewer: viewer.to_owned(),
            text: self.input.query.clone(),
            filters: self.input.filters.clone().unwrap_or_default(),
            limit: self.input.limit.unwrap_or(DEFAULT_LIST_LIMIT),
            updated_before: cursor.map(|c| c.updated_before.clone()),
            seen,
        }
    }
}

impl PullRequests {
    /// The pull requests of the selected projects, newest first.
    pub async fn list(&self, input: &ListInput) -> Result<ListResult> {
        let key = serde_json::to_string(input).unwrap_or_default();
        self.inner
            .caches
            .lists
            .get(
                &key,
                |result| {
                    // A page with a failed repository is not worth keeping.
                    if result.errors.is_empty() || input.cursors.is_none() {
                        ttl::LIST_TTL
                    } else {
                        Duration::ZERO
                    }
                },
                self.list_uncached(input),
            )
            .await
    }

    async fn list_uncached(&self, input: &ListInput) -> Result<ListResult> {
        let mut cursors = BTreeMap::new();
        for (key, raw) in input.cursors.iter().flatten() {
            let cursor = Cursor::parse(raw).ok_or_else(|| {
                refuse(
                    "list",
                    "The list could not be carried on from where it left off.",
                )
            })?;
            cursors.insert(key.clone(), cursor);
        }
        let listing = Listing { input, cursors };
        let all = self.projects();
        let mut seen = HashSet::new();
        let projects: Vec<&ProjectRepository> = all
            .iter()
            .filter(|p| {
                input
                    .project_id
                    .as_ref()
                    .is_none_or(|id| p.project_id == *id)
            })
            .filter(|p| {
                input
                    .project_ids
                    .as_ref()
                    .is_none_or(|ids| ids.contains(&p.project_id))
            })
            .filter(|p| {
                input
                    .host
                    .as_ref()
                    .is_none_or(|h| p.host.eq_ignore_ascii_case(h))
            })
            .filter(|p| seen.insert(p.cursor_key()))
            .collect();
        let mut hosts: BTreeMap<String, usize> = BTreeMap::new();
        for project in &projects {
            *hosts.entry(project.host.to_lowercase()).or_default() += 1;
        }
        let selected: Vec<&ProjectRepository> = projects
            .iter()
            .copied()
            .filter(|p| input.cursors.is_none() || listing.cursors.contains_key(&p.cursor_key()))
            .collect();

        let mut result = ListResult::default();
        let mut blocking = None;
        let mut batches = Vec::new();
        for (host, project_count) in &hosts {
            let viewer = self.inner.api.identity(host).await;
            result.providers.push(ProviderSummary {
                host: host.clone(),
                kind: "github",
                searches_on_host: true,
                actions: ACTIONS.to_vec(),
                project_count: *project_count,
                configured: viewer.is_ok(),
                detail: viewer
                    .as_ref()
                    .err()
                    .map(|error| failed("list")(error.clone()).to_string()),
            });
            let group: Vec<&ProjectRepository> = selected
                .iter()
                .copied()
                .filter(|p| p.host.eq_ignore_ascii_case(host))
                .collect();
            match viewer {
                Ok(identity) => {
                    result.viewers.insert(host.clone(), identity.viewer.clone());
                    batches.extend(
                        self.read_host(&listing, host, &group, &identity.viewer)
                            .await,
                    );
                }
                Err(error) => {
                    for project in &group {
                        let key = project.cursor_key();
                        if let Some(raw) = input.cursors.as_ref().and_then(|c| c.get(&key)) {
                            result.next_cursors.insert(key, raw.clone());
                        }
                        result.errors.push(ListError {
                            project_id: project.project_id.clone(),
                            project_title: project.project_title.clone(),
                            message: read_message(&project.repository, &error).0,
                            reason: None,
                        });
                    }
                    if !group.is_empty() {
                        blocking.get_or_insert(error);
                    }
                }
            }
        }
        if result.viewers.is_empty()
            && let Some(error) = blocking
        {
            return Err(failed("list")(error));
        }
        for batch in batches {
            result.truncated |= batch.truncated;
            result.entries.extend(batch.entries);
            result.errors.extend(batch.error);
            if let Some(next) = batch.next {
                result.next_cursors.insert(batch.key, next);
            }
        }
        result.truncated |= !result.next_cursors.is_empty();
        result
            .entries
            .sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        Ok(result)
    }

    async fn read_host(
        &self,
        listing: &Listing<'_>,
        host: &str,
        projects: &[&ProjectRepository],
        viewer: &str,
    ) -> Vec<Batch> {
        // Repositories carried on from the same moment can share one search.
        let mut together: BTreeMap<String, Vec<&ProjectRepository>> = BTreeMap::new();
        for project in projects {
            let at = listing
                .cursors
                .get(&project.cursor_key())
                .map(|c| c.updated_before.clone())
                .unwrap_or_default();
            together.entry(at).or_default().push(project);
        }
        let chunks = together
            .values()
            .flat_map(|group| group.chunks(SEARCH_CHUNK));
        let reads = chunks
            .map(|chunk| self.read_together(listing, host, chunk, viewer))
            .collect();
        join_all(reads).await.into_iter().flatten().collect()
    }

    async fn read_together(
        &self,
        listing: &Listing<'_>,
        host: &str,
        chunk: &[&ProjectRepository],
        viewer: &str,
    ) -> Vec<Batch> {
        let repositories: Vec<&str> = chunk.iter().map(|p| p.repository.as_str()).collect();
        let first = chunk
            .first()
            .and_then(|p| listing.cursors.get(&p.cursor_key()));
        let seen = chunk
            .iter()
            .filter_map(|p| Some((p, listing.cursors.get(&p.cursor_key())?)))
            .flat_map(|(p, cursor)| {
                let repository = p.repository.to_lowercase();
                cursor.seen_at.iter().map(move |n| (repository.clone(), *n))
            })
            .collect();
        let query = listing.query(viewer, first, seen);
        let Ok(mut found) = self
            .inner
            .listings
            .across(host, &repositories, &query)
            .await
        else {
            let reads = chunk
                .iter()
                .map(|project| self.read_repository(listing, project, viewer))
                .collect();
            return join_all(reads).await;
        };
        let observed_at = time::now_ms();
        let unresolved = self
            .unresolved_by_search(host, &repositories, &found.items, viewer)
            .await;
        self.settle_mergeability(host, &mut found.items).await;
        let boundary = found
            .items
            .iter()
            .map(|(_, item)| item.updated_at.clone())
            .min();
        let mut rows: HashMap<String, Vec<ListItem>> = HashMap::new();
        for (repository, mut item) in found.items {
            if listing.input.involvement == Some(Involvement::Reviewing)
                && !item
                    .review_request_logins
                    .iter()
                    .any(|l| l.eq_ignore_ascii_case(viewer))
            {
                item.review_request_logins.push(viewer.to_owned());
            }
            rows.entry(repository.trim().to_lowercase())
                .or_default()
                .push(item);
        }
        let mut batches = Vec::with_capacity(chunk.len());
        for project in chunk {
            let repository = project.repository.trim().to_lowercase();
            let fetched = rows.remove(&repository).unwrap_or_default();
            if fetched.is_empty() && unresolved.contains(&repository) {
                batches.push(self.read_repository(listing, project, viewer).await);
                continue;
            }
            let cursor = listing.cursors.get(&project.cursor_key());
            let fresh: Vec<ListItem> = fetched
                .iter()
                .filter(|item| cursor.is_none_or(|c| !c.repeats(item)))
                .cloned()
                .collect();
            let next = match (&boundary, found.truncated) {
                (Some(boundary), true) => {
                    let at: Vec<&ListItem> = fetched.iter().collect();
                    let mut seen = cursor
                        .filter(|c| c.updated_before == *boundary)
                        .map(|c| c.seen_at.clone())
                        .unwrap_or_default();
                    seen.extend(
                        at.iter()
                            .filter(|i| i.updated_at == *boundary)
                            .map(|i| i.number),
                    );
                    seen.sort_unstable();
                    seen.dedup();
                    let seen: Vec<String> = seen.iter().map(u64::to_string).collect();
                    Some(format!(
                        "{boundary}|{}|{}",
                        cursor.map_or(0, |c| c.delivered) + fresh.len() as u64,
                        seen.join(",")
                    ))
                }
                _ => None,
            };
            batches.push(Batch {
                key: project.cursor_key(),
                entries: fresh
                    .into_iter()
                    .filter(|item| matches_filters(item, listing.input.filters.as_ref(), viewer))
                    .map(|item| entry(project, item, viewer, observed_at))
                    .collect(),
                error: None,
                truncated: found.truncated,
                next,
            });
        }
        batches
    }

    /// Repositories that answered nothing and that search does not index at all.
    async fn unresolved_by_search(
        &self,
        host: &str,
        repositories: &[&str],
        found: &[(String, ListItem)],
        viewer: &str,
    ) -> HashSet<String> {
        let coverage = &self.inner.caches.coverage;
        let key = |repository: &str| format!("{host} {}", repository.trim().to_lowercase());
        for (repository, _) in found {
            coverage.put(key(repository), true, SEARCH_COVERAGE_TTL);
        }
        let answered: HashSet<String> =
            found.iter().map(|(r, _)| r.trim().to_lowercase()).collect();
        let probes = repositories
            .iter()
            .filter(|r| !answered.contains(&r.trim().to_lowercase()))
            .map(async |repository| {
                let query = ListQuery {
                    state: ListState::All,
                    involvement: Involvement::All,
                    viewer: viewer.to_owned(),
                    text: None,
                    filters: ListFilters::default(),
                    limit: 1,
                    updated_before: None,
                    seen: Vec::new(),
                };
                let covered = coverage
                    .get(&key(repository), |_| SEARCH_COVERAGE_TTL, async {
                        self.inner
                            .listings
                            .across(host, &[repository], &query)
                            .await
                            .map(|batch| !batch.items.is_empty())
                    })
                    .await;
                (repository.trim().to_lowercase(), covered.unwrap_or(false))
            })
            .collect();
        join_all(probes)
            .await
            .into_iter()
            .filter_map(|(repository, covered)| (!covered).then_some(repository))
            .collect()
    }

    /// GitHub computes mergeability after it is first asked, so ask once more shortly after.
    async fn settle_mergeability(&self, host: &str, items: &mut [(String, ListItem)]) {
        let ids: Vec<String> = items
            .iter()
            .filter(|(_, i)| i.state == State::Open && i.mergeability == Mergeability::Unknown)
            .filter_map(|(_, i)| i.node_id.clone())
            .collect();
        if ids.is_empty() {
            return;
        }
        tokio::time::sleep(MERGEABILITY_DELAY).await;
        let read = tokio::time::timeout(
            MERGEABILITY_TIMEOUT,
            self.inner.api.mergeability(host, &ids),
        );
        let Ok(Ok(nodes)) = read.await else { return };
        for node in nodes {
            let text = |key: &str| node.get(key).and_then(|v| v.as_str()).unwrap_or_default();
            if let Some((_, item)) = items.iter_mut().find(|(_, item)| {
                item.node_id.as_deref() == Some(text("id"))
                    && item.head_branch == text("headRefName")
                    && item.base_branch == text("baseRefName")
                    && item.updated_at == text("updatedAt")
            }) {
                item.mergeability = decode::mergeability(text("mergeable"));
            }
        }
    }

    async fn read_repository(
        &self,
        listing: &Listing<'_>,
        project: &ProjectRepository,
        viewer: &str,
    ) -> Batch {
        let key = project.cursor_key();
        let filters = listing.input.filters.as_ref();
        let limit = listing.input.limit.unwrap_or(DEFAULT_LIST_LIMIT);
        let mut cursor = listing.cursors.get(&key).cloned();
        let mut entries = Vec::new();
        let mut reads = 0;
        loop {
            let query = listing.query(viewer, cursor.as_ref(), Vec::new());
            let host = project.host.to_lowercase();
            let batch = match self
                .inner
                .listings
                .repository(&host, &project.repository, &query)
                .await
            {
                Ok(batch) => batch,
                Err(error) => {
                    let carried = listing.input.cursors.as_ref().and_then(|c| c.get(&key));
                    let (message, reason) = read_message(&project.repository, &error);
                    return Batch {
                        error: (reads == 0).then(|| ListError {
                            project_id: project.project_id.clone(),
                            project_title: project.project_title.clone(),
                            message,
                            reason,
                        }),
                        truncated: carried.is_some() || !entries.is_empty(),
                        next: carried.cloned(),
                        key,
                        entries,
                    };
                }
            };
            reads += 1;
            let observed_at = time::now_ms();
            let fresh: Vec<&ListItem> = batch
                .items
                .iter()
                .filter(|item| cursor.as_ref().is_none_or(|c| !c.repeats(item)))
                .collect();
            let fetched: Vec<&ListItem> = batch.items.iter().collect();
            let next = (batch.continues && batch.truncated)
                .then(|| Cursor::after(cursor.as_ref(), &fetched, fresh.len()))
                .flatten();
            entries.extend(
                fresh
                    .into_iter()
                    .filter(|item| matches_filters(item, filters, viewer))
                    .map(|item| entry(project, item.clone(), viewer, observed_at)),
            );
            // A filter can empty a page, so a filtered list reads on until it has a screenful.
            let parsed = next.as_deref().and_then(Cursor::parse);
            if filters.is_none()
                || parsed.is_none()
                || entries.len() >= limit
                || reads >= FILTERED_LIST_READS
            {
                return Batch {
                    key,
                    entries,
                    error: None,
                    truncated: batch.truncated,
                    next,
                };
            }
            cursor = parsed;
        }
    }

    /// Additions and deletions for rows a list did not count.
    pub async fn list_stats(&self, refs: &[PullRequestRef]) -> Vec<DiffStat> {
        let mut out = Vec::new();
        let mut missing: BTreeMap<String, Vec<(PullRequestRef, Resolved)>> = BTreeMap::new();
        for reference in refs {
            let Ok(resolved) = self.resolve(reference) else {
                continue;
            };
            match self.inner.caches.stats.peek_fresh(&resolved.key) {
                Some(stat) => out.push(DiffStat::of(reference, stat)),
                None => missing
                    .entry(resolved.target.host.clone())
                    .or_default()
                    .push((reference.clone(), resolved)),
            }
        }
        for (host, wanted) in missing {
            let changes: Vec<(String, u64)> = wanted
                .iter()
                .map(|(_, r)| (r.target.repository.clone(), r.target.number))
                .collect();
            let Ok(stats) = self.inner.api.stats(&host, &changes).await else {
                continue;
            };
            for (reference, resolved) in wanted {
                let found = stats.iter().find(|(repository, number, ..)| {
                    repository.eq_ignore_ascii_case(&resolved.target.repository)
                        && *number == resolved.target.number
                });
                if let Some((_, _, additions, deletions)) = found {
                    let stat = (*additions, *deletions);
                    self.inner
                        .caches
                        .stats
                        .put(resolved.key, stat, ttl::STATS_TTL);
                    out.push(DiffStat::of(&reference, stat));
                }
            }
        }
        out
    }

    async fn workflow_runs(
        &self,
        resolved: &Resolved,
        core: &decode::Core,
        known: Option<&(String, Vec<serde_json::Value>)>,
    ) -> Result<(Vec<WorkflowRun>, bool, Vec<WorkflowRun>), Error> {
        let target = &resolved.target;
        if core.item.state != State::Open {
            return Ok((Vec::new(), false, Vec::new()));
        }
        let approvals = async {
            let (Some(sha), Some(owner)) = (&core.head_sha, &core.head_repository_owner) else {
                return Ok((Vec::new(), true));
            };
            let known = known
                .filter(|(held, _)| held == sha)
                .map(|(_, runs)| runs.as_slice());
            let read = self.inner.api.runs_awaiting_approval(
                target,
                sha,
                &core.item.head_branch,
                owner,
                core.is_cross_repository,
                known,
            );
            match read.await {
                Ok(runs) => Ok((runs, false)),
                Err(error) if error.is_rate_limited() => Err(error),
                Err(_) => Ok((Vec::new(), true)),
            }
        };
        let unfinished = async {
            let Some(sha) = &core.head_sha else {
                return Ok(Vec::new());
            };
            match self.inner.api.unfinished_runs(target, sha).await {
                Err(error) if error.is_rate_limited() => Err(error),
                read => Ok(read.unwrap_or_default()),
            }
        };
        let (approvals, unfinished) = tokio::join!(approvals, unfinished);
        let (approvals, unavailable) = approvals?;
        Ok((approvals, unavailable, unfinished?))
    }

    async fn read_detail(&self, resolved: &Resolved) -> Result<Detail> {
        let target = &resolved.target;
        let fail = failed("detail");
        let (core, viewer) = tokio::join!(
            self.inner.api.detail(target),
            self.inner.api.identity(&target.host)
        );
        let core = core.map_err(&fail)?;
        let viewer = viewer.ok().map(|identity| identity.viewer);
        let (approvals, unavailable, unfinished) = self
            .workflow_runs(resolved, &core, None)
            .await
            .map_err(&fail)?;
        let checks = assemble_checks(core.checks.clone(), &unfinished, &approvals, unavailable);
        let mut access = core.access.clone();
        access.can_update_branch = core.viewer_can_update_branch;
        let mut permissions = decode::permissions(&access);
        permissions.maintainer_edits = Some(core.can_edit_maintainer_edits);
        let item = core.item;
        let host = &target.host;
        let mut reviewers: Vec<Actor> = item
            .review_request_logins
            .iter()
            .map(|login| Actor {
                login: login.clone(),
                ..Actor::default()
            })
            .collect();
        reviewers.extend(core.review_request_teams);
        Ok(Detail {
            provider: "github".to_owned(),
            capabilities: capabilities(),
            project_id: resolved.project.project_id.clone(),
            project_title: resolved.project.project_title.clone(),
            workspace_root: resolved.project.cwd.display().to_string(),
            repository: target.repository.clone(),
            number: item.number,
            title: item.title,
            body: core.body,
            url: item.url,
            author: item.author.map(|author| with_avatar(author, None, host)),
            state: item.state,
            is_draft: item.is_draft,
            mergeability: item.mergeability,
            additions: item.additions,
            deletions: item.deletions,
            changed_files: core.changed_files,
            head_branch: item.head_branch,
            head_repository_name_with_owner: core.head_repository,
            head_sha: core.head_sha,
            base_branch: item.base_branch,
            created_at: item.created_at,
            updated_at: item.updated_at,
            observed_at: time::now_ms(),
            merged_at: core.merged_at,
            merge_commit_sha: core.merge_commit_sha,
            merged_by: core.merged_by,
            closed_at: core.closed_at,
            reviewers,
            labels: item.labels,
            checks,
            merge_capabilities: core.merge_capabilities,
            viewer_permissions: permissions,
            viewer,
            base_comparison: match core.behind_by {
                None => "unknown",
                Some(0) => "up-to-date",
                Some(_) => "behind",
            }
            .to_owned(),
            behind_by: core.behind_by,
            auto_merge_enabled: core.auto_merge_enabled,
            auto_merge_method: core.auto_merge_method,
            merge_queue: core.merge_queue,
            maintainer_can_modify: core.maintainer_can_modify,
            workflow_approvals_required: (!unavailable).then_some(approvals.len()),
            merge_queue_removal: core.merge_queue_removal,
            review_decision: item.review_decision,
        })
    }

    /// The whole pull request. With `allow_stale` a held one is answered at once and read again in
    /// the background.
    pub async fn detail(&self, reference: &PullRequestRef, allow_stale: bool) -> Result<Detail> {
        let resolved = self.resolve(reference)?;
        let held = self.inner.caches.detail.peek(&resolved.key);
        if let (true, Some(held)) = (allow_stale, held) {
            if self.inner.caches.detail.peek_fresh(&resolved.key).is_none() {
                let service = self.clone();
                tokio::spawn(async move {
                    // A failed revalidation leaves what is shown.
                    let _ = service.cached_detail(&resolved).await;
                });
            }
            return Ok(held);
        }
        self.cached_detail(&resolved).await
    }

    async fn cached_detail(&self, resolved: &Resolved) -> Result<Detail> {
        let detail = self
            .inner
            .caches
            .detail
            .get(
                &resolved.key,
                |detail| Self::detail_ttl(detail.state),
                self.read_detail(resolved),
            )
            .await?;
        self.report_state(
            &resolved.target.host,
            &resolved.target.repository,
            resolved.target.number,
            detail.state,
            detail.is_draft,
        );
        Ok(detail)
    }

    /// The row-sized state of a pull request. A held one is answered unless `fresh` is asked for.
    pub async fn summary(&self, reference: &PullRequestRef, fresh: bool) -> Result<Summary> {
        let resolved = self.resolve(reference)?;
        let cache = &self.inner.caches.summary;
        if !fresh && let Some(held) = cache.peek(&resolved.key) {
            return Ok(held);
        }
        let mut summary = self
            .inner
            .api
            .summary(&resolved.target)
            .await
            .map_err(failed("summary"))?;
        summary.project_id = resolved.project.project_id.clone();
        summary.repository = resolved.target.repository.clone();
        summary.observed_at = time::now_ms();
        summary.author = summary
            .author
            .map(|author| with_avatar(author, None, &resolved.target.host));
        cache.put(resolved.key, summary.clone(), ttl::LIST_TTL);
        self.report_state(
            &resolved.target.host,
            &resolved.target.repository,
            resolved.target.number,
            summary.state,
            summary.is_draft,
        );
        Ok(summary)
    }

    /// What a link preview shows.
    pub async fn preview(&self, reference: &PullRequestRef) -> Result<Preview> {
        let resolved = self.resolve(reference)?;
        if let Some(detail) = self.inner.caches.detail.peek_fresh(&resolved.key) {
            return Ok(Preview {
                project_id: detail.project_id,
                repository: detail.repository,
                number: detail.number,
                title: detail.title,
                url: detail.url,
                author: detail.author,
                state: detail.state,
                is_draft: detail.is_draft,
                created_at: detail.created_at,
            });
        }
        self.inner
            .caches
            .preview
            .get(&resolved.key, |p| Self::detail_ttl(p.state), async {
                let mut preview = self
                    .inner
                    .api
                    .preview(&resolved.target)
                    .await
                    .map_err(failed("preview"))?;
                preview.project_id = resolved.project.project_id.clone();
                preview.repository = resolved.target.repository.clone();
                Ok(preview)
            })
            .await
    }

    pub async fn stack(&self, reference: &PullRequestRef, details: bool) -> Result<Option<Stack>> {
        let resolved = self.resolve(reference)?;
        self.inner
            .api
            .stack(&resolved.target, details)
            .await
            .map_err(failed("stack"))
    }

    /// Just the checks, revalidated with conditional requests so that an unchanged commit costs
    /// no quota.
    pub async fn checks(&self, reference: &PullRequestRef) -> Result<Checks> {
        let resolved = self.resolve(reference)?;
        let key = &resolved.key;
        if let Some(detail) = self.inner.caches.detail.peek_age(key)
            && detail.1 < ttl::CHECKS_TTL
        {
            let detail = detail.0;
            return Ok(Checks {
                state: detail.state,
                checks: detail.checks,
                workflow_approvals_required: detail.workflow_approvals_required,
                observed_at: detail.observed_at,
            });
        }
        self.inner
            .caches
            .checks
            .get(key, |_| ttl::CHECKS_TTL, async {
                self.inner
                    .revalidator
                    .checks(&resolved.target, async |known| {
                        let core = self.inner.api.detail(&resolved.target).await?;
                        let (approvals, unavailable, unfinished) =
                            self.workflow_runs(&resolved, &core, known.as_ref()).await?;
                        let checks = Checks {
                            state: core.item.state,
                            checks: assemble_checks(
                                core.checks,
                                &unfinished,
                                &approvals,
                                unavailable,
                            ),
                            workflow_approvals_required: (!unavailable).then_some(approvals.len()),
                            observed_at: time::now_ms(),
                        };
                        Ok((checks, core.head_sha))
                    })
                    .await
                    .map_err(failed("checks"))
            })
            .await
    }

    /// The counters a watch compares before reading anything else.
    pub async fn watch_fingerprint(
        &self,
        reference: &PullRequestRef,
    ) -> Result<Option<WatchFingerprint>> {
        let resolved = self.resolve(reference)?;
        self.inner
            .caches
            .fingerprint
            .get(&resolved.key, |_| ttl::CHECKS_TTL, async {
                self.inner
                    .api
                    .watch_fingerprint(&resolved.target)
                    .await
                    .map_err(failed("watchFingerprint"))
            })
            .await
    }

    /// Comments, review threads and commits. `conversation` leaves out the commits and pages back
    /// from `cursor`.
    pub async fn activity(
        &self,
        reference: &PullRequestRef,
        conversation: bool,
    ) -> Result<Activity> {
        let resolved = self.resolve(reference)?;
        let extra = if conversation { "conversation" } else { "" };
        let state = self
            .inner
            .caches
            .summary
            .peek(&resolved.key)
            .map(|s| s.state);
        self.inner
            .caches
            .activity
            .get(
                &resolved.key.with(extra),
                |_| Self::detail_ttl(state.unwrap_or_default()),
                async {
                    if conversation {
                        self.inner.api.conversation(&resolved.target, None).await
                    } else {
                        self.read_activity(&resolved).await
                    }
                    .map_err(failed("activity"))
                },
            )
            .await
    }

    /// Older comments of a conversation.
    pub async fn older_activity(
        &self,
        reference: &PullRequestRef,
        cursor: &crate::model::RemarkCursor,
    ) -> Result<Activity> {
        let resolved = self.resolve(reference)?;
        self.inner
            .api
            .conversation(&resolved.target, Some(cursor))
            .await
            .map_err(failed("activity"))
    }

    async fn read_activity(&self, resolved: &Resolved) -> Result<Activity, Error> {
        let target = &resolved.target;
        let api = &self.inner.api;
        let (main, threads) = tokio::join!(api.activity(target), api.review_threads(target));
        let main = main?;
        let threads = match threads {
            Ok(threads) => threads,
            Err(error) if error.is_rate_limited() => return Err(error),
            Err(_) => crate::pr::api::ThreadRead {
                truncated: true,
                threads_truncated: true,
                ..Default::default()
            },
        };
        let known = Some((&threads.avatars_by_login, &threads.bot_logins));
        let avatar = |actor: Actor| with_avatar(actor, known, &target.host);
        let comment_count = main.comments.len() as u64 + threads.comment_count;
        let mut comments: Vec<_> = main.comments.into_iter().chain(threads.comments).collect();
        for comment in &mut comments {
            comment.body = decode::review_body(comment, &threads.dismissals);
            comment.author = comment.author.take().map(avatar);
            if let Some(reactions) = threads.reactions_by_id.get(&comment.id) {
                comment.reactions = Some(reactions.clone());
            }
            comment.reactions.get_or_insert_default();
            if let Some(edited) = threads.edited_at_by_id.get(&comment.id) {
                comment.edited_at = Some(edited.clone());
            }
        }
        comments.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        let mut commits = main.commits;
        for commit in &mut commits {
            commit.authors = std::mem::take(&mut commit.authors)
                .into_iter()
                .map(avatar)
                .collect();
        }
        let mut review_threads = threads.threads;
        for comment in review_threads.iter_mut().flat_map(|t| &mut t.comments) {
            comment.author = comment.author.take().map(avatar);
            if let Some(reactions) = threads.reactions_by_id.get(&comment.id) {
                comment.reactions = Some(reactions.clone());
            }
        }
        Ok(Activity {
            author: main.author.map(avatar),
            reviewers: Some(threads.reviewers),
            reactions: Some(threads.reactions),
            commits,
            comments,
            comment_count,
            comments_truncated: main.truncated || threads.truncated,
            review_threads_truncated: threads.threads_truncated,
            review_threads,
            remarks_read_at: None,
            next_remarks: None,
        })
    }

    pub async fn thread_comments(
        &self,
        reference: &PullRequestRef,
        thread_id: &str,
        cursor: Option<&str>,
        conversation: bool,
    ) -> Result<ThreadCommentsPage> {
        let resolved = self.resolve(reference)?;
        self.inner
            .api
            .thread_comments(&resolved.target, thread_id, cursor, conversation)
            .await
            .map_err(failed("threadComments"))
    }

    /// An abbreviated commit is looked up among the commits of the pull request.
    async fn full_commit(
        &self,
        reference: &PullRequestRef,
        commit: Option<&str>,
        operation: &'static str,
    ) -> Result<Option<String>> {
        let Some(commit) = commit else {
            return Ok(None);
        };
        if commit.len() >= 40 {
            return Ok(Some(commit.to_owned()));
        }
        let activity = self.activity(reference, false).await?;
        let wanted = commit.to_ascii_lowercase();
        activity
            .commits
            .iter()
            .find(|c| c.oid.starts_with(&wanted))
            .map(|c| Some(c.oid.clone()))
            .ok_or_else(|| refuse(operation, "This commit is not part of the change request."))
    }

    /// One slice of the diff, or of one file of it. A recent slice is answered at once and read
    /// again in the background.
    pub async fn diff(
        &self,
        reference: &PullRequestRef,
        commit: Option<&str>,
        cursor: Option<&str>,
        path: Option<&str>,
    ) -> Result<DiffSlice> {
        let commit = self.full_commit(reference, commit, "diff").await?;
        let resolved = self.resolve(reference)?;
        let extra = serde_json::json!([commit, cursor, path]).to_string();
        let key = resolved.key.with(extra);
        let cache = &self.inner.caches.diff;
        if let Some((held, age)) = cache.peek_age(&key)
            && age <= ttl::DIFF_STALE
        {
            if cache.peek_fresh(&key).is_none() {
                let service = self.clone();
                let (cursor, path) = (cursor.map(str::to_owned), path.map(str::to_owned));
                tokio::spawn(async move {
                    // A failed revalidation leaves what is shown.
                    let _ = service
                        .read_diff(&resolved, key, commit, cursor.as_deref(), path.as_deref())
                        .await;
                });
            }
            return Ok(held);
        }
        self.read_diff(&resolved, key, commit, cursor, path).await
    }

    async fn read_diff(
        &self,
        resolved: &Resolved,
        key: Key,
        commit: Option<String>,
        cursor: Option<&str>,
        path: Option<&str>,
    ) -> Result<DiffSlice> {
        let lifetime = if commit.is_some() {
            ttl::COMMIT_DIFF_TTL
        } else {
            ttl::DIFF_TTL
        };
        let cache = &self.inner.caches.diff;
        let slice = cache
            .get(&key, |_| lifetime, async {
                self.inner
                    .api
                    .diff(&resolved.target, commit.as_deref(), cursor, path)
                    .await
                    .map_err(failed("diff"))
            })
            .await?;
        cache.trim(ttl::DIFF_BUDGET, |slice| slice.patch.len());
        Ok(slice)
    }

    /// Both sides of a changed file, to show the lines around a change.
    pub async fn diff_file_contents(
        &self,
        reference: &PullRequestRef,
        commit: Option<&str>,
        change_type: &str,
        old_path: &str,
        new_path: &str,
    ) -> Result<FileContents> {
        let operation = "diffFileContents";
        let commit = self.full_commit(reference, commit, operation).await?;
        // Only files of the change may be read through this.
        let mut cursor: Option<String> = None;
        loop {
            let slice = self
                .diff(reference, commit.as_deref(), cursor.as_deref(), None)
                .await?;
            let listed = crate::pr::diff::file_section(&slice.patch, new_path).is_some()
                || crate::pr::diff::file_section(&slice.patch, old_path).is_some()
                || slice.omitted_file_stats.iter().any(|f| f.path == new_path);
            if listed {
                break;
            }
            cursor = slice.next_cursor;
            if cursor.is_none() {
                return Err(crate::pr::service::ServiceError::Operation {
                    operation,
                    detail: "This file is not part of the change request.".to_owned(),
                    not_found: true,
                });
            }
        }
        let resolved = self.resolve(reference)?;
        self.inner
            .api
            .file_contents(
                &resolved.target,
                commit.as_deref(),
                change_type,
                old_path,
                new_path,
            )
            .await
            .map_err(failed(operation))
    }

    /// How the lines of a change split into code, tests and so on; `None` when GitHub does not
    /// list every file.
    pub async fn change_breakdown(
        &self,
        reference: &PullRequestRef,
    ) -> Result<Option<ChangeBreakdown>> {
        let resolved = self.resolve(reference)?;
        let state = self
            .inner
            .caches
            .summary
            .peek(&resolved.key)
            .map(|s| s.state);
        self.inner
            .caches
            .breakdown
            .get(
                &resolved.key,
                |_| Self::detail_ttl(state.unwrap_or_default()),
                async {
                    let (files, truncated) = self
                        .inner
                        .api
                        .file_stats(&resolved.target)
                        .await
                        .map_err(failed("changeBreakdown"))?;
                    Ok((!truncated).then(|| {
                        summarize(
                            files
                                .iter()
                                .map(|f| (f.path.as_str(), f.additions, f.deletions)),
                        )
                    }))
                },
            )
            .await
    }

    pub async fn files_viewed(&self, reference: &PullRequestRef) -> Result<FilesViewed> {
        let resolved = self.resolve(reference)?;
        self.inner
            .caches
            .files_viewed
            .get(&resolved.key, |_| ttl::FILES_VIEWED_TTL, async {
                self.inner
                    .api
                    .files_viewed(&resolved.target)
                    .await
                    .map_err(failed("filesViewed"))
            })
            .await
    }

    pub async fn artifacts(
        &self,
        reference: &PullRequestRef,
        page: u64,
        head_sha: Option<&str>,
    ) -> Result<Artifacts> {
        let resolved = self.resolve(reference)?;
        let extra = format!("{page} {}", head_sha.unwrap_or_default());
        self.inner
            .caches
            .artifacts
            .get(&resolved.key.with(extra), |_| ttl::LIST_TTL * 2, async {
                self.inner
                    .api
                    .artifacts(&resolved.target, page, head_sha)
                    .await
                    .map_err(failed("artifacts"))
            })
            .await
    }

    /// The checks an agent asked about by name, or the failed ones.
    async fn select_checks(
        &self,
        resolved: &Resolved,
        named: Option<&str>,
        operation: &'static str,
    ) -> Result<Vec<CheckReference>> {
        let core = self
            .inner
            .api
            .detail(&resolved.target)
            .await
            .map_err(failed(operation))?;
        let wanted = named.map(|name| name.trim().to_lowercase());
        let matches: Vec<CheckReference> = core
            .checks
            .iter()
            .filter(|check| match &wanted {
                None => matches!(check.status, CheckStatus::Failure | CheckStatus::Cancelled),
                Some(name) => check.name.to_lowercase() == *name,
            })
            .map(|check| CheckReference {
                name: check.name.clone(),
                url: check.url.clone(),
            })
            .collect();
        if let Some(named) = named
            && matches.is_empty()
        {
            let names: Vec<&str> = core.checks.iter().map(|c| c.name.as_str()).collect();
            let names = if names.is_empty() {
                "none".to_owned()
            } else {
                names.join(", ")
            };
            return Err(refuse(
                operation,
                format!("No check is named {named}. Checks: {names}."),
            ));
        }
        Ok(matches)
    }

    pub async fn check_logs(
        &self,
        reference: &PullRequestRef,
        check: Option<&str>,
        tail_lines: usize,
    ) -> Result<Vec<CheckLog>> {
        let resolved = self.resolve(reference)?;
        let mut checks = self.select_checks(&resolved, check, "checkLogs").await?;
        let rest = if check.is_none() && checks.len() > DEFAULT_CHECK_LOGS {
            checks.split_off(DEFAULT_CHECK_LOGS)
        } else {
            Vec::new()
        };
        if checks.is_empty() {
            return Ok(Vec::new());
        }
        let mut logs = self
            .inner
            .api
            .check_logs(&resolved.target, &checks, tail_lines)
            .await
            .map_err(failed("checkLogs"))?;
        logs.extend(rest.into_iter().map(|check| CheckLog {
            name: check.name,
            url: check.url,
            log: None,
            truncated: false,
            detail: Some(
                "Not read, to keep the reply short. Ask for this check by name.".to_owned(),
            ),
        }));
        Ok(logs)
    }

    pub async fn rerun_checks(
        &self,
        reference: &PullRequestRef,
        check: Option<&str>,
    ) -> Result<Vec<CheckRerun>> {
        let resolved = self.resolve(reference)?;
        let checks = self.select_checks(&resolved, check, "rerunChecks").await?;
        if checks.is_empty() {
            return Ok(Vec::new());
        }
        let rerun = interactive(self.inner.api.rerun_checks(&resolved.target, &checks)).await;
        self.changed(&resolved, "checks-rerun");
        rerun.map_err(failed("rerunChecks"))
    }

    /// Labels, authors or references of the repositories in view, for the filter and mention
    /// pickers.
    pub async fn filter_options(
        &self,
        project_id: Option<&str>,
        query: Option<&str>,
        kind: FilterKind,
    ) -> FilterOptions {
        let all = self.projects();
        let mut seen = HashSet::new();
        let repositories: Vec<(String, &str)> = all
            .iter()
            .filter(|p| project_id.is_none_or(|id| p.project_id == id))
            .filter(|p| seen.insert(p.cursor_key()))
            .map(|p| (p.host.to_lowercase(), p.repository.as_str()))
            .collect();
        let api = &self.inner.api;
        let mut options = FilterOptions::default();
        match kind {
            FilterKind::Labels => {
                let reads = repositories
                    .iter()
                    .map(|(host, repository)| api.repository_labels(host, repository, query))
                    .collect();
                let pages: Vec<Page<Label>> = join_all(reads)
                    .await
                    .into_iter()
                    .filter_map(|r| r.ok())
                    .collect();
                (options.labels, options.truncated) = rank(
                    pages,
                    query,
                    |l| l.name.clone(),
                    |l| vec![l.name.clone()],
                    false,
                );
            }
            FilterKind::Authors => {
                let reads = repositories
                    .iter()
                    .map(|(host, repository)| api.repository_authors(host, repository, query))
                    .collect();
                let pages: Vec<Page<Actor>> = join_all(reads)
                    .await
                    .into_iter()
                    .filter_map(|r| r.ok())
                    .collect();
                (options.authors, options.truncated) = rank(
                    pages,
                    query,
                    |a| a.login.clone(),
                    |a| vec![a.login.clone(), a.name.clone().unwrap_or_default()],
                    false,
                );
            }
            FilterKind::References => {
                let reads = repositories
                    .iter()
                    .map(|(host, repository)| api.repository_references(host, repository, query))
                    .collect();
                let pages: Vec<Page<ReferenceCandidate>> = join_all(reads)
                    .await
                    .into_iter()
                    .filter_map(|r| r.ok())
                    .collect();
                (options.references, options.truncated) = rank(
                    pages,
                    query,
                    |c| c.reference.clone(),
                    |c| vec![c.number.to_string(), c.title.clone()],
                    true,
                );
            }
        }
        options
    }

    /// Whether a background read for this repository would be sent now.
    pub async fn admits_read(&self, host: &str) -> bool {
        is_interactive() || self.inner.api.github().admits_read(host).await
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiffStat {
    pub project_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    pub repository: String,
    pub number: u64,
    pub additions: u64,
    pub deletions: u64,
}

impl DiffStat {
    fn of(reference: &PullRequestRef, (additions, deletions): (u64, u64)) -> Self {
        Self {
            project_id: reference.project_id.clone(),
            host: reference.host.as_ref().map(|h| h.to_lowercase()),
            repository: reference.repository.clone(),
            number: reference.number,
            additions,
            deletions,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FilterKind {
    Labels,
    Authors,
    References,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct FilterOptions {
    pub labels: Vec<Label>,
    pub authors: Vec<Actor>,
    pub references: Vec<ReferenceCandidate>,
    pub truncated: bool,
}

const FILTER_OPTION_LIMIT: usize = 50;

/// Merges the repositories' answers: exact matches first, then prefixes, then the rest.
fn rank<T>(
    pages: Vec<Page<T>>,
    query: Option<&str>,
    key: impl Fn(&T) -> String,
    texts: impl Fn(&T) -> Vec<String>,
    host_order: bool,
) -> (Vec<T>, bool) {
    let mut truncated = pages.iter().any(|page| page.truncated);
    let mut seen = HashSet::new();
    let mut items: Vec<T> = pages
        .into_iter()
        .flat_map(|page| page.items)
        .filter(|item| seen.insert(key(item).to_lowercase()))
        .collect();
    let needle = query.unwrap_or_default().trim().to_lowercase();
    let score = |item: &T| {
        let texts: Vec<String> = texts(item).iter().map(|t| t.to_lowercase()).collect();
        if needle.is_empty() || texts.contains(&needle) {
            0
        } else if texts.iter().any(|t| t.starts_with(&needle)) {
            1
        } else {
            2
        }
    };
    if host_order {
        items.sort_by_cached_key(|item| score(item));
    } else {
        items.sort_by_cached_key(|item| (score(item), key(item).to_lowercase()));
    }
    truncated |= items.len() > FILTER_OPTION_LIMIT;
    items.truncate(FILTER_OPTION_LIMIT);
    (items, truncated)
}

/// Adds the workflow runs GitHub does not report as checks yet.
fn assemble_checks(
    mut checks: Vec<Check>,
    unfinished: &[WorkflowRun],
    approvals: &[WorkflowRun],
    unavailable: bool,
) -> Vec<Check> {
    let run_of = |check: &Check| {
        let url = check.url.as_deref()?;
        let after = url.split_once("/actions/runs/")?.1;
        after.split(['/', '?', '#']).next()?.parse::<u64>().ok()
    };
    let represented = |checks: &[Check], statuses: &[CheckStatus]| -> HashSet<u64> {
        checks
            .iter()
            .filter(|c| statuses.contains(&c.status))
            .filter_map(run_of)
            .collect()
    };
    let running = represented(
        &checks,
        &[CheckStatus::Pending, CheckStatus::ActionRequired],
    );
    let added = |run: &WorkflowRun, status, description: &str| Check {
        name: run.name.clone(),
        status,
        description: Some(description.to_owned()),
        url: run.url.clone(),
        ..Check::default()
    };
    checks.extend(
        unfinished
            .iter()
            .filter(|run| !running.contains(&run.id))
            .map(|run| {
                added(
                    run,
                    CheckStatus::Pending,
                    "This workflow run has not finished.",
                )
            }),
    );
    let waiting = represented(&checks, &[CheckStatus::ActionRequired]);
    checks.extend(
        approvals
            .iter()
            .filter(|run| !waiting.contains(&run.id))
            .map(|run| {
                added(
                    run,
                    CheckStatus::ActionRequired,
                    "A maintainer must approve this workflow before it can run.",
                )
            }),
    );
    if unavailable {
        checks.push(Check {
            name: "Workflow approval status".to_owned(),
            status: CheckStatus::ActionRequired,
            description: Some(
                "GitHub could not determine whether workflows are awaiting approval.".to_owned(),
            ),
            placeholder: Some(true),
            ..Check::default()
        });
    }
    checks
}

/// What clients are told GitHub can do; fixed, since it is the only host.
fn capabilities() -> serde_json::Value {
    serde_json::json!({
        "diff": true,
        "comment": true,
        "actions": ACTIONS,
        "mergeMethods": ["merge", "squash", "rebase"],
        "deleteBranch": true,
        "updateMethods": ["merge", "rebase"],
        "search": true,
        "reactions": true,
        "mentions": true,
        "referenceSigils": ["#"],
        "viewedFiles": "host",
        "review": {
            "inlineComment": true,
            "rangeComment": true,
            "reply": true,
            "resolve": true,
            "verdicts": ["comment", "approve", "request-changes"]
        },
        "reviewers": { "request": true, "listCandidates": true, "searchCandidates": true },
        "edit": { "changeRequest": true, "comment": true, "maintainerEdits": true },
        "artifacts": true,
        "stacks": true,
        "stackActions": true,
        "stackAutoMerge": true,
        "labels": true,
        "checksAlwaysReport": true,
        "withheldFileDiff": true
    })
}
