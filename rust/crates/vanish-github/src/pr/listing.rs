//! Listing and searching pull requests, one repository or many at once.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use super::api::{PullApi, addressable, owner_name, repository_selector_error};
use super::decode;
use super::pickers::search_phrase;
use crate::api::{answer_error, is_interactive};
use crate::cache::{Bounded, lock};
use crate::documents::document;
use crate::error::{Error, Result};
use crate::model::*;
use crate::time;
use crate::value::*;

const PAGE_ROWS: usize = 100;
const FALLBACK_MAX_ROWS: usize = 1_000;
const SETTLE_MS: i64 = 30_000;
const WHOLE_AGE: Duration = Duration::from_secs(30 * 60);
const PAGE_FIELDS: [&str; 3] = ["latestReviews", "reviewRequests", "labels"];

/// What a listing asks for.
#[derive(Debug, Clone, Default)]
pub struct ListQuery {
    pub state: ListState,
    pub involvement: Involvement,
    pub viewer: String,
    pub text: Option<String>,
    pub filters: ListFilters,
    pub limit: usize,
    /// Continues a listing: rows updated at or before this instant.
    pub updated_before: Option<String>,
    /// Rows at that instant already shown, as lowercase `owner/name` and number.
    pub seen: Vec<(String, u64)>,
}

#[derive(Debug, Clone, Default)]
pub struct ListBatch {
    pub items: Vec<ListItem>,
    pub truncated: bool,
    /// Whether the rows are in update order, so a cursor can continue them.
    pub continues: bool,
}

#[derive(Debug, Clone, Default)]
pub struct SearchBatch {
    pub items: Vec<(String, ListItem)>,
    pub truncated: bool,
}

/// The `@me` of an author filter.
fn author_filter<'a>(author: &'a str, viewer: &'a str) -> &'a str {
    let typed = author.trim();
    let me = typed
        .strip_prefix('@')
        .unwrap_or(typed)
        .eq_ignore_ascii_case("me");
    if me && !viewer.trim().is_empty() {
        viewer
    } else {
        typed
    }
}

fn qualifier(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "").trim())
}

/// GitHub's search string for a listing of `repositories`, or `None` if one cannot be addressed.
pub fn search_query(query: &ListQuery, repositories: &[&str]) -> Option<String> {
    let repositories: Vec<&str> = repositories.iter().map(|r| r.trim()).collect();
    if repositories.is_empty() || !repositories.iter().all(|r| addressable(r)) {
        return None;
    }
    let mut parts = vec!["is:pr".to_owned()];
    match query.state {
        ListState::Open => parts.push("is:open".into()),
        ListState::Closed => parts.extend(["is:closed".into(), "is:unmerged".into()]),
        ListState::Merged => parts.push("is:merged".into()),
        ListState::All => {}
    }
    match query.involvement {
        Involvement::Authored => parts.push(format!("author:{}", query.viewer)),
        Involvement::Reviewing => parts.push(format!("review-requested:{}", query.viewer)),
        Involvement::All => {}
    }
    if let Some(text) = query
        .text
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        parts.push(search_phrase(text));
    }
    if let Some(before) = &query.updated_before {
        parts.push(format!("updated:<={before}"));
    }
    let filters = &query.filters;
    for group in filters
        .labels
        .iter()
        .flatten()
        .filter(|group| !group.is_empty())
    {
        let labels: Vec<String> = group.iter().map(|l| qualifier(l)).collect();
        parts.push(format!("label:{}", labels.join(",")));
    }
    for label in filters.excluded_labels.iter().flatten() {
        parts.push(format!("-label:{}", qualifier(label)));
    }
    if let Some(author) = &filters.author {
        parts.push(format!(
            "author:{}",
            qualifier(author_filter(author, &query.viewer))
        ));
    }
    if let Some(draft) = &filters.draft {
        parts.push(format!("draft:{}", draft == "only"));
    }
    if let Some(review) = &filters.review {
        let review = match review.as_str() {
            "changes-requested" => "changes_requested",
            "review-required" => "required",
            other => other,
        };
        parts.push(format!("review:{review}"));
    }
    if let Some(checks) = filters.checks {
        let status = if checks == ChecksState::Passing {
            "success"
        } else {
            "failure"
        };
        parts.push(format!("status:{status}"));
    }
    parts.push("sort:updated-desc".into());
    parts.extend(repositories.iter().map(|r| format!("repo:{r}")));
    Some(parts.join(" "))
}

fn matches_filters(item: &ListItem, filters: &ListFilters, viewer: &str) -> bool {
    let labels: HashSet<String> = item
        .labels
        .iter()
        .map(|l| l.name.trim().to_lowercase())
        .collect();
    let holds = |label: &String| labels.contains(&label.trim().to_lowercase());
    let draft = filters
        .draft
        .as_ref()
        .is_none_or(|d| item.is_draft == (d == "only"));
    let review = filters
        .review
        .as_ref()
        .is_none_or(|wanted| match item.review_decision {
            None => wanted == "none",
            Some(decision) => decision.name() == wanted,
        });
    draft
        && review
        && filters
            .checks
            .is_none_or(|checks| item.checks_state == Some(checks))
        && filters
            .labels
            .iter()
            .flatten()
            .all(|group| group.iter().any(holds))
        && !filters.excluded_labels.iter().flatten().any(holds)
        && filters.author.as_ref().is_none_or(|author| {
            item.author
                .as_ref()
                .is_some_and(|a| a.login.eq_ignore_ascii_case(author_filter(author, viewer)))
        })
}

/// The same question asked of an unsorted listing GitHub does not filter.
fn matches_listing(item: &ListItem, query: &ListQuery) -> bool {
    let state = match query.state {
        ListState::All => true,
        ListState::Open => item.state == State::Open,
        ListState::Closed => item.state == State::Closed,
        ListState::Merged => item.state == State::Merged,
    };
    let viewer = |login: &str| login.eq_ignore_ascii_case(&query.viewer);
    let involved = match query.involvement {
        Involvement::All => true,
        Involvement::Authored => item.author.as_ref().is_some_and(|a| viewer(&a.login)),
        Involvement::Reviewing => {
            item.has_team_review_request || item.review_request_logins.iter().any(|l| viewer(l))
        }
    };
    state && involved && matches_filters(item, &query.filters, &query.viewer)
}

#[derive(Debug, Clone)]
struct Held {
    updated_at: String,
    fields: Vec<(&'static str, Value)>,
    read_at: i64,
}

fn held_row(node: &Value, read_at: i64) -> Option<(String, Held)> {
    let id = trimmed(node, "id")?;
    let updated_at = trimmed(node, "updatedAt")?;
    let fields = PAGE_FIELDS
        .iter()
        .map(|field| Some((*field, node.get(field)?.clone())))
        .collect::<Option<Vec<_>>>()?;
    Some((
        id,
        Held {
            updated_at,
            fields,
            read_at,
        },
    ))
}

fn held_rows(connection: &Value, read_at: i64) -> HashMap<String, Held> {
    list(connection, "nodes")
        .filter_map(|node| held_row(node, read_at))
        .collect()
}

#[derive(Debug, Clone)]
struct Listed {
    whole_at: tokio::time::Instant,
    rows: Arc<HashMap<String, Held>>,
}

/// Holds each row's costly fields, so a repeated search page is fetched for a third of the price.
#[derive(Debug, Clone)]
pub struct Listings {
    api: PullApi,
    lists: Arc<Mutex<Bounded<Listed>>>,
}

/// Completes a short answer from the rows read with it or held, or says it cannot.
fn filled(
    data: &Value,
    read_at: i64,
    before: &HashMap<String, Held>,
) -> Option<(Value, HashMap<String, Held>)> {
    let search = data.get("search")?;
    let together = held_rows(data.get("moved")?, read_at);
    let mut rows = before.clone();
    let mut filled = Vec::new();
    for node in search.get("nodes")?.as_array()? {
        let (Some(id), Some(updated)) = (trimmed(node, "id"), trimmed(node, "updatedAt")) else {
            filled.push(node.clone());
            continue;
        };
        let own = together
            .get(&id)
            .filter(|held| held.updated_at == updated)
            .or_else(|| {
                let settled = time::parse_ms(&updated)? + SETTLE_MS;
                before
                    .get(&id)
                    .filter(|held| held.updated_at == updated && held.read_at >= settled)
            })?;
        let mut node = node.clone();
        for (field, value) in &own.fields {
            node[*field] = value.clone();
        }
        filled.push(node);
        rows.insert(id, own.clone());
    }
    let search = json!({ "pageInfo": search.get("pageInfo"), "nodes": filled });
    Some((search, rows))
}

impl Listings {
    #[must_use]
    pub fn new(api: PullApi) -> Self {
        Self {
            api,
            lists: Arc::new(Mutex::new(Bounded::new(64, None))),
        }
    }

    /// Drops every held row, as a manual refresh does.
    pub fn forget(&self) {
        lock(&self.lists).clear();
    }

    /// One page of a github.com search, as its `search` connection.
    async fn search_page(
        &self,
        host: &str,
        q: &str,
        first: usize,
        after: Option<&str>,
    ) -> Result<Value> {
        let operation = "searchPullRequests";
        let reserve = is_interactive();
        let whole = json!({ "q": q, "first": first, "after": after, "stats": false });
        let read_whole = async || -> Result<(Value, i64)> {
            let answer = self
                .api
                .github()
                .graphql(
                    host,
                    operation,
                    document("PullRequestSearchWithStacks"),
                    whole.clone(),
                    reserve,
                )
                .await?;
            if !answer.errors.is_empty() {
                return Err(answer_error(host, operation, answer));
            }
            let read_at = answer.date.unwrap_or_else(time::now_ms);
            Ok((
                answer.data.get("search").cloned().unwrap_or_default(),
                read_at,
            ))
        };
        if first < PAGE_ROWS {
            return read_whole().await.map(|(search, _)| search);
        }
        let key = format!(
            "{}\0{}\0{q}",
            self.api.github().scope(host).await?,
            after.unwrap_or_default()
        );
        let last = lock(&self.lists).get(&key);
        if let Some(last) = last.filter(|last| last.whole_at.elapsed() < WHOLE_AGE) {
            let variables = json!({ "q": q, "first": first, "after": after });
            let short = self
                .api
                .github()
                .graphql(
                    host,
                    operation,
                    document("PullRequestSearchMoved"),
                    variables,
                    reserve,
                )
                .await;
            let short = short.ok().filter(|answer| answer.errors.is_empty());
            if let Some((search, rows)) = short.and_then(|answer| {
                let read_at = answer.date.unwrap_or_else(time::now_ms);
                filled(&answer.data, read_at, &last.rows)
            }) {
                lock(&self.lists).put(
                    key,
                    Listed {
                        whole_at: last.whole_at,
                        rows: Arc::new(rows),
                    },
                );
                return Ok(search);
            }
            lock(&self.lists).remove(&key);
        }
        let (search, read_at) = read_whole().await?;
        lock(&self.lists).put(
            key,
            Listed {
                whole_at: tokio::time::Instant::now(),
                rows: Arc::new(held_rows(&search, read_at)),
            },
        );
        Ok(search)
    }

    /// Pages of 100 until there are `rows`, the listing ends or `enough` is satisfied.
    async fn collect<F>(
        rows: usize,
        mut page: F,
        enough: impl Fn(&[(ListItem, Option<String>)]) -> bool,
    ) -> Result<(Vec<(ListItem, Option<String>)>, usize, bool)>
    where
        F: AsyncFnMut(Option<String>, usize) -> Result<(Value, usize)>,
    {
        let mut items = Vec::new();
        let mut raw = 0;
        let mut after = None;
        let mut seen = HashSet::new();
        let mut truncated = false;
        loop {
            let (connection, wanted) = page(after.clone(), rows.saturating_sub(raw)).await?;
            let count = list(&connection, "nodes").count();
            raw += count;
            items.extend(list(&connection, "nodes").filter_map(decode::row));
            let Some(next) = next_cursor(&connection) else {
                break;
            };
            // A page GitHub cut short would repeat itself from here; stop and say there is more.
            if count < wanted || !seen.insert(next.clone()) || raw >= rows || enough(&items) {
                truncated = true;
                break;
            }
            after = Some(next);
        }
        Ok((items, raw, truncated))
    }

    /// One repository. Search where it works, else GitHub's plain list filtered here.
    pub async fn repository(
        &self,
        host: &str,
        repository: &str,
        query: &ListQuery,
    ) -> Result<ListBatch> {
        let operation = "listPullRequests";
        let q = search_query(query, &[repository]).ok_or_else(repository_selector_error)?;
        let (owner, name) = owner_name(repository);
        let repository_lower = repository.to_ascii_lowercase();
        let seen: HashSet<u64> = query
            .seen
            .iter()
            .filter(|(repository, _)| *repository == repository_lower)
            .map(|(_, number)| *number)
            .collect();
        let is_seen = |item: &ListItem| {
            query.updated_before.as_ref() == Some(&item.updated_at) && seen.contains(&item.number)
        };
        let reserve = is_interactive();
        let read = async |continues: bool| -> Result<ListBatch> {
            let requested = query.limit + 1 + if continues { seen.len() } else { 0 };
            let rows = if continues {
                requested
            } else {
                FALLBACK_MAX_ROWS.max(query.limit + 1)
            };
            let (items, raw, cut) = Self::collect(
                rows,
                async |after: Option<String>, left: usize| {
                    let first = if !continues && after.is_none() {
                        left.min(requested)
                    } else {
                        left
                    }
                    .clamp(1, PAGE_ROWS);
                    let (name_of, variables, pointer) = if continues {
                        (
                            "PullRequestSearch",
                            json!({ "q": q, "first": first, "after": after, "stats": true }),
                            "/search",
                        )
                    } else {
                        let states: &[&str] = match query.state {
                            ListState::All => &["OPEN", "CLOSED", "MERGED"],
                            ListState::Open => &["OPEN"],
                            ListState::Closed => &["CLOSED", "MERGED"],
                            ListState::Merged => &["MERGED"],
                        };
                        (
                            "PullRequestList",
                            json!({ "owner": owner, "name": name, "states": states, "first": first, "after": after, "stats": true }),
                            "/repository/pullRequests",
                        )
                    };
                    let data = self.api.gql(host, operation, name_of, variables, reserve).await?;
                    // Only a filtered fallback asks for more rows than GitHub holds.
                    Ok((data.pointer(pointer).cloned().unwrap_or_default(), 0))
                },
                |items| {
                    !continues
                        && items.iter().filter(|(item, _)| matches_listing(item, query)).count()
                            >= query.limit
                },
            )
            .await?;
            let total = items.len();
            let items: Vec<ListItem> = items
                .into_iter()
                .map(|(item, _)| item)
                .filter(|item| {
                    if continues {
                        !is_seen(item)
                    } else {
                        matches_listing(item, query)
                    }
                })
                .collect();
            let more = if continues {
                raw - (total - items.len()) > query.limit
            } else {
                items.len() > query.limit
            };
            Ok(ListBatch {
                truncated: cut || more,
                items: items.into_iter().take(query.limit).collect(),
                continues,
            })
        };
        let listing_serves = query.updated_before.is_none()
            && query.text.as_deref().is_none_or(|t| t.trim().is_empty());
        let mut batch = match read(true).await {
            Ok(batch) if batch.items.is_empty() && listing_serves => read(false).await?,
            Err(Error::Response { status, .. }) if status >= 500 && listing_serves => {
                read(false).await?
            }
            other => other?,
        };
        if host.eq_ignore_ascii_case("github.com") && !batch.items.is_empty() {
            self.api
                .stack_memberships(host, repository, &mut batch.items)
                .await;
        }
        Ok(batch)
    }

    /// Many repositories of one host in one search, at most 100 rows.
    pub async fn across(
        &self,
        host: &str,
        repositories: &[&str],
        query: &ListQuery,
    ) -> Result<SearchBatch> {
        let q = search_query(query, repositories).ok_or_else(repository_selector_error)?;
        let seen: HashSet<(&str, u64)> = query
            .seen
            .iter()
            .map(|(repository, number)| (repository.as_str(), *number))
            .collect();
        let stacks = host.eq_ignore_ascii_case("github.com");
        let reserve = is_interactive();
        let mut ended_short = false;
        let (items, raw, truncated) = Self::collect(
            (query.limit + 1).min(PAGE_ROWS) + seen.len(),
            async |after: Option<String>, left: usize| {
                let first = left.clamp(1, PAGE_ROWS);
                let search = if stacks {
                    self.search_page(host, &q, first, after.as_deref()).await?
                } else {
                    let variables =
                        json!({ "q": q, "first": first, "after": after, "stats": false });
                    let data = self
                        .api
                        .gql(
                            host,
                            "searchPullRequests",
                            "PullRequestSearch",
                            variables,
                            reserve,
                        )
                        .await?;
                    data.get("search").cloned().unwrap_or_default()
                };
                let short =
                    next_cursor(&search).is_some() && list(&search, "nodes").count() < first;
                ended_short |= short;
                Ok((search, first))
            },
            |_| false,
        )
        .await?;
        let items: Vec<(String, ListItem)> = items
            .into_iter()
            .filter_map(|(item, repository)| Some((repository?, item)))
            .collect();
        let before = items.len();
        let items: Vec<(String, ListItem)> = items
            .into_iter()
            .filter(|(repository, item)| {
                query.updated_before.as_ref() != Some(&item.updated_at)
                    || !seen
                        .contains(&(repository.trim().to_ascii_lowercase().as_str(), item.number))
            })
            .collect();
        Ok(SearchBatch {
            truncated: truncated || ended_short || raw - (before - items.len()) > query.limit,
            items: items.into_iter().take(query.limit).collect(),
        })
    }
}
