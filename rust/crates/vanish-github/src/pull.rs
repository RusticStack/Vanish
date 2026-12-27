//! A pull request's state, asked for in one batch, and the two larger reads of a watched one:
//! its checks and what was said about it.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::api::{GitHub, answer_error};
use crate::error::{Error, GqlError, Result};
use crate::model::{
    Actor, Check, CheckStatus, ChecksState, Comment, CommentKind, MergeQueueRemoval, Mergeability,
    ReviewDecision, State,
};
use crate::value::{count, flag, list, nodes, owned, text, trimmed};
use crate::watch::{Fingerprint, WatchReading, is_from_others};
use crate::{checks, repo};

/// Pull requests asked for in one request.
const BATCH: usize = 25;
const CHECK_PAGES: usize = 10;
const THREAD_PAGES: usize = 5;
const WORKFLOW_APPROVAL_LIMIT: usize = 1_000;

/// A pull request by its repository, `owner/name`, and number.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PullRef {
    pub host: String,
    pub repository: String,
    pub number: u64,
}

impl PullRef {
    #[must_use]
    pub fn new(host: impl Into<String>, repository: impl Into<String>, number: u64) -> Self {
        Self {
            host: host.into(),
            repository: repository.into(),
            number,
        }
    }

    #[must_use]
    pub fn url(&self) -> String {
        format!(
            "https://{}/{}/pull/{}",
            self.host, self.repository, self.number
        )
    }

    fn owner_name(&self) -> (&str, &str) {
        self.repository.split_once('/').unwrap_or_default()
    }

    /// The pull request a `/owner/repo/pull/12` page URL names. GitHub Enterprise Server runs on
    /// any host name, so the path alone decides.
    #[must_use]
    pub fn from_url(raw: &str) -> Option<Self> {
        let (host, path) = repo::web_url(raw.trim())?;
        let mut path = path.split('/').skip(1);
        let (owner, name, pull, number) = (path.next()?, path.next()?, path.next()?, path.next()?);
        if pull != "pull" || owner.is_empty() || name.is_empty() {
            return None;
        }
        Some(Self {
            host,
            repository: format!("{owner}/{name}").to_ascii_lowercase(),
            number: number.parse().ok().filter(|number| *number > 0)?,
        })
    }
}

/// What a tool call or a link says: a URL, or a repository and a number.
#[derive(Debug, Clone, Copy, Default)]
pub struct TargetInput<'a> {
    pub url: Option<&'a str>,
    pub repository: Option<&'a str>,
    pub number: Option<u64>,
    pub host: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TargetError {
    #[error(
        "This is not a recognised pull request URL. For other HTTP(S) URLs, also pass repository and number."
    )]
    UrlInvalid,
    #[error("Pass either url, or both repository and number.")]
    Incomplete,
    #[error("This thread's project has no recognised remote. Pass host or url.")]
    HostRequired,
    #[error("Pass repository as owner/repo, without the host.")]
    RepositoryInvalid,
}

/// The pull request `input` names. A bare number is one of the project's own repository.
///
/// # Errors
/// When the input does not say which pull request is meant.
pub fn resolve_target(
    input: TargetInput<'_>,
    project: Option<&repo::Locator>,
) -> Result<PullRef, TargetError> {
    let project_host = project.map(|project| project.host.to_ascii_lowercase());
    if let Some(raw) = input.url {
        if let Some(found) = PullRef::from_url(raw) {
            return Ok(found);
        }
        // Another page of GitHub is not a pull request; another site may be a mirror of one.
        let (host, _) = repo::web_url(raw).ok_or(TargetError::UrlInvalid)?;
        let github = host == "github.com" || project_host.as_deref() == Some(&host);
        let (false, Some(repository), Some(number)) = (github, input.repository, input.number)
        else {
            return Err(TargetError::UrlInvalid);
        };
        return Ok(PullRef {
            host,
            repository: repository.trim().to_ascii_lowercase(),
            number,
        });
    }
    let own = project
        .filter(|_| {
            input
                .host
                .is_none_or(|host| Some(host.to_ascii_lowercase()) == project_host)
        })
        .map(repo::Locator::name_with_owner);
    let (Some(repository), Some(number)) =
        (input.repository.map(str::to_owned).or(own), input.number)
    else {
        return Err(TargetError::Incomplete);
    };
    let host = input
        .host
        .map(str::to_ascii_lowercase)
        .or(project_host)
        .ok_or(TargetError::HostRequired)?;
    let repository = repository.trim().to_ascii_lowercase();
    if repo::parse_selector(&repository, &host).is_none_or(|l| l.name_with_owner() != repository) {
        return Err(TargetError::RepositoryInvalid);
    }
    Ok(PullRef {
        host,
        repository,
        number,
    })
}

/// The state of a pull request, as the chat list, the chat and a watch need it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PullRequest {
    pub host: String,
    /// `owner/name` as it was asked for.
    pub repository: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub state: State,
    pub is_draft: bool,
    pub mergeability: Mergeability,
    pub review_decision: Option<ReviewDecision>,
    pub checks_state: Option<ChecksState>,
    pub head_branch: String,
    pub base_branch: String,
    pub head_sha: Option<String>,
    pub is_cross_repository: bool,
    pub head_repository: Option<String>,
    pub head_repository_owner: Option<String>,
    pub author: Option<String>,
    pub updated_at: String,
    pub merged_at: Option<String>,
    pub closed_at: Option<String>,
    pub merged_by: Option<String>,
    pub merge_commit_sha: Option<String>,
    /// What a watch compares to see whether there is anything new to read.
    #[serde(skip)]
    pub fingerprint: Fingerprint,
    /// What others said last, when [`GitHub::pull_requests_with_remarks`] was asked for it.
    #[serde(skip)]
    pub remarks: Vec<Comment>,
}

/// One pull request read in full: its state and every check.
#[derive(Debug, Clone, Default)]
pub struct Detail {
    pub pull_request: PullRequest,
    /// Failures first. A check with `placeholder` stands for what could not be read.
    pub checks: Vec<Check>,
    /// Whose `gh` asked.
    pub viewer: Option<String>,
    pub merge_queue_removal: Option<MergeQueueRemoval>,
}

impl Detail {
    #[must_use]
    pub fn reading(&self) -> WatchReading<'_> {
        WatchReading {
            head_sha: self.pull_request.head_sha.as_deref(),
            checks: &self.checks,
            mergeability: self.pull_request.mergeability,
            viewer: self.viewer.as_deref(),
            author: self.pull_request.author.as_deref(),
            merge_queue_removal: self.merge_queue_removal.as_ref(),
        }
    }
}

pub(crate) const FIELDS: &str = "fragment Pull on PullRequest{number title url state isDraft mergeable reviewDecision updatedAt mergedAt closedAt headRefName baseRefName headRefOid isCrossRepository headRepository{nameWithOwner}headRepositoryOwner{login}author{login}mergedBy{login}mergeCommit{oid}latestReviews(first:20){nodes{state isMinimized}}commits(last:1){nodes{commit{statusCheckRollup{state contexts{checkRunCountsByState{state count}statusContextCountsByState{state count}}}}}}}";

const WATCHED: &str = "fragment Watched on PullRequest{comments(first:100 orderBy:{field:UPDATED_AT direction:DESC}){totalCount nodes{lastEditedAt}}reviews(last:100){totalCount nodes{lastEditedAt}}reviewThreads{totalCount}mergeQueueRemovals:timelineItems(itemTypes:[REMOVED_FROM_MERGE_QUEUE_EVENT])@include(if:$mergeQueue){filteredCount}}";

/// A review with line comments alone has no words of its own; so has an answer to one.
const LATEST: &str = "fragment Latest on PullRequest{latestComments:comments(first:10 orderBy:{field:UPDATED_AT direction:DESC}){nodes{id author{login}body createdAt lastEditedAt isMinimized}}latestRemarks:reviews(last:10){nodes{id author{login}body state submittedAt lastEditedAt isMinimized}}}";

const DETAIL: &str = "query($owner:String!$name:String!$number:Int!$required:Boolean!$detailed:Boolean!$mergeQueue:Boolean!$after:String){viewer{login}repository(owner:$owner name:$name){pullRequest(number:$number){...Pull mergeQueueRemovals:timelineItems(last:1 itemTypes:[REMOVED_FROM_MERGE_QUEUE_EVENT])@include(if:$mergeQueue){nodes{...on RemovedFromMergeQueueEvent{id createdAt reason}}}page:commits(last:1){nodes{commit{statusCheckRollup{state contexts(first:100 after:$after)@include(if:$detailed){pageInfo{hasNextPage endCursor}nodes{...CheckContext}}}}}}}}}fragment CheckContext on StatusCheckRollupContext{__typename...on StatusContext{context state targetUrl createdAt description isRequired(pullRequestNumber:$number)@include(if:$required)}...on CheckRun{name status conclusion startedAt completedAt detailsUrl isRequired(pullRequestNumber:$number)@include(if:$required)checkSuite{workflowRun{event runNumber workflow{id name}}}}}";

const REMARKS: &str = "query($owner:String!$name:String!$number:Int!$first:Boolean!$before:String){repository(owner:$owner name:$name){pullRequest(number:$number){comments(last:100 orderBy:{field:UPDATED_AT direction:ASC})@include(if:$first){nodes{...Said createdAt}}reviews(last:100)@include(if:$first){nodes{...Said state submittedAt}}dismissals:timelineItems(last:100 itemTypes:[REVIEW_DISMISSED_EVENT])@include(if:$first){nodes{...on ReviewDismissedEvent{dismissalMessage review{id}}}}reviewThreads(last:100 before:$before){pageInfo{hasPreviousPage startCursor}nodes{path comments(last:30){nodes{...on PullRequestReviewComment{id author{login}body createdAt lastEditedAt url isMinimized}}}}}}}}fragment Said on Comment{id author{login}body lastEditedAt ...on IssueComment{url isMinimized}...on PullRequestReview{url isMinimized}}";

const HEADS: &str = "query($owner:String!$name:String!$head:String!$after:String){repository(owner:$owner name:$name){pullRequests(first:100 after:$after states:[OPEN]headRefName:$head){pageInfo{hasNextPage endCursor}nodes{number headRefOid isCrossRepository headRepositoryOwner{login}}}}}";

const PAGE_ROLLUP: &str = "/page/nodes/0/commit/statusCheckRollup";
const PAGE_CONTEXTS: &str = "/page/nodes/0/commit/statusCheckRollup/contexts";

fn has_merge_queue(host: &str) -> bool {
    host == "github.com" || host.ends_with(".ghe.com")
}

fn login(raw: &Value, key: &str) -> Option<String> {
    raw.get(key).and_then(|actor| trimmed(actor, "login"))
}

/// The repository's verdict, corrected by the latest reviews where it says nothing.
fn review_decision(pull: &Value) -> Option<ReviewDecision> {
    let summarized = match text(pull, "reviewDecision") {
        "APPROVED" => return Some(ReviewDecision::Approved),
        "CHANGES_REQUESTED" => return Some(ReviewDecision::ChangesRequested),
        "REVIEW_REQUIRED" => Some(ReviewDecision::ReviewRequired),
        _ => None,
    };
    let states: HashSet<&str> = nodes(pull, "latestReviews")
        .filter(|review| !flag(review, "isMinimized"))
        .map(|review| text(review, "state"))
        .collect();
    if states.contains("CHANGES_REQUESTED") {
        Some(ReviewDecision::ChangesRequested)
    } else if summarized.is_none() && states.contains("APPROVED") {
        Some(ReviewDecision::Approved)
    } else {
        summarized
    }
}

fn mergeability(pull: &Value) -> Mergeability {
    match text(pull, "mergeable") {
        "MERGEABLE" => Mergeability::Mergeable,
        "CONFLICTING" => Mergeability::Conflicting,
        _ => Mergeability::Unknown,
    }
}

fn rollup(pull: &Value) -> Option<&Value> {
    nodes(pull, "commits")
        .next()?
        .pointer("/commit/statusCheckRollup")
        .filter(|rollup| !rollup.is_null())
}

fn fingerprint(pull: &Value) -> Fingerprint {
    let newest_edit = |key: &str| {
        nodes(pull, key)
            .map(|node| text(node, "lastEditedAt"))
            .max()
            .unwrap_or_default()
            .to_owned()
    };
    let total = |key: &str| {
        pull.get(key)
            .map_or(0, |c| count(c, "totalCount"))
            .to_string()
    };
    let contexts = rollup(pull).and_then(|rollup| rollup.get("contexts"));
    let states = |key: &str| {
        let mut states: Vec<String> = contexts
            .into_iter()
            .flat_map(|contexts| list(contexts, key))
            .filter(|entry| count(entry, "count") > 0)
            .map(|entry| format!("{}:{}", text(entry, "state"), count(entry, "count")))
            .collect();
        states.sort();
        states.join(",")
    };
    Fingerprint {
        status: [
            owned(pull, "state"),
            owned(pull, "mergeable"),
            owned(pull, "headRefOid"),
            states("checkRunCountsByState"),
            states("statusContextCountsByState"),
            pull.get("mergeQueueRemovals")
                .map_or(0, |removals| count(removals, "filteredCount"))
                .to_string(),
        ]
        .join(" "),
        remarks: [
            total("comments"),
            newest_edit("comments"),
            total("reviews"),
            newest_edit("reviews"),
            total("reviewThreads"),
        ]
        .join(" "),
    }
}

/// A `Pull` fragment of the repository `repository` on `host`.
pub(crate) fn decode(host: &str, repository: &str, pull: &Value) -> PullRequest {
    PullRequest {
        host: host.to_owned(),
        repository: repository.to_owned(),
        number: count(pull, "number"),
        title: owned(pull, "title"),
        url: owned(pull, "url"),
        state: match text(pull, "state") {
            "MERGED" => State::Merged,
            "CLOSED" => State::Closed,
            _ => State::Open,
        },
        is_draft: flag(pull, "isDraft"),
        mergeability: mergeability(pull),
        review_decision: review_decision(pull),
        checks_state: rollup(pull)
            .filter(|rollup| trimmed(rollup, "state").is_some())
            .and_then(|rollup| checks::summary([checks::status(rollup)])),
        head_branch: owned(pull, "headRefName"),
        base_branch: owned(pull, "baseRefName"),
        head_sha: trimmed(pull, "headRefOid"),
        is_cross_repository: flag(pull, "isCrossRepository"),
        head_repository: pull
            .get("headRepository")
            .and_then(|head| trimmed(head, "nameWithOwner")),
        head_repository_owner: login(pull, "headRepositoryOwner"),
        author: login(pull, "author"),
        updated_at: owned(pull, "updatedAt"),
        merged_at: trimmed(pull, "mergedAt"),
        closed_at: trimmed(pull, "closedAt"),
        merged_by: login(pull, "mergedBy"),
        merge_commit_sha: pull
            .get("mergeCommit")
            .and_then(|commit| trimmed(commit, "oid")),
        fingerprint: fingerprint(pull),
        remarks: Vec::new(),
    }
}

/// What others than the one who asks said last, from a `Latest` fragment.
fn latest_remarks(pull: &Value, viewer: Option<&str>) -> Vec<Comment> {
    let shown = |node: &&Value| !flag(node, "isMinimized");
    let comments = nodes(pull, "latestComments")
        .filter(shown)
        .map(|node| comment(node, CommentKind::IssueComment, owned(node, "createdAt")));
    let reviews = nodes(pull, "latestRemarks").filter(shown).map(|node| {
        let review = comment(node, CommentKind::Review, owned(node, "submittedAt"));
        let state = trimmed(node, "state");
        let is_silent = state.as_deref() == Some("COMMENTED") && review.body.trim().is_empty();
        Comment {
            review_state: state.filter(|_| !is_silent),
            ..review
        }
    });
    let author = login(pull, "author");
    let own = viewer.or(author.as_deref());
    comments
        .chain(reviews)
        .filter(|remark| is_from_others(remark, own))
        .collect()
}

/// One query with an alias per pull request. `with_remarks` says of which it asks what was said
/// last.
fn batch(refs: &[&PullRef], with_remarks: &HashSet<PullRef>) -> (String, Value) {
    let mut declared = String::new();
    let mut fields = String::new();
    let mut variables = Map::new();
    for (i, reference) in refs.iter().enumerate() {
        let (owner, name) = reference.owner_name();
        declared.push_str(&format!("$o{i}:String!$n{i}:String!$p{i}:Int!"));
        let latest = if with_remarks.contains(*reference) {
            " ...Latest"
        } else {
            ""
        };
        fields.push_str(&format!(
            "r{i}:repository(owner:$o{i} name:$n{i}){{pullRequest(number:$p{i}){{...Pull ...Watched{latest}}}}}"
        ));
        variables.insert(format!("o{i}"), owner.into());
        variables.insert(format!("n{i}"), name.into());
        variables.insert(format!("p{i}"), reference.number.into());
    }
    let host = refs.first().map_or("", |reference| &reference.host);
    variables.insert("mergeQueue".into(), has_merge_queue(host).into());
    // GitHub refuses a fragment that nothing uses.
    let latest = if refs
        .iter()
        .any(|reference| with_remarks.contains(*reference))
    {
        LATEST
    } else {
        ""
    };
    (
        format!(
            "query({declared}$mergeQueue:Boolean!){{viewer{{login}}{fields}}}{FIELDS}{WATCHED}{latest}"
        ),
        Value::Object(variables),
    )
}

/// Refused check details: a token that may not read them still gets the overall state.
fn refused_checks(errors: &[GqlError]) -> bool {
    !errors.is_empty()
        && errors.iter().all(|error| {
            error.kind.as_deref() == Some("FORBIDDEN")
                && matches!(
                    error.message.as_str(),
                    "Resource not accessible by personal access token"
                        | "Resource not accessible by integration"
                )
                && error.path.iter().any(|part| part == "statusCheckRollup")
        })
}

/// A workflow run the checks list does not show yet.
struct Run {
    id: u64,
    name: String,
    url: Option<String>,
    pull_requests: Vec<u64>,
}

fn run(raw: &Value) -> Run {
    let id = count(raw, "id");
    Run {
        id,
        name: trimmed(raw, "name").unwrap_or_else(|| format!("Workflow run {id}")),
        url: trimmed(raw, "html_url"),
        pull_requests: list(raw, "pull_requests")
            .map(|pull| count(pull, "number"))
            .collect(),
    }
}

/// Adds the runs that have no job among `checks` yet: unfinished ones, those waiting for a
/// maintainer, and a placeholder when GitHub could not say which wait.
fn assemble(
    mut checks: Vec<Check>,
    unfinished: &[Run],
    approvals: &[Run],
    unavailable: bool,
) -> Vec<Check> {
    let represented = |checks: &[Check], statuses: &[CheckStatus]| -> HashSet<u64> {
        checks
            .iter()
            .filter(|check| statuses.contains(&check.status))
            .filter_map(|check| {
                let after = check.url.as_deref()?.split_once("/actions/runs/")?.1;
                after.split(['/', '?', '#']).next()?.parse().ok()
            })
            .collect()
    };
    let added = |run: &Run, status, description: &str| Check {
        name: run.name.clone(),
        status,
        description: Some(description.to_owned()),
        url: run.url.clone(),
        ..Check::default()
    };
    let running = represented(
        &checks,
        &[CheckStatus::Pending, CheckStatus::ActionRequired],
    );
    for run in unfinished.iter().filter(|run| !running.contains(&run.id)) {
        let description = "This workflow run has not finished.";
        checks.push(added(run, CheckStatus::Pending, description));
    }
    let waiting = represented(&checks, &[CheckStatus::ActionRequired]);
    for run in approvals.iter().filter(|run| !waiting.contains(&run.id)) {
        let description = "A maintainer must approve this workflow before it can run.";
        checks.push(added(run, CheckStatus::ActionRequired, description));
    }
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

fn comment(node: &Value, kind: CommentKind, created_at: String) -> Comment {
    Comment {
        id: owned(node, "id"),
        kind,
        author: login(node, "author").map(|login| Actor { login }),
        body: owned(node, "body"),
        created_at,
        edited_at: trimmed(node, "lastEditedAt"),
        url: trimmed(node, "url"),
        ..Comment::default()
    }
}

/// Comments, reviews and line comments of a `pullRequest` node.
fn remarks_of(pull: &Value, dismissals: &BTreeMap<String, String>, out: &mut Vec<Comment>) {
    let shown = |node: &&Value| !flag(node, "isMinimized");
    out.extend(
        nodes(pull, "comments")
            .filter(shown)
            .map(|node| comment(node, CommentKind::IssueComment, owned(node, "createdAt"))),
    );
    for review in nodes(pull, "reviews").filter(shown) {
        let state = trimmed(review, "state");
        let verdict = matches!(
            state.as_deref(),
            Some("APPROVED" | "CHANGES_REQUESTED" | "DISMISSED")
        );
        let silent = text(review, "body").trim().is_empty();
        let Some(submitted) = trimmed(review, "submittedAt").filter(|_| verdict || !silent) else {
            continue;
        };
        let mut remark = comment(review, CommentKind::Review, submitted);
        // A dismissed review with no words of its own shows why it was dismissed.
        if state.as_deref() == Some("DISMISSED")
            && without_html_comments(&remark.body).trim().is_empty()
            && let Some(why) = dismissals.get(&remark.id)
        {
            remark.body.clone_from(why);
        }
        remark.review_state = state;
        out.push(remark);
    }
    for thread in nodes(pull, "reviewThreads") {
        let Some(path) = trimmed(thread, "path") else {
            continue;
        };
        out.extend(nodes(thread, "comments").filter(shown).map(|node| Comment {
            path: Some(path.clone()),
            ..comment(node, CommentKind::ReviewComment, owned(node, "createdAt"))
        }));
    }
}

fn without_html_comments(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body;
    while let Some(start) = rest.find("<!--") {
        let Some(end) = rest[start..].find("-->") else {
            break;
        };
        out.push_str(&rest[..start]);
        rest = &rest[start + end + 3..];
    }
    out.push_str(rest);
    out
}

impl GitHub {
    /// The state of every pull request given, in as few requests as possible. A watch's sweep and
    /// the linked pull requests of all chats go in together. Each pull request has its own
    /// outcome, so one in a deleted repository fails alone.
    pub async fn pull_requests(&self, refs: &[PullRef]) -> Vec<Result<PullRequest>> {
        self.pull_requests_with_remarks(refs, &HashSet::new()).await
    }

    /// The same, and in the same requests what others said last on those in `with_remarks`.
    pub async fn pull_requests_with_remarks(
        &self,
        refs: &[PullRef],
        with_remarks: &HashSet<PullRef>,
    ) -> Vec<Result<PullRequest>> {
        let mut out: Vec<Option<Result<PullRequest>>> = refs.iter().map(|_| None).collect();
        let mut hosts: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (index, reference) in refs.iter().enumerate() {
            hosts.entry(&reference.host).or_default().push(index);
        }
        for (host, indexes) in hosts {
            for chunk in indexes.chunks(BATCH) {
                let asked: Vec<&PullRef> = chunk.iter().map(|&i| &refs[i]).collect();
                let (query, variables) = batch(&asked, with_remarks);
                match self.graphql(host, &query, variables).await {
                    Err(error) => {
                        for &i in chunk {
                            out[i] = Some(Err(error.clone()));
                        }
                    }
                    Ok((data, errors)) => {
                        let viewer = login(&data, "viewer");
                        for (alias, &i) in chunk.iter().enumerate() {
                            let key = format!("r{alias}");
                            // An error without a path belongs to the whole request.
                            let own: Vec<GqlError> = errors
                                .iter()
                                .filter(|error| {
                                    error.path.first().is_none_or(|part| *part == key.as_str())
                                })
                                .cloned()
                                .collect();
                            let pull = data
                                .get(&key)
                                .and_then(|repository| repository.get("pullRequest"))
                                .filter(|pull| !pull.is_null());
                            out[i] = Some(match pull {
                                Some(pull) if own.is_empty() => Ok(PullRequest {
                                    remarks: latest_remarks(pull, viewer.as_deref()),
                                    ..decode(host, &refs[i].repository, pull)
                                }),
                                None if own.is_empty() => Err(Error::PullRequestMissing),
                                _ => Err(answer_error(host, &own)),
                            });
                        }
                    }
                }
            }
        }
        out.into_iter().flatten().collect()
    }

    /// The state of one pull request.
    pub async fn pull_request(&self, reference: &PullRef) -> Result<PullRequest> {
        self.pull_requests(std::slice::from_ref(reference))
            .await
            .pop()
            .unwrap_or(Err(Error::PullRequestMissing))
    }

    /// A `pullRequest` query of one pull request, with the answer around it.
    async fn one(
        &self,
        reference: &PullRef,
        query: &str,
        mut variables: Map<String, Value>,
    ) -> Result<(Value, Vec<GqlError>)> {
        let (owner, name) = reference.owner_name();
        variables.insert("owner".into(), owner.into());
        variables.insert("name".into(), name.into());
        variables.insert("number".into(), reference.number.into());
        self.graphql(&reference.host, query, Value::Object(variables))
            .await
    }

    /// The title and the text of a pull request or an issue.
    ///
    /// # Errors
    /// When it is not there, or GitHub cannot be asked.
    pub async fn subject(&self, reference: &PullRef) -> Result<(String, String)> {
        let path = format!("repos/{}/issues/{}", reference.repository, reference.number);
        let subject = self.get(&reference.host, &path).await?;
        Ok((owned(&subject, "title"), owned(&subject, "body")))
    }

    /// Checks, conflict and merge queue of a pull request that changed: one query, and for an open
    /// one the workflow runs that have no check yet.
    pub async fn detail(&self, reference: &PullRef) -> Result<Detail> {
        let dot_com = reference.host == "github.com";
        let query = format!("{DETAIL}{FIELDS}");
        let mut detailed = true;
        let mut after: Option<String> = None;
        let mut contexts = Vec::new();
        let mut head = String::new();
        let mut pages = 0;
        let (viewer, pull) = loop {
            let variables = Map::from_iter([
                ("required".to_owned(), Value::from(dot_com)),
                ("detailed".to_owned(), Value::from(detailed)),
                (
                    "mergeQueue".to_owned(),
                    Value::from(has_merge_queue(&reference.host)),
                ),
                ("after".to_owned(), Value::from(after.clone())),
            ]);
            let (mut data, errors) = self.one(reference, &query, variables).await?;
            if detailed && refused_checks(&errors) {
                detailed = false;
                after = None;
                contexts.clear();
                pages = 0;
                continue;
            }
            if !errors.is_empty() {
                return Err(answer_error(&reference.host, &errors));
            }
            let viewer = data.get("viewer").and_then(|v| trimmed(v, "login"));
            let pull = data
                .pointer_mut("/repository/pullRequest")
                .filter(|pull| !pull.is_null())
                .map(Value::take)
                .ok_or(Error::PullRequestMissing)?;
            if pages > 0 && head != text(&pull, "headRefOid") {
                return Err(Error::failed(
                    "Pull request head changed while reading checks.",
                ));
            }
            head = owned(&pull, "headRefOid");
            pages += 1;
            let page = pull.pointer(PAGE_CONTEXTS);
            contexts.extend(
                page.into_iter()
                    .flat_map(|page| list(page, "nodes").cloned()),
            );
            let next = page
                .and_then(|page| page.get("pageInfo"))
                .filter(|info| flag(info, "hasNextPage"))
                .and_then(|info| trimmed(info, "endCursor"));
            if next.is_none() || next == after || pages >= CHECK_PAGES {
                break (viewer, pull);
            }
            after = next;
        };
        let mut checks = match pull.pointer(PAGE_ROLLUP).filter(|rollup| !rollup.is_null()) {
            Some(rollup) if !detailed => checks::of_contexts(&[serde_json::json!({
                "context": "Overall check status",
                "state": rollup.get("state"),
                "description": "Individual checks are unavailable with the current GitHub credential.",
                "targetUrl": format!("{}/checks", text(&pull, "url")),
            })]),
            _ => checks::of_contexts(&contexts),
        };
        if text(&pull, "state") == "OPEN" && !head.is_empty() {
            let (approvals, unfinished) = tokio::join!(
                self.awaiting_approval(reference, &pull),
                self.unfinished_runs(reference, &head)
            );
            let (approvals, unavailable) = match approvals {
                Ok(runs) => (runs, false),
                Err(error) if error.is_rate_limited() => return Err(error),
                Err(_) => (Vec::new(), true),
            };
            let unfinished = match unfinished {
                Err(error) if error.is_rate_limited() => return Err(error),
                read => read.unwrap_or_default(),
            };
            checks = assemble(checks, &unfinished, &approvals, unavailable);
        }
        let mut pull_request = decode(&reference.host, &reference.repository, &pull);
        // Only the batched read asks for what the fingerprint counts.
        pull_request.fingerprint = Fingerprint::default();
        Ok(Detail {
            pull_request,
            checks,
            viewer,
            merge_queue_removal: nodes(&pull, "mergeQueueRemovals")
                .last()
                .filter(|removal| removal.get("id").is_some())
                .map(|removal| MergeQueueRemoval {
                    id: owned(removal, "id"),
                    removed_at: owned(removal, "createdAt"),
                    reason: trimmed(removal, "reason"),
                }),
        })
    }

    async fn unfinished_runs(&self, reference: &PullRef, head: &str) -> Result<Vec<Run>> {
        let path = format!(
            "repos/{}/actions/runs?head_sha={}&per_page=100",
            repo::encode_path(&reference.repository),
            repo::encode_segment(head)
        );
        let body = self.get(&reference.host, &path).await?;
        Ok(list(&body, "workflow_runs")
            .filter(|raw| {
                matches!(
                    text(raw, "status"),
                    "requested" | "queued" | "pending" | "waiting" | "in_progress"
                )
            })
            .map(run)
            .collect())
    }

    /// Workflow runs of this pull request's head that wait for a maintainer. An error means that
    /// GitHub could not say.
    async fn awaiting_approval(&self, reference: &PullRef, pull: &Value) -> Result<Vec<Run>> {
        let unknown = || Error::Read {
            operation: "workflow approval",
        };
        let head = text(pull, "headRefOid");
        let branch = text(pull, "headRefName");
        let owner = login(pull, "headRepositoryOwner").ok_or_else(unknown)?;
        let cross = flag(pull, "isCrossRepository");
        let mut runs: Vec<Run> = Vec::new();
        for page in 1.. {
            let path = format!(
                "repos/{}/actions/runs?head_sha={}&branch={}&event=pull_request&status=action_required&per_page=100&page={page}",
                repo::encode_path(&reference.repository),
                repo::encode_segment(head),
                repo::encode_segment(branch),
            );
            let body = self.get(&reference.host, &path).await?;
            let read = list(&body, "workflow_runs").count();
            runs.extend(list(&body, "workflow_runs").map(run));
            if runs.len() > WORKFLOW_APPROVAL_LIMIT {
                return Err(unknown());
            }
            if read < 100 {
                break;
            }
        }
        // Only a fork's run may name no pull request.
        if !cross && runs.iter().any(|run| run.pull_requests.is_empty()) {
            return Err(unknown());
        }
        runs.retain(|run| {
            if run.pull_requests.is_empty() {
                cross
            } else {
                run.pull_requests.contains(&reference.number)
            }
        });
        // A fork's run names no pull request, so the head must belong to this one alone.
        if !runs.is_empty() {
            self.sole_head(reference, head, branch, &owner, cross)
                .await?;
        }
        Ok(runs)
    }

    async fn sole_head(
        &self,
        reference: &PullRef,
        head: &str,
        branch: &str,
        owner: &str,
        cross: bool,
    ) -> Result<()> {
        let unknown = || Error::Read {
            operation: "workflow approval",
        };
        let (repository_owner, name) = reference.owner_name();
        let mut found = Vec::new();
        let mut after: Option<String> = None;
        let mut seen = 0;
        loop {
            let variables = serde_json::json!({
                "owner": repository_owner, "name": name, "head": branch, "after": after,
            });
            let (data, errors) = self.graphql(&reference.host, HEADS, variables).await?;
            if !errors.is_empty() {
                return Err(answer_error(&reference.host, &errors));
            }
            let pulls = data
                .pointer("/repository/pullRequests")
                .ok_or_else(unknown)?;
            seen += list(pulls, "nodes").count();
            found.extend(
                list(pulls, "nodes")
                    .filter(|pull| {
                        text(pull, "headRefOid") == head
                            && flag(pull, "isCrossRepository") == cross
                            && login(pull, "headRepositoryOwner")
                                .is_some_and(|login| login.eq_ignore_ascii_case(owner))
                    })
                    .map(|pull| count(pull, "number")),
            );
            let next = pulls
                .get("pageInfo")
                .filter(|info| flag(info, "hasNextPage"))
                .and_then(|info| trimmed(info, "endCursor"));
            match next {
                None => break,
                Some(next) if seen > WORKFLOW_APPROVAL_LIMIT || after.as_ref() == Some(&next) => {
                    return Err(unknown());
                }
                Some(next) => after = Some(next),
            }
        }
        if found == [reference.number] {
            Ok(())
        } else {
            Err(unknown())
        }
    }

    /// What was said on a pull request, oldest first: the newest 100 comments and reviews and the
    /// newest 30 line comments of each thread, enough to hold everything since a watch last looked.
    pub async fn remarks(&self, reference: &PullRef) -> Result<Vec<Comment>> {
        let mut out = Vec::new();
        let mut dismissals = BTreeMap::new();
        let mut before: Option<String> = None;
        for page in 0..THREAD_PAGES {
            let variables = Map::from_iter([
                ("first".to_owned(), Value::from(page == 0)),
                ("before".to_owned(), Value::from(before.clone())),
            ]);
            let (data, errors) = self.one(reference, REMARKS, variables).await?;
            if !errors.is_empty() {
                return Err(answer_error(&reference.host, &errors));
            }
            let pull = data
                .pointer("/repository/pullRequest")
                .filter(|pull| !pull.is_null())
                .ok_or(Error::PullRequestMissing)?;
            for node in nodes(pull, "dismissals") {
                let review = node.get("review").and_then(|review| trimmed(review, "id"));
                if let Some((review, why)) = review.zip(trimmed(node, "dismissalMessage")) {
                    dismissals.insert(review, why);
                }
            }
            remarks_of(pull, &dismissals, &mut out);
            before = pull
                .pointer("/reviewThreads/pageInfo")
                .filter(|info| flag(info, "hasPreviousPage"))
                .and_then(|info| trimmed(info, "startCursor"));
            if before.is_none() {
                break;
            }
        }
        out.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        Ok(out)
    }
}
