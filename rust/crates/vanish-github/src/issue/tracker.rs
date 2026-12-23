//! The GitHub requests behind issues, and what their answers mean.

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use serde_json::{Map, Value, json};

use super::templates::{TemplateList, read_templates};
use super::{
    EventReference, IssueChange, IssueComment, IssueEvent, IssuePermissions, IssueState,
    IssueSummary, LinkedPullRequest, Result, TrackedIssue, failed, missing, refuse,
};
use crate::GitHub;
use crate::api::{Method, Rest, answer_error};
use crate::documents::document;
use crate::model::{Actor, Label, Reaction, State};
use crate::pr::decode;
use crate::value::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateResult {
    pub key: String,
    pub display_key: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkMetadata {
    pub display_key: String,
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Candidates {
    pub labels: Vec<Label>,
    /// `id` is the login.
    pub assignees: Vec<Value>,
    pub truncated: bool,
}

/// An issue number of a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueKey {
    owner: String,
    name: String,
    number: u64,
}

impl IssueKey {
    fn variables(&self) -> Value {
        json!({ "owner": self.owner, "name": self.name, "number": self.number })
    }

    fn path(&self) -> String {
        format!("repos/{}/{}/issues/{}", self.owner, self.name, self.number)
    }
}

fn repository<'a>(scope: &'a str, operation: &'static str) -> Result<(&'a str, &'a str)> {
    let part = |value: &str| {
        !value.is_empty()
            && value != "."
            && value != ".."
            && value
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    scope
        .split_once('/')
        .filter(|(owner, name)| part(owner) && part(name))
        .ok_or_else(|| {
            refuse(
                operation,
                "A repository was named that GitHub cannot address.",
            )
        })
}

fn issue_key(scope: &str, key: &str, operation: &'static str) -> Result<IssueKey> {
    let (owner, name) = repository(scope, operation)?;
    let number = key
        .parse::<u64>()
        .ok()
        .filter(|number| !key.starts_with(['0', '+']) && *number <= 2_147_483_647)
        .ok_or_else(|| missing(operation))?;
    Ok(IssueKey {
        owner: owner.to_owned(),
        name: name.to_owned(),
        number,
    })
}

async fn query(
    github: &GitHub,
    host: &str,
    operation: &'static str,
    name: &str,
    variables: Value,
) -> Result<Value> {
    github
        .query(host, operation, name, variables)
        .await
        .map_err(failed(operation))
}

/// Issue statuses are a github.com preview that a server or repository may refuse.
async fn query_with_statuses(
    github: &GitHub,
    host: &str,
    operation: &'static str,
    name: &str,
    variables: Value,
) -> Result<Option<Value>> {
    if !host.eq_ignore_ascii_case("github.com") {
        return Ok(None);
    }
    let answer = github
        .graphql(host, operation, document(name), variables, false)
        .await
        .map_err(failed(operation))?;
    if answer.errors.is_empty() {
        return Ok(Some(answer.data));
    }
    let refused = answer.errors.iter().any(|error| {
        let message = error.message.to_ascii_lowercase();
        message.contains("planningstatus")
            || message.contains("viewercansetstatus")
            || message
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .any(|word| word == "status")
    });
    if refused {
        return Ok(None);
    }
    Err(failed(operation)(answer_error(host, operation, answer)))
}

/// Issues do not say who is a bot.
fn actor(raw: &Value) -> Option<Actor> {
    let found = decode::actor(raw)?;
    Some(Actor {
        is_bot: None,
        ..found
    })
}

fn actors(value: &Value, key: &str) -> Vec<Actor> {
    nodes(value, key).filter_map(actor).collect()
}

fn labels(value: &Value, key: &str) -> Vec<Label> {
    nodes(value, key)
        .filter_map(|label| {
            Some(Label {
                name: trimmed(label, "name")?,
                color: trimmed(label, "color"),
                description: None,
            })
        })
        .collect()
}

fn state(name: &str, category: &'static str, reason: Option<&str>) -> IssueState {
    IssueState {
        category,
        name: name.to_owned(),
        close_reason: reason.map(str::to_owned),
    }
}

fn plain_states() -> [IssueState; 4] {
    [
        state("Open", "open", None),
        state("Completed", "closed", Some("completed")),
        state("Not planned", "closed", Some("not-planned")),
        state("Duplicate", "closed", Some("duplicate")),
    ]
}

fn planning_state(status: &Value) -> IssueState {
    let category = object(status, "category");
    let name = text(status, "name");
    if category.is_none_or(|category| text(category, "state") != "CLOSED") {
        return state(name, "open", None);
    }
    let reason = category
        .and_then(|category| trimmed(category, "stateReason"))
        .filter(|reason| reason != "REOPENED")
        .map(|reason| reason.to_lowercase().replacen('_', "-", 1));
    state(name, "closed", reason.as_deref())
}

fn issue_state(raw: &Value, status: Option<&Value>) -> IssueState {
    if let Some(status) = status {
        return planning_state(status);
    }
    let [open, completed, not_planned, duplicate] = plain_states();
    if !text(raw, "state").trim().eq_ignore_ascii_case("closed") {
        return open;
    }
    match text(raw, "stateReason")
        .trim()
        .to_ascii_uppercase()
        .as_str()
    {
        "COMPLETED" => completed,
        "NOT_PLANNED" => not_planned,
        "DUPLICATE" => duplicate,
        _ => state("Closed", "closed", None),
    }
}

fn summary(raw: &Value, status: Option<&Value>) -> IssueSummary {
    let number = count(raw, "number");
    IssueSummary {
        key: number.to_string(),
        display_key: format!("#{number}"),
        title: owned(raw, "title"),
        url: owned(raw, "url"),
        author: object(raw, "author").and_then(actor),
        state: issue_state(raw, status),
        created_at: owned(raw, "createdAt"),
        updated_at: owned(raw, "updatedAt"),
        closed_at: trimmed(raw, "closedAt"),
        assignees: actors(raw, "assignees"),
        labels: labels(raw, "labels"),
        comment_count: object(raw, "comments").map_or(0, |c| count(c, "totalCount")),
    }
}

/// What one scope of the issue list asks for.
pub(super) struct Search<'a> {
    pub scope: &'a str,
    pub state: &'a str,
    /// The involvement and who the viewer is.
    pub involvement: Option<(&'a str, &'a str)>,
    pub labels: &'a [String],
    pub assignee: Option<&'a str>,
    pub query: Option<&'a str>,
    pub sort: &'a str,
}

fn quoted(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

fn search_query(search: &Search<'_>) -> String {
    let mut terms = vec![
        "is:issue".to_owned(),
        format!("repo:{}", search.scope.trim()),
    ];
    if matches!(search.state, "open" | "closed") {
        terms.push(format!("is:{}", search.state));
    }
    if let Some((involvement, viewer)) = search.involvement {
        let qualifier = match involvement {
            "assigned" => "assignee",
            "authored" => "author",
            _ => "mentions",
        };
        terms.push(format!("{qualifier}:{viewer}"));
    }
    terms.extend(
        search
            .labels
            .iter()
            .map(|label| format!("label:{}", quoted(label))),
    );
    terms.extend(search.assignee.map(|a| format!("assignee:{}", quoted(a))));
    let sort = if search.sort == "created" {
        "created"
    } else {
        "updated"
    };
    terms.push(format!("sort:{sort}-desc"));
    terms.extend(
        search
            .query
            .unwrap_or_default()
            .split_whitespace()
            .map(quoted),
    );
    terms.join(" ")
}

pub(super) async fn search(
    github: &GitHub,
    host: &str,
    search: &Search<'_>,
    cursor: Option<&str>,
    limit: usize,
) -> Result<(Vec<IssueSummary>, Option<String>)> {
    const OPERATION: &str = "listIssues";
    repository(search.scope, OPERATION)?;
    let variables = json!({
        "q": search_query(search),
        "cursor": cursor,
        "rows": limit.clamp(1, 100),
    });
    let with_status = query_with_statuses(
        github,
        host,
        OPERATION,
        "IssueSearchWithStatus",
        variables.clone(),
    )
    .await?;
    let data = match with_status {
        Some(data) => data,
        None => query(github, host, OPERATION, "IssueSearch", variables).await?,
    };
    let found = object(&data, "search").cloned().unwrap_or_default();
    let items = list(&found, "nodes")
        .filter(|node| text(node, "__typename") == "Issue")
        .map(|node| summary(node, object(node, "status")))
        .collect();
    Ok((items, next_cursor(&found)))
}

pub(super) async fn viewer(github: &GitHub, host: &str) -> Result<String> {
    let data = query(github, host, "getViewer", "IssueViewer", json!({})).await?;
    object(&data, "viewer")
        .and_then(|viewer| trimmed(viewer, "login"))
        .ok_or_else(|| {
            refuse(
                "getViewer",
                "GitHub returned an unreadable getViewer response.",
            )
        })
}

fn comments_of(connection: &Value, viewer: Option<&str>) -> Vec<IssueComment> {
    list(connection, "nodes")
        .filter_map(|comment| {
            Some(IssueComment {
                id: trimmed(comment, "id")?,
                author: object(comment, "author").and_then(actor),
                body: owned(comment, "body"),
                created_at: owned(comment, "createdAt"),
                url: trimmed(comment, "url"),
                reactions: decode::reactions(comment, viewer),
            })
        })
        .collect()
}

fn previous_cursor(connection: &Value) -> Option<String> {
    let page = object(connection, "pageInfo")?;
    flag(page, "hasPreviousPage")
        .then(|| trimmed(page, "startCursor"))
        .flatten()
}

fn linked(raw: &Value, closes_issue: bool) -> Option<LinkedPullRequest> {
    Some(LinkedPullRequest {
        repository: trimmed(object(raw, "repository")?, "nameWithOwner")?,
        number: count(raw, "number"),
        title: owned(raw, "title"),
        url: owned(raw, "url"),
        state: match text(raw, "state").trim().to_ascii_uppercase().as_str() {
            "MERGED" => State::Merged,
            "CLOSED" => State::Closed,
            _ => State::Open,
        },
        is_draft: flag(raw, "isDraft"),
        closes_issue,
    })
}

fn event(item: &Value) -> Option<IssueEvent> {
    let label = || object(item, "label").and_then(|label| trimmed(label, "name"));
    let assignee = || object(item, "assignee").and_then(|who| trimmed(who, "login"));
    let mut reference = None;
    let (kind, detail) = match text(item, "__typename") {
        "ClosedEvent" => ("closed", None),
        "ReopenedEvent" => ("reopened", None),
        "LabeledEvent" => ("labeled", label()),
        "UnlabeledEvent" => ("unlabeled", label()),
        "AssignedEvent" => ("assigned", assignee()),
        "UnassignedEvent" => ("unassigned", assignee()),
        "RenamedTitleEvent" => ("renamed", trimmed(item, "currentTitle")),
        "CrossReferencedEvent" => {
            let source = object(item, "source")
                .filter(|s| matches!(text(s, "__typename"), "PullRequest" | "Issue"));
            let found = source.and_then(|source| {
                let repository = trimmed(object(source, "repository")?, "nameWithOwner")?;
                let number = Some(count(source, "number")).filter(|n| *n > 0)?;
                Some((source, repository, number))
            });
            match found {
                None => ("referenced", None),
                Some((source, repository, number)) => {
                    let detail = format!("{repository}#{number}");
                    reference = trimmed(source, "url").map(|url| EventReference {
                        repository,
                        number,
                        kind: if text(source, "__typename") == "PullRequest" {
                            "pull-request"
                        } else {
                            "issue"
                        },
                        url,
                    });
                    ("referenced", Some(detail))
                }
            }
        }
        _ => return None,
    };
    Some(IssueEvent {
        id: trimmed(item, "id")?,
        kind,
        actor: object(item, "actor").and_then(actor),
        created_at: trimmed(item, "createdAt")?,
        detail,
        reference,
    })
}

/// A `IssueDetail` answer, with the statuses when the server has them.
fn detail(data: &Value, extra_closing: &[Value], with_status: bool) -> Option<TrackedIssue> {
    let repository = object(data, "repository")?;
    let raw = object(repository, "issue")?;
    let viewer = object(data, "viewer").and_then(|viewer| trimmed(viewer, "login"));
    let statuses: Vec<&Value> = if with_status {
        object(repository, "planningStatuses")
            .map(|statuses| list(statuses, "nodes").filter(|n| !n.is_null()).collect())
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let mut links: Vec<LinkedPullRequest> = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |link: Option<LinkedPullRequest>, replace: bool| {
        let Some(link) = link else { return };
        let key = format!("{}#{}", link.repository.to_lowercase(), link.number);
        if seen.insert(key) {
            links.push(link);
        } else if replace
            && let Some(held) = links.iter_mut().find(|held| {
                held.number == link.number && held.repository.eq_ignore_ascii_case(&link.repository)
            })
        {
            *held = link;
        }
    };
    for node in nodes(raw, "closedByPullRequestsReferences").chain(extra_closing) {
        add(linked(node, true), true);
    }
    let mut events = Vec::new();
    for item in nodes(raw, "timelineItems") {
        if text(item, "__typename") == "CrossReferencedEvent" {
            let source =
                object(item, "source").filter(|source| text(source, "__typename") == "PullRequest");
            add(source.and_then(|source| linked(source, false)), false);
        }
        events.extend(event(item));
    }

    let can_update = raw.get("viewerCanUpdate") != Some(&Value::Bool(false));
    let can_triage = matches!(
        text(repository, "viewerPermission")
            .trim()
            .to_ascii_uppercase()
            .as_str(),
        "ADMIN" | "MAINTAIN" | "WRITE" | "TRIAGE"
    );
    let set_state = match raw.get("viewerCanSetStatus").and_then(Value::as_bool) {
        Some(can) if with_status && !statuses.is_empty() => can,
        _ if text(raw, "state") == "CLOSED" => flag(raw, "viewerCanReopen"),
        _ => flag(raw, "viewerCanClose"),
    };
    let status = object(raw, "status").filter(|_| with_status);
    let comments = object(raw, "comments").cloned().unwrap_or_default();
    Some(TrackedIssue {
        summary: summary(raw, status),
        body: owned(raw, "body"),
        viewer_permissions: IssuePermissions {
            set_state,
            comment: true,
            edit: can_update,
            labels: can_triage,
            assignees: can_triage,
        },
        states: if statuses.is_empty() {
            plain_states().into()
        } else {
            statuses
                .iter()
                .map(|status| planning_state(status))
                .collect()
        },
        reactions: decode::reactions(raw, viewer.as_deref()),
        comments: comments_of(&comments, viewer.as_deref()),
        comments_cursor: previous_cursor(&comments),
        events,
        linked_pull_requests: links,
        viewer,
    })
}

pub(super) async fn issue(
    github: &GitHub,
    host: &str,
    scope: &str,
    key: &str,
) -> Result<TrackedIssue> {
    const OPERATION: &str = "getIssue";
    let at = issue_key(scope, key, OPERATION)?;
    let with_status = query_with_statuses(
        github,
        host,
        OPERATION,
        "IssueDetailWithStatus",
        at.variables(),
    )
    .await?;
    let has_status = with_status.is_some();
    let mut data = match with_status {
        Some(data) => data,
        None => query(github, host, OPERATION, "IssueDetail", at.variables()).await?,
    };
    let raw = data
        .pointer("/repository/issue")
        .filter(|issue| !issue.is_null())
        .ok_or_else(|| missing(OPERATION))?;

    // Labels, assignees and linked pull requests beyond the first page.
    const INCOMPLETE: &str =
        "GitHub did not return complete issue labels, assignees or linked pull requests.";
    let page_of = |issue: &Value, key: &str| -> Option<Option<String>> {
        let page = object(object(issue, key)?, "pageInfo")?;
        flag(page, "hasNextPage").then(|| trimmed(page, "endCursor"))
    };
    let mut cursors: HashMap<&str, Option<Option<String>>> =
        ["labels", "assignees", "closedByPullRequestsReferences"]
            .into_iter()
            .map(|name| (name, page_of(raw, name)))
            .collect();
    let mut seen = HashSet::new();
    let mut extra: HashMap<&str, Vec<Value>> = HashMap::new();
    while cursors.values().any(Option::is_some) {
        if cursors.values().any(|c| matches!(c, Some(None))) {
            return Err(refuse(OPERATION, INCOMPLETE));
        }
        let cursor = |name: &str| cursors.get(name).cloned().flatten().flatten();
        let (labels, assignees, closing) = (
            cursor("labels"),
            cursor("assignees"),
            cursor("closedByPullRequestsReferences"),
        );
        if !seen.insert((labels.clone(), assignees.clone(), closing.clone())) {
            return Err(refuse(OPERATION, INCOMPLETE));
        }
        let mut variables: Map<String, Value> =
            at.variables().as_object().cloned().unwrap_or_default();
        variables.extend(
            [
                ("withLabels", json!(labels.is_some())),
                ("withAssignees", json!(assignees.is_some())),
                ("withClosingPullRequests", json!(closing.is_some())),
                ("labelsCursor", json!(labels)),
                ("assigneesCursor", json!(assignees)),
                ("closingPullRequestsCursor", json!(closing)),
            ]
            .map(|(k, v)| (k.to_owned(), v)),
        );
        let page = query(
            github,
            host,
            OPERATION,
            "IssueCollections",
            Value::Object(variables),
        )
        .await?;
        let next = page
            .pointer("/repository/issue")
            .filter(|issue| !issue.is_null())
            .ok_or_else(|| missing(OPERATION))?;
        for (name, cursor) in &mut cursors {
            if cursor.is_none() {
                continue;
            }
            let Some(connection) = object(next, name) else {
                return Err(refuse(OPERATION, INCOMPLETE));
            };
            extra
                .entry(name)
                .or_default()
                .extend(list(connection, "nodes").filter(|n| !n.is_null()).cloned());
            *cursor = page_of(next, name);
        }
    }
    let closing = extra
        .remove("closedByPullRequestsReferences")
        .unwrap_or_default();
    // Appended before decoding, so later pages read like the first.
    for name in ["labels", "assignees"] {
        if let Some(more) = extra.remove(name)
            && let Some(Value::Array(held)) =
                data.pointer_mut(&format!("/repository/issue/{name}/nodes"))
        {
            held.extend(more);
        }
    }
    detail(&data, &closing, has_status).ok_or_else(|| missing(OPERATION))
}

async fn found_issue(
    github: &GitHub,
    host: &str,
    operation: &'static str,
    name: &str,
    at: &IssueKey,
) -> Result<Value> {
    let data = query(github, host, operation, name, at.variables()).await?;
    data.pointer("/repository/issue")
        .filter(|issue| !issue.is_null())
        .cloned()
        .ok_or_else(|| missing(operation))
}

pub(super) async fn link_metadata(
    github: &GitHub,
    host: &str,
    scope: &str,
    key: &str,
) -> Result<LinkMetadata> {
    let at = issue_key(scope, key, "getIssue")?;
    let found = found_issue(github, host, "getIssue", "IssueLinkMetadata", &at).await?;
    Ok(LinkMetadata {
        display_key: format!("#{}", count(&found, "number")),
        title: owned(&found, "title"),
        url: owned(&found, "url"),
    })
}

pub(super) async fn comments(
    github: &GitHub,
    host: &str,
    scope: &str,
    key: &str,
    cursor: &str,
) -> Result<(Vec<IssueComment>, Option<String>)> {
    const OPERATION: &str = "getComments";
    let at = issue_key(scope, key, OPERATION)?;
    let mut variables = at.variables();
    variables["cursor"] = json!(cursor);
    let data = query(github, host, OPERATION, "IssueComments", variables).await?;
    let viewer = object(&data, "viewer").and_then(|viewer| trimmed(viewer, "login"));
    let connection = data
        .pointer("/repository/issue/comments")
        .ok_or_else(|| missing(OPERATION))?;
    Ok((
        comments_of(connection, viewer.as_deref()),
        previous_cursor(connection),
    ))
}

async fn send(
    github: &GitHub,
    host: &str,
    operation: &'static str,
    method: Method,
    path: String,
    body: Value,
) -> Result<Value> {
    let response = github
        .rest(Rest::send(host, operation, method, path).body(body))
        .await
        .map_err(failed(operation))?;
    Ok(serde_json::from_str(&response.body).unwrap_or_default())
}

pub(super) async fn create(
    github: &GitHub,
    host: &str,
    scope: &str,
    title: &str,
    body: &str,
    labels: &[String],
    assignees: &[String],
) -> Result<CreateResult> {
    const OPERATION: &str = "create";
    let (owner, name) = repository(scope, OPERATION)?;
    let created = send(
        github,
        host,
        OPERATION,
        Method::Post,
        format!("repos/{owner}/{name}/issues"),
        json!({ "title": title, "body": body, "labels": labels, "assignees": assignees }),
    )
    .await?;
    match (
        created.get("number").and_then(Value::as_u64),
        trimmed(&created, "html_url"),
    ) {
        (Some(number), Some(url)) => Ok(CreateResult {
            key: number.to_string(),
            display_key: format!("#{number}"),
            url,
        }),
        _ => Err(refuse(
            OPERATION,
            "GitHub returned an unreadable create response.",
        )),
    }
}

/// The issue's node id and state, after GitHub confirmed it is an issue and not a pull request.
async fn verified(
    github: &GitHub,
    host: &str,
    operation: &'static str,
    at: &IssueKey,
) -> Result<(String, Value)> {
    let found = found_issue(github, host, operation, "IssueNodeId", at).await?;
    let id = trimmed(&found, "id").ok_or_else(|| missing(operation))?;
    Ok((id, found))
}

pub(super) async fn comment(
    github: &GitHub,
    host: &str,
    scope: &str,
    key: &str,
    body: &str,
) -> Result<()> {
    const OPERATION: &str = "comment";
    let at = issue_key(scope, key, OPERATION)?;
    verified(github, host, OPERATION, &at).await?;
    let path = format!("{}/comments", at.path());
    send(
        github,
        host,
        OPERATION,
        Method::Post,
        path,
        json!({ "body": body }),
    )
    .await?;
    Ok(())
}

pub(super) async fn update(
    github: &GitHub,
    host: &str,
    scope: &str,
    key: &str,
    change: &IssueChange,
) -> Result<()> {
    const OPERATION: &str = "update";
    let at = issue_key(scope, key, OPERATION)?;
    verified(github, host, OPERATION, &at).await?;
    let mut body = Map::new();
    for (key, value) in [
        ("title", change.title.as_ref().map(|v| json!(v))),
        ("body", change.body.as_ref().map(|v| json!(v))),
        ("labels", change.labels.as_ref().map(|v| json!(v))),
        ("assignees", change.assignees.as_ref().map(|v| json!(v))),
    ] {
        if let Some(value) = value {
            body.insert(key.to_owned(), value);
        }
    }
    let applied = send(
        github,
        host,
        OPERATION,
        Method::Patch,
        at.path(),
        Value::Object(body),
    )
    .await?;
    // GitHub drops labels and assignees it will not let this account change, with a 200.
    let names = |key: &str, field: &str| -> HashSet<String> {
        list(&applied, key)
            .filter_map(|item| item.as_str().or_else(|| item.get(field)?.as_str()))
            .map(|name| name.trim().to_lowercase())
            .collect()
    };
    let differs = |wanted: &Option<Vec<String>>, key: &str, field: &str| {
        wanted.as_ref().is_some_and(|wanted| {
            let wanted: HashSet<String> = wanted.iter().map(|n| n.trim().to_lowercase()).collect();
            applied.get(key).is_some() && wanted != names(key, field)
        })
    };
    if differs(&change.labels, "labels", "name") || differs(&change.assignees, "assignees", "login")
    {
        return Err(refuse(
            OPERATION,
            "GitHub did not apply the labels or assignees. Changing them needs triage access to the repository.",
        ));
    }
    Ok(())
}

pub(super) async fn set_state(
    github: &GitHub,
    host: &str,
    scope: &str,
    key: &str,
    wanted: &str,
) -> Result<()> {
    const OPERATION: &str = "setState";
    let at = issue_key(scope, key, OPERATION)?;
    let (id, found) = verified(github, host, OPERATION, &at).await?;
    let data =
        query_with_statuses(github, host, OPERATION, "IssueStatuses", at.variables()).await?;
    let statuses: Vec<Value> = data
        .as_ref()
        .and_then(|data| data.pointer("/repository/planningStatuses/nodes"))
        .and_then(Value::as_array)
        .map(|nodes| nodes.iter().filter(|n| !n.is_null()).cloned().collect())
        .unwrap_or_default();
    let status = statuses
        .iter()
        .find(|status| text(status, "name") == wanted);
    if let Some(status) = status
        && status.pointer("/category/key").and_then(Value::as_str) != Some("duplicate")
    {
        query(
            github,
            host,
            OPERATION,
            "SetIssueStatus",
            json!({ "issueId": id, "statusId": text(status, "id") }),
        )
        .await?;
        return Ok(());
    }
    if status.is_none() && !statuses.is_empty() {
        return Err(refuse(
            OPERATION,
            format!("This repository has no \"{wanted}\" issue status."),
        ));
    }
    let target = match status {
        Some(status) => planning_state(status),
        None => plain_states()
            .into_iter()
            .find(|candidate| candidate.name == wanted)
            .ok_or_else(|| {
                refuse(
                    OPERATION,
                    format!("A GitHub issue has no \"{wanted}\" state."),
                )
            })?,
    };
    let reason = target
        .close_reason
        .map(|reason| reason.replacen('-', "_", 1));
    if let Some(reason) = &reason
        && text(&found, "state") == "CLOSED"
        && !text(&found, "stateReason").eq_ignore_ascii_case(reason)
    {
        return Err(refuse(
            OPERATION,
            "GitHub cannot change why a closed issue was closed. Reopen it, then close it again.",
        ));
    }
    let mut body = json!({ "state": target.category });
    if let Some(reason) = reason {
        body["state_reason"] = json!(reason);
    }
    send(github, host, OPERATION, Method::Patch, at.path(), body).await?;
    Ok(())
}

pub(super) async fn react(
    github: &GitHub,
    host: &str,
    scope: &str,
    key: &str,
    subject_id: Option<&str>,
    content: Reaction,
    reacted: bool,
) -> Result<()> {
    const OPERATION: &str = "setReaction";
    let at = issue_key(scope, key, OPERATION)?;
    let subject = match subject_id {
        None => verified(github, host, OPERATION, &at).await?.0,
        Some(subject) => {
            let mut variables = at.variables();
            variables["commentId"] = json!(subject);
            let data = query(github, host, OPERATION, "IssueCommentScope", variables).await?;
            let expected = data.pointer("/repository/issue/id");
            let belongs = expected.is_some()
                && data.pointer("/node/__typename").and_then(Value::as_str) == Some("IssueComment")
                && data.pointer("/node/issue/id") == expected;
            if !belongs {
                return Err(refuse(
                    OPERATION,
                    "The comment does not belong to the selected issue.",
                ));
            }
            subject.to_owned()
        }
    };
    let name = if reacted {
        "AddReaction"
    } else {
        "RemoveReaction"
    };
    let variables = json!({ "subjectId": subject, "content": decode::github_reaction(content) });
    query(github, host, OPERATION, name, variables).await?;
    Ok(())
}

pub(super) async fn templates(github: &GitHub, host: &str, scope: &str) -> Result<TemplateList> {
    const OPERATION: &str = "listTemplates";
    let (owner, name) = repository(scope, OPERATION)?;
    let variables = json!({ "owner": owner, "name": name });
    let data = query(github, host, OPERATION, "IssueTemplates", variables).await?;
    let found = object(&data, "repository").ok_or_else(|| missing(OPERATION))?;
    read_templates(found)
}

pub(super) async fn candidates(github: &GitHub, host: &str, scope: &str) -> Result<Candidates> {
    const OPERATION: &str = "listCandidates";
    let (owner, name) = repository(scope, OPERATION)?;
    let variables = json!({ "owner": owner, "name": name });
    let data = query(github, host, OPERATION, "IssueCandidates", variables).await?;
    let found = object(&data, "repository").ok_or_else(|| missing(OPERATION))?;
    let more = |key: &str| {
        found
            .pointer(&format!("/{key}/pageInfo/hasNextPage"))
            .and_then(Value::as_bool)
            .unwrap_or_default()
    };
    Ok(Candidates {
        labels: nodes(found, "labels")
            .map(|label| Label {
                name: owned(label, "name"),
                color: trimmed(label, "color"),
                description: Some(trimmed(label, "description")),
            })
            .collect(),
        assignees: actors(found, "assignableUsers")
            .into_iter()
            .map(|actor| {
                json!({
                    "id": actor.login, "login": actor.login,
                    "name": actor.name, "avatarUrl": actor.avatar_url,
                })
            })
            .collect(),
        truncated: more("labels") || more("assignableUsers"),
    })
}
