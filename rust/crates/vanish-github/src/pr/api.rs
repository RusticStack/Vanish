//! Reads and writes of pull requests, one method per thing GitHub is asked.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Map, Value, json};

use super::decode::{self, Core, WatchFingerprint};
use crate::GitHub;
use crate::api::{Method, Rest, answer_error, interactive, is_interactive};
use crate::cache::{Bounded, lock};
use crate::documents::document;
use crate::error::{Error, GqlError, Result};
use crate::model::*;
use crate::value::*;

const DIFF_MAX_BYTES: usize = 8 * 1024 * 1024;
const WITHHELD_FILE_DIFF_MAX_BYTES: usize = 32 * 1024 * 1024;
const WITHHELD_FILE_MAX_LINE: usize = 1_000;
const DIFF_TIMEOUT: Duration = Duration::from_secs(60);
const DIFF_FILE_MAX_BYTES: usize = 1024 * 1024;
const DIFF_FILES_PAGE_SIZE: usize = 30;
pub const FILES_VIEWED_PER_REQUEST: usize = 100;
const FILES_VIEWED_MAX_PAGES: usize = 5;
const REVIEW_THREAD_PAGES: usize = 10;
const CHECK_CONTEXT_PAGES: usize = 10;
pub const BATCH_SIZE: usize = 25;
const BATCH_WINDOW: Duration = Duration::from_millis(10);
const WORKFLOW_APPROVAL_LIMIT: usize = 1_000;
const IDENTITY_AGE: Duration = Duration::from_secs(10 * 60);
const REFUSAL_AGE: Duration = Duration::from_secs(10 * 60);
const VALIDATOR_AGE: Duration = Duration::from_secs(60 * 60);
const ARTIFACT_BODY_CHARS: usize = 32_000;
const ARTIFACT_HTML_BYTES: usize = 2 * 1024 * 1024;
const ARTIFACT_PAGE_BYTES: usize = 64 * 1024 * 1024;

/// One pull request on one host.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Target {
    pub host: String,
    /// `owner/name`.
    pub repository: String,
    pub number: u64,
}

impl Target {
    #[must_use]
    pub fn new(host: impl Into<String>, repository: impl Into<String>, number: u64) -> Self {
        Self {
            host: host.into(),
            repository: repository.into(),
            number,
        }
    }

    #[must_use]
    pub fn owner_name(&self) -> (&str, &str) {
        owner_name(&self.repository)
    }

    pub(crate) fn variables(&self) -> Map<String, Value> {
        let (owner, name) = self.owner_name();
        object_of(json!({ "owner": owner, "name": name, "number": self.number }))
    }

    pub(crate) fn variables_value(&self) -> Value {
        Value::Object(self.variables())
    }

    pub(crate) fn rest_root(&self) -> String {
        let (owner, name) = self.owner_name();
        format!("repos/{owner}/{name}")
    }

    fn dot_com(&self) -> bool {
        self.host.eq_ignore_ascii_case("github.com")
    }
}

/// The last two segments of a repository selector.
#[must_use]
pub fn owner_name(repository: &str) -> (&str, &str) {
    let mut parts = repository
        .trim()
        .rsplit('/')
        .filter(|part| !part.is_empty());
    let name = parts.next().unwrap_or_default();
    (parts.next().unwrap_or_default(), name)
}

/// Whether GitHub can address this as `owner/name`.
#[must_use]
pub fn addressable(repository: &str) -> bool {
    let part = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    };
    repository
        .trim()
        .split_once('/')
        .is_some_and(|(owner, name)| part(owner) && part(name))
}

fn object_of(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

pub(crate) fn is_commit_sha(value: &str) -> bool {
    (7..=64).contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(crate) fn encode(segment: &str) -> String {
    use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
    const COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'!')
        .remove(b'~')
        .remove(b'*')
        .remove(b'\'')
        .remove(b'(')
        .remove(b')');
    utf8_percent_encode(segment, COMPONENT).to_string()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub account_id: String,
    pub viewer: String,
}

#[derive(Debug, Clone)]
pub struct WorkflowRun {
    pub pull_request_numbers: Vec<u64>,
    pub id: u64,
    pub name: String,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ViewerFields {
    pub can_update: bool,
    pub did_author: bool,
}

/// The review threads of a pull request with everything read next to them.
#[derive(Debug, Clone, Default)]
pub struct ThreadRead {
    pub comments: Vec<Comment>,
    pub dismissals: BTreeMap<String, String>,
    pub threads: Vec<ReviewThread>,
    pub comment_count: u64,
    pub truncated: bool,
    pub threads_truncated: bool,
    pub reactions: Vec<ReactionGroup>,
    pub reactions_by_id: HashMap<String, Vec<ReactionGroup>>,
    pub edited_at_by_id: HashMap<String, String>,
    pub reviewers: Vec<Actor>,
    pub avatars_by_login: HashMap<String, String>,
    pub bot_logins: HashSet<String>,
    pub viewer: ViewerFields,
}

#[derive(Debug, Clone, Default)]
pub struct ActivityRead {
    pub author: Option<Actor>,
    pub comments: Vec<Comment>,
    pub commits: Vec<Commit>,
    pub truncated: bool,
}

/// Additions, deletions and changed files of one commit.
type CommitStats = (u64, u64, Option<u64>);

#[derive(Debug)]
struct Caches {
    identities: Bounded<Identity>,
    node_ids: Bounded<String>,
    validators: Bounded<(String, Value)>,
    refused_reviewers: Bounded<()>,
    refused_checks: Bounded<()>,
    commit_stats: Bounded<HashMap<String, CommitStats>>,
}

#[derive(Debug, Clone)]
pub struct PullApi {
    github: GitHub,
    caches: Arc<Mutex<Caches>>,
}

impl PullApi {
    #[must_use]
    pub fn new(github: GitHub) -> Self {
        Self {
            github,
            caches: Arc::new(Mutex::new(Caches {
                identities: Bounded::new(128, Some(IDENTITY_AGE)),
                node_ids: Bounded::new(128, None),
                validators: Bounded::new(512, Some(VALIDATOR_AGE)),
                refused_reviewers: Bounded::new(512, Some(REFUSAL_AGE)),
                refused_checks: Bounded::new(512, Some(REFUSAL_AGE)),
                commit_stats: Bounded::new(128, None),
            })),
        }
    }

    #[must_use]
    pub fn github(&self) -> &GitHub {
        &self.github
    }

    // --- Requests ---

    async fn raw(
        &self,
        host: &str,
        operation: &'static str,
        name: &str,
        variables: Value,
        reserve: bool,
    ) -> Result<crate::api::GraphQlAnswer> {
        self.github
            .graphql(host, operation, document(name), variables, reserve)
            .await
    }

    /// Runs a query; any error in the answer fails it.
    pub(crate) async fn gql(
        &self,
        host: &str,
        operation: &'static str,
        name: &str,
        variables: Value,
        reserve: bool,
    ) -> Result<Value> {
        let answer = self.raw(host, operation, name, variables, reserve).await?;
        if answer.errors.is_empty() {
            Ok(answer.data)
        } else {
            Err(answer_error(host, operation, answer))
        }
    }

    fn not_found(host: &str, operation: &'static str) -> Error {
        Error::NotFound {
            host: host.to_owned(),
            operation,
            github_errors: Vec::new(),
            account: None,
            repository_visible: false,
        }
    }

    /// `data.repository.pullRequest`, or not found.
    fn pull_request_of(data: &Value, t: &Target, operation: &'static str) -> Result<Value> {
        data.pointer("/repository/pullRequest")
            .filter(|pr| !pr.is_null())
            .cloned()
            .ok_or_else(|| Self::not_found(&t.host, operation))
    }

    fn repository_of(data: &Value, host: &str, operation: &'static str) -> Result<Value> {
        object(data, "repository")
            .cloned()
            .ok_or_else(|| Self::not_found(host, operation))
    }

    async fn rest_json(&self, host: &str, operation: &'static str, path: String) -> Result<Value> {
        self.github
            .rest(Rest::get(host, operation, path))
            .await?
            .json(operation)
    }

    /// A GET that costs no quota while the answer has not changed.
    async fn revalidated(
        &self,
        host: &str,
        operation: &'static str,
        path: String,
    ) -> Result<Value> {
        let key = format!("{}\0{operation}\0{path}", self.github.scope(host).await?);
        let held = lock(&self.caches).validators.get(&key);
        let mut rest = Rest::get(host, operation, path);
        rest.if_none_match = held.as_ref().map(|(etag, _)| etag.clone());
        let response = self.github.rest(rest).await?;
        if response.status == 304
            && let Some(held) = held
        {
            lock(&self.caches).validators.put(key, held.clone());
            return Ok(held.1);
        }
        let value: Value = response.json(operation)?;
        let mut caches = lock(&self.caches);
        match response.header("etag").filter(|etag| !etag.is_empty()) {
            Some(etag) => caches.validators.put(key, (etag.to_owned(), value.clone())),
            None => caches.validators.remove(&key),
        }
        Ok(value)
    }

    /// Joins the lookups asked within a few milliseconds into one request per host.
    async fn batched(
        &self,
        host: &str,
        operation: &'static str,
        name: &'static str,
        input: Map<String, Value>,
    ) -> Result<Value> {
        self.github
            .batched(host, operation, name, input, BATCH_WINDOW, BATCH_SIZE)
            .await
    }

    // --- Identity ---

    /// Who `gh` is signed in as, asked at most every ten minutes.
    pub async fn identity(&self, host: &str) -> Result<Identity> {
        let key = self.github.scope(host).await?;
        if let Some(identity) = lock(&self.caches).identities.get(&key) {
            return Ok(identity);
        }
        let operation = "getRoutingIdentity";
        let mut rest = Rest::get(host, operation, "user");
        rest.allow_reserve = true;
        let (id, login) = match self.github.rest(rest).await {
            Ok(response) => {
                let user: Value = response.json(operation)?;
                (
                    user.get("id").and_then(Value::as_u64),
                    trimmed(&user, "login"),
                )
            }
            Err(error) if error.status() == Some(403) => {
                let data = self
                    .gql(host, operation, "RoutingIdentityViewer", json!({}), true)
                    .await?;
                let viewer = data.get("viewer").cloned().unwrap_or_default();
                (
                    viewer.get("databaseId").and_then(Value::as_u64),
                    trimmed(&viewer, "login"),
                )
            }
            Err(error) => return Err(error),
        };
        let (Some(id), Some(viewer)) = (id.filter(|id| *id > 0), login) else {
            return Err(Error::refused(
                "GitHubViewerLoginUnavailableError",
                "GitHub returned no login for the authenticated account.",
            ));
        };
        let identity = Identity {
            account_id: id.to_string(),
            viewer,
        };
        lock(&self.caches).identities.put(key, identity.clone());
        Ok(identity)
    }

    // --- Node ids ---

    pub(crate) async fn node_id(&self, t: &Target, operation: &'static str) -> Result<String> {
        let (owner, name) = t.owner_name();
        let key = format!("{} {owner}/{name} {}", t.host, t.number);
        if let Some(id) = lock(&self.caches).node_ids.get(&key) {
            return Ok(id);
        }
        let data = self
            .gql(
                &t.host,
                operation,
                "PullRequestNodeId",
                Value::Object(t.variables()),
                true,
            )
            .await?;
        let id = data
            .pointer("/repository/pullRequest/id")
            .and_then(Value::as_str)
            .ok_or_else(|| Self::not_found(&t.host, operation))?
            .to_owned();
        lock(&self.caches).node_ids.put(key, id.clone());
        Ok(id)
    }

    /// Whether a comment, review or thread id belongs to this pull request.
    async fn require_subject(
        &self,
        t: &Target,
        subject: &str,
        operation: &'static str,
    ) -> Result<()> {
        let mut variables = t.variables();
        variables.insert("subjectId".into(), subject.into());
        let data = self
            .gql(
                &t.host,
                operation,
                "PullRequestSubject",
                Value::Object(variables),
                true,
            )
            .await?;
        let expected = data
            .pointer("/repository/pullRequest/id")
            .and_then(Value::as_str);
        let node = data.get("node").unwrap_or(&Value::Null);
        let actual = [
            "pullRequest",
            "reviewCommentPullRequest",
            "reviewPullRequest",
            "threadPullRequest",
        ]
        .iter()
        .find_map(|key| node.get(key))
        .unwrap_or(node)
        .get("id")
        .and_then(Value::as_str);
        if expected.is_some() && expected == actual {
            Ok(())
        } else {
            Err(Error::refused(
                "GitHubSubjectScopeError",
                "The named subject did not belong to the named pull request.",
            ))
        }
    }

    // --- Detail ---

    /// Reads with the reviewer list, and again without it once GitHub refuses it.
    async fn read_requested_reviewers(
        &self,
        t: &Target,
        operation: &'static str,
        name: &str,
        mut variables: Map<String, Value>,
        wanted: u64,
    ) -> Result<Value> {
        let key = self.pull_request_key(t).await?;
        let refused = lock(&self.caches).refused_reviewers.get(&key).is_some();
        variables.insert(
            "requestedReviewers".into(),
            if refused { 0 } else { wanted }.into(),
        );
        let reserve = is_interactive();
        let answer = self
            .raw(
                &t.host,
                operation,
                name,
                Value::Object(variables.clone()),
                reserve,
            )
            .await?;
        if answer.status == 200
            && !answer.errors.is_empty()
            && answer.errors.iter().any(is_refused_reviewer)
            && answer
                .errors
                .iter()
                .all(|e| is_missing_pull_ref(e) || is_refused_reviewer(e))
            && !refused
        {
            lock(&self.caches).refused_reviewers.put(key, ());
            variables.insert("requestedReviewers".into(), 0.into());
            let answer = self
                .raw(&t.host, operation, name, Value::Object(variables), reserve)
                .await?;
            return tolerating_missing_pull_ref(&t.host, operation, answer);
        }
        tolerating_missing_pull_ref(&t.host, operation, answer)
    }

    async fn repository_key(&self, t: &Target) -> Result<String> {
        Ok(format!(
            "{}\0{}",
            self.github.scope(&t.host).await?,
            t.repository.to_ascii_lowercase()
        ))
    }

    async fn pull_request_key(&self, t: &Target) -> Result<String> {
        Ok(format!("{}\0{}", self.repository_key(t).await?, t.number))
    }

    /// The detail read: state, checks, what the viewer may do and how it can merge.
    pub async fn detail(&self, t: &Target) -> Result<Core> {
        let operation = "getPullRequestDetail";
        let checks_key = self.repository_key(t).await?;
        let refused_checks = lock(&self.caches).refused_checks.get(&checks_key).is_some();
        let answer = match self.read_core(t, !refused_checks).await {
            Err(Error::Response {
                status: 200 | 403,
                ref errors,
                ..
            }) if !refused_checks
                && errors.iter().any(is_refused_check_context)
                && errors.iter().all(|e| {
                    is_refused_check_context(e) || is_refused_reviewer(e) || is_missing_pull_ref(e)
                }) =>
            {
                let reviewers_refused = errors.iter().any(is_refused_reviewer);
                let reviewer_key = self.pull_request_key(t).await?;
                {
                    let mut caches = lock(&self.caches);
                    caches.refused_checks.put(checks_key, ());
                    if reviewers_refused {
                        caches.refused_reviewers.put(reviewer_key, ());
                    }
                }
                self.read_core(t, false).await
            }
            other => other,
        };
        let data = answer?;
        let repository = Self::repository_of(&data, &t.host, operation)?;
        let mut core =
            decode::core(&repository).ok_or_else(|| Self::not_found(&t.host, operation))?;
        let pr = Self::pull_request_of(&data, t, operation)?;
        if core.checks_truncated {
            let (contexts, truncated) = self.all_check_contexts(t, &pr).await?;
            (core.checks, core.item.checks_state) = decode::checks_of(&contexts);
            core.checks_truncated = truncated;
        }
        if t.dot_com() {
            core.merge_capabilities = self
                .merge_capabilities(t, operation, &repository, &pr)
                .await?;
        }
        Ok(core)
    }

    async fn read_core(&self, t: &Target, detailed_checks: bool) -> Result<Value> {
        let mut variables = t.variables();
        let host = t.host.to_ascii_lowercase();
        variables.insert(
            "headRef".into(),
            format!("refs/pull/{}/head", t.number).into(),
        );
        variables.insert("required".into(), t.dot_com().into());
        variables.insert("detailedChecks".into(), detailed_checks.into());
        variables.insert("mergeQueue".into(), has_merge_queue(&host).into());
        let name = if t.dot_com() {
            variables.insert("branchRules".into(), true.into());
            "PullRequestCore"
        } else {
            "PullRequestCoreEnterprise"
        };
        self.read_requested_reviewers(t, "getPullRequestDetail", name, variables, 100)
            .await
    }

    async fn all_check_contexts(&self, t: &Target, pr: &Value) -> Result<(Vec<Value>, bool)> {
        let operation = "getPullRequestDetail";
        let head = text(pr, "headRefOid").to_owned();
        let (mut contexts, mut after) = decode::check_contexts(pr);
        for _ in 1..CHECK_CONTEXT_PAGES {
            let Some(cursor) = after.clone() else {
                break;
            };
            let mut variables = t.variables();
            variables.insert("required".into(), t.dot_com().into());
            variables.insert("after".into(), cursor.clone().into());
            let data = self
                .gql(
                    &t.host,
                    operation,
                    "PullRequestCheckContexts",
                    Value::Object(variables),
                    is_interactive(),
                )
                .await?;
            let next = data.pointer("/repository/pullRequest");
            let Some(next) = next.filter(|next| text(next, "headRefOid") == head) else {
                return Err(Error::read(
                    operation,
                    "Pull request head changed while reading checks.",
                ));
            };
            let (page, following) = decode::check_contexts(next);
            if following.as_deref() == Some(&cursor) {
                return Ok((contexts, true));
            }
            contexts.extend(page);
            after = following;
        }
        Ok((contexts, after.is_some()))
    }

    /// The methods both the repository and the rules of the merge's base branch allow.
    async fn merge_capabilities(
        &self,
        t: &Target,
        operation: &'static str,
        repository: &Value,
        pr: &Value,
    ) -> Result<MergeCapabilities> {
        let base = text(pr, "baseRefName");
        let branch = pr
            .pointer("/stack/baseRefName")
            .and_then(Value::as_str)
            .unwrap_or(base);
        if branch == base {
            self.branch_merge_capabilities(
                t,
                operation,
                branch,
                Some((
                    repository.clone(),
                    pr.get("baseRef").cloned().unwrap_or_default(),
                )),
            )
            .await
        } else {
            self.branch_merge_capabilities(t, operation, branch, None)
                .await
        }
    }

    pub(crate) async fn branch_merge_capabilities(
        &self,
        t: &Target,
        operation: &'static str,
        branch: &str,
        read: Option<(Value, Value)>,
    ) -> Result<MergeCapabilities> {
        let page = |after: Option<String>| {
            let (owner, name) = t.owner_name();
            let variables = json!({
                "owner": owner,
                "name": name,
                "ref": format!("refs/heads/{branch}"),
                "after": after,
            });
            async move {
                let data = self
                    .gql(
                        &t.host,
                        operation,
                        "PullRequestBaseMergeRules",
                        variables,
                        true,
                    )
                    .await?;
                let repository = Self::repository_of(&data, &t.host, operation)?;
                let reference = repository.get("ref").cloned().unwrap_or_default();
                Ok::<_, Error>((repository, reference))
            }
        };
        let (repository, reference) = match read {
            Some(read) => read,
            None => page(None).await?,
        };
        let mut capabilities = decode::repository_merge_methods(&repository);
        if reference.pointer("/refUpdateRule/requiresLinearHistory") == Some(&Value::Bool(true)) {
            capabilities.merge = false;
        }
        let mut rules = object(&reference, "rules").cloned();
        let mut seen = HashSet::new();
        while let Some(current) = rules {
            decode::apply_merge_rules(&mut capabilities, &current);
            if current.pointer("/pageInfo/hasNextPage") != Some(&Value::Bool(true)) {
                break;
            }
            let after = current
                .pointer("/pageInfo/endCursor")
                .and_then(Value::as_str)
                .filter(|after| seen.insert((*after).to_owned()))
                .ok_or_else(|| Error::read(operation, "Invalid rules cursor."))?
                .to_owned();
            let (_, next) = page(Some(after)).await?;
            rules = Some(
                object(&next, "rules")
                    .cloned()
                    .ok_or_else(|| Self::not_found(&t.host, operation))?,
            );
        }
        Ok(capabilities)
    }

    pub async fn viewer_access(&self, t: &Target) -> Result<ViewerAccess> {
        let operation = "getViewerAccess";
        let data = self
            .gql(
                &t.host,
                operation,
                "ViewerPermissions",
                Value::Object(t.variables()),
                is_interactive(),
            )
            .await?;
        Ok(decode::viewer_access(&Self::repository_of(
            &data, &t.host, operation,
        )?))
    }

    pub async fn preview(&self, t: &Target) -> Result<Preview> {
        let operation = "getPullRequestPreview";
        let data = self
            .gql(
                &t.host,
                operation,
                "PullRequestPreview",
                Value::Object(t.variables()),
                is_interactive(),
            )
            .await?;
        let pr = Self::pull_request_of(&data, t, operation)?;
        Ok(Preview {
            project_id: String::new(),
            repository: t.repository.clone(),
            number: t.number,
            title: owned(&pr, "title"),
            url: owned(&pr, "url"),
            author: pr.get("author").and_then(decode::actor),
            state: decode::state(&pr),
            is_draft: flag(&pr, "isDraft"),
            created_at: owned(&pr, "createdAt"),
        })
    }

    // --- Batched reads ---

    /// Title, state and counts; concurrent callers share one request.
    pub async fn summary(&self, t: &Target) -> Result<Summary> {
        let operation = "getPullRequestSummary";
        if !addressable(&t.repository) {
            return Err(repository_selector_error());
        }
        let name = if t.dot_com() {
            "PullRequestSummaryWithStacks"
        } else {
            "PullRequestSummary"
        };
        let data = self
            .batched(&t.host, operation, name, t.variables())
            .await?;
        let pr = data
            .pointer("/repository/pullRequest")
            .filter(|pr| !pr.is_null());
        match pr {
            Some(pr) => Ok(decode::summary(pr)),
            None => Err(Error::NotFound {
                host: t.host.clone(),
                operation,
                github_errors: Vec::new(),
                account: None,
                repository_visible: object(&data, "repository").is_some(),
            }),
        }
    }

    /// What a watch compares to notice a change; `None` when the pull request is not there.
    pub async fn watch_fingerprint(&self, t: &Target) -> Result<Option<WatchFingerprint>> {
        if !addressable(&t.repository) {
            return Ok(None);
        }
        let mut variables = t.variables();
        variables.insert(
            "mergeQueue".into(),
            has_merge_queue(&t.host.to_ascii_lowercase()).into(),
        );
        match self
            .batched(
                &t.host,
                "getPullRequestWatchFingerprint",
                "PullRequestWatchFingerprint",
                variables,
            )
            .await
        {
            Ok(data) => Ok(data
                .pointer("/repository/pullRequest")
                .filter(|pr| !pr.is_null())
                .map(decode::watch_fingerprint)),
            Err(Error::NotFound { .. }) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Added and removed lines of many pull requests; missing ones are left out.
    pub async fn stats(
        &self,
        host: &str,
        changes: &[(String, u64)],
    ) -> Result<Vec<(String, u64, u64, u64)>> {
        let operation = "listPullRequestStats";
        if !changes
            .iter()
            .all(|(repository, _)| addressable(repository))
        {
            return Err(repository_selector_error());
        }
        let inputs: Vec<_> = changes
            .iter()
            .map(|(repository, number)| Target::new(host, repository.clone(), *number).variables())
            .collect();
        let results = self
            .github
            .query_batch(host, operation, "PullRequestStats", &inputs, BATCH_SIZE)
            .await;
        let mut stats = Vec::with_capacity(changes.len());
        for ((repository, number), result) in changes.iter().zip(results) {
            match result {
                Ok(data) => {
                    if let Some(pr) = data
                        .pointer("/repository/pullRequest")
                        .filter(|pr| !pr.is_null())
                    {
                        stats.push((
                            repository.clone(),
                            *number,
                            count(pr, "additions"),
                            count(pr, "deletions"),
                        ));
                    }
                }
                Err(Error::NotFound { .. }) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(stats)
    }

    /// The stack each row belongs to. A failure leaves rows without one.
    pub(crate) async fn stack_memberships(
        &self,
        host: &str,
        repository: &str,
        items: &mut [ListItem],
    ) {
        if !addressable(repository) {
            return;
        }
        let inputs: Vec<_> = items
            .iter()
            .map(|item| Target::new(host, repository, item.number).variables())
            .collect();
        let results = self
            .github
            .query_batch(
                host,
                "listPullRequestStackMemberships",
                "PullRequestStackMembership",
                &inputs,
                BATCH_SIZE,
            )
            .await;
        for (item, result) in items.iter_mut().zip(results) {
            match result {
                Ok(data) => {
                    let stack = data
                        .pointer("/repository/pullRequest")
                        .and_then(decode::stack_membership);
                    if stack.is_some() {
                        item.stack = stack;
                    }
                }
                Err(error) => {
                    tracing::warn!(host, error = error.tag(), "stack membership read failed");
                }
            }
        }
    }

    /// Mergeability of pull requests by node id, in one request.
    pub async fn mergeability(&self, host: &str, ids: &[String]) -> Result<Vec<Value>> {
        let answer = self
            .raw(
                host,
                "listMergeability",
                "PullRequestMergeability",
                json!({ "ids": ids }),
                is_interactive(),
            )
            .await?;
        if answer.data.is_null() && !answer.errors.is_empty() {
            return Err(answer_error(host, "listMergeability", answer));
        }
        Ok(list(&answer.data, "nodes").cloned().collect())
    }

    // --- Workflows and stacks ---

    async fn heads_of_branch(&self, t: &Target, branch: &str) -> Result<(Vec<Value>, bool)> {
        let operation = "listWorkflowRunsRequiringApproval";
        let (owner, name) = t.owner_name();
        let mut heads = Vec::new();
        let mut after: Option<String> = None;
        let mut seen = HashSet::new();
        loop {
            let data = self
                .gql(
                    &t.host,
                    operation,
                    "PullRequestHeads",
                    json!({ "owner": owner, "name": name, "head": branch, "after": after }),
                    is_interactive(),
                )
                .await?;
            let connection = data
                .pointer("/repository/pullRequests")
                .cloned()
                .unwrap_or_default();
            heads.extend(list(&connection, "nodes").cloned());
            match next_cursor(&connection) {
                None => return Ok((heads, false)),
                Some(next)
                    if heads.len() > WORKFLOW_APPROVAL_LIMIT || !seen.insert(next.clone()) =>
                {
                    return Ok((heads, true));
                }
                Some(next) => after = Some(next),
            }
        }
    }

    /// Workflow runs of this pull request's head that wait for a maintainer. `known` are runs a
    /// revalidation already read for this head.
    pub async fn runs_awaiting_approval(
        &self,
        t: &Target,
        head_sha: &str,
        head_branch: &str,
        head_owner: &str,
        cross_repository: bool,
        known: Option<&[Value]>,
    ) -> Result<Vec<WorkflowRun>> {
        let operation = "listWorkflowRunsRequiringApproval";
        let runs: Vec<WorkflowRun> = match known {
            Some(known) => known
                .iter()
                .filter(|run| {
                    (text(run, "conclusion") == "action_required"
                        || text(run, "status") == "action_required")
                        && text(run, "head_branch") == head_branch
                })
                .map(workflow_run)
                .collect(),
            None => {
                let mut runs = Vec::new();
                let mut page = 1;
                while runs.len() <= WORKFLOW_APPROVAL_LIMIT {
                    let body = self
                        .rest_json(
                            &t.host,
                            operation,
                            format!(
                                "{}/actions/runs?head_sha={}&branch={}&event=pull_request&status=action_required&per_page=100&page={page}",
                                t.rest_root(),
                                encode(head_sha),
                                encode(head_branch),
                            ),
                        )
                        .await?;
                    let read: Vec<WorkflowRun> =
                        list(&body, "workflow_runs").map(workflow_run).collect();
                    let full = read.len() >= 100;
                    runs.extend(read);
                    if !full {
                        break;
                    }
                    page += 1;
                }
                runs
            }
        };
        let refused = |reason: &str| Error::refused("GitHubWorkflowApprovalRefusedError", reason);
        if runs.len() > WORKFLOW_APPROVAL_LIMIT {
            return Err(refused(&format!(
                "GitHub returned more than {WORKFLOW_APPROVAL_LIMIT} workflow runs awaiting approval."
            )));
        }
        if !cross_repository && runs.iter().any(|run| run.pull_request_numbers.is_empty()) {
            return Err(Error::read(
                operation,
                "GitHub omitted workflow run pull-request associations.",
            ));
        }
        let candidates: Vec<WorkflowRun> = runs
            .into_iter()
            .filter(|run| {
                if run.pull_request_numbers.is_empty() {
                    cross_repository
                } else {
                    run.pull_request_numbers.contains(&t.number)
                }
            })
            .collect();
        if candidates.is_empty() {
            return Ok(candidates);
        }
        // A fork's run names no pull request, so the head must belong to this one alone.
        let (heads, truncated) = self.heads_of_branch(t, head_branch).await?;
        if truncated || heads.len() > WORKFLOW_APPROVAL_LIMIT {
            return Err(refused(&format!(
                "GitHub returned more than {WORKFLOW_APPROVAL_LIMIT} pull requests for this head branch."
            )));
        }
        let exact: Vec<&Value> = heads
            .iter()
            .filter(|head| {
                text(head, "headRefOid") == head_sha
                    && flag(head, "isCrossRepository") == cross_repository
                    && head
                        .pointer("/headRepositoryOwner/login")
                        .and_then(Value::as_str)
                        .is_some_and(|login| login.eq_ignore_ascii_case(head_owner))
            })
            .collect();
        if exact.len() != 1 || count(exact[0], "number") != t.number {
            return Err(refused(&format!(
                "The head revision matched {} pull requests instead of uniquely matching #{}.",
                exact.len(),
                t.number
            )));
        }
        Ok(candidates)
    }

    pub async fn approve_run(&self, t: &Target, run: u64) -> Result<()> {
        let path = format!("{}/actions/runs/{run}/approve", t.rest_root());
        self.github
            .rest(Rest::send(
                &t.host,
                "approveWorkflowRun",
                Method::Post,
                path,
            ))
            .await
            .map(drop)
    }

    pub async fn unfinished_runs(&self, t: &Target, head_sha: &str) -> Result<Vec<WorkflowRun>> {
        let body = self
            .revalidated(
                &t.host,
                "listUnfinishedWorkflowRuns",
                format!(
                    "{}/actions/runs?head_sha={}&per_page=100",
                    t.rest_root(),
                    encode(head_sha)
                ),
            )
            .await?;
        Ok(list(&body, "workflow_runs")
            .filter(|run| {
                matches!(
                    text(run, "status"),
                    "requested" | "queued" | "pending" | "waiting" | "in_progress"
                )
            })
            .map(workflow_run)
            .collect())
    }

    /// The stack this pull request is in; `details` adds what the listing leaves out.
    pub async fn stack(&self, t: &Target, details: bool) -> Result<Option<Stack>> {
        let operation = "getPullRequestStack";
        let root = t.rest_root();
        let read = async {
            let listed = self
                .revalidated(
                    &t.host,
                    operation,
                    format!("{root}/stacks?pull_request={}", t.number),
                )
                .await?;
            let Some(stack) = decode::stack(&listed) else {
                return Ok(None);
            };
            if !details {
                return Ok(Some(stack));
            }
            let full = self
                .rest_json(
                    &t.host,
                    operation,
                    format!("{root}/stacks/{}", stack.number),
                )
                .await?;
            Ok(decode::stack(&Value::Array(vec![full])))
        };
        match read.await {
            Err(Error::NotFound { .. }) => Ok(None),
            other => other,
        }
    }

    pub async fn artifacts(
        &self,
        t: &Target,
        page: u64,
        head_sha: Option<&str>,
    ) -> Result<Artifacts> {
        let operation = "getPullRequestArtifacts";
        let commit =
            head_sha.map_or_else(String::new, |sha| format!("&commit_oid={}", encode(sha)));
        let mut rest = Rest::get(
            &t.host,
            operation,
            format!(
                "{}/pulls/{}/artifacts?per_page=5&page={page}{commit}",
                t.rest_root(),
                t.number
            ),
        );
        rest.max_bytes = ARTIFACT_PAGE_BYTES;
        let response = self.github.rest(rest).await?;
        let rows: Vec<Value> = response.json(operation)?;
        let items = rows
            .iter()
            .map(|row| {
                let kind = owned(row, "type");
                let full = text(row, "body");
                let cut = full
                    .char_indices()
                    .nth(ARTIFACT_BODY_CHARS)
                    .map(|(at, _)| at);
                Artifact {
                    number: count(row, "number"),
                    name: owned(row, "name"),
                    author: row
                        .pointer("/updated_by_actor/login")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    commit_sha: row
                        .get("commit_oid")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    updated_at: owned(row, "updated_at"),
                    body: full[..cut.unwrap_or(full.len())].to_owned(),
                    truncated: cut.is_some(),
                    markdown: (kind == "generic" && full.len() <= 65_536).then(|| full.to_owned()),
                    html: (kind == "embedded_html" && full.len() <= ARTIFACT_HTML_BYTES)
                        .then(|| full.to_owned()),
                    kind,
                }
            })
            .collect();
        Ok(Artifacts {
            items,
            has_next_page: response.has_next_page(),
        })
    }

    // --- Conversation ---

    pub async fn conversation(
        &self,
        t: &Target,
        cursor: Option<&RemarkCursor>,
    ) -> Result<Activity> {
        let operation = "getPullRequestConversation";
        let invalid = || Error::read(operation, "Invalid conversation cursor.");
        let mut out = Activity::default();
        let mut dismissals = BTreeMap::new();
        let mut threads = Vec::new();
        let mut comments_after = cursor.and_then(|c| c.comments_after.clone());
        let mut reviews_after = cursor.and_then(|c| c.reviews_after.clone());
        let mut threads_after: Option<String> = None;
        let mut dismissals_after: Option<String> = None;
        let mut seen: [HashSet<String>; 4] = Default::default();
        for (index, start) in [(0, &comments_after), (1, &reviews_after)] {
            seen[index].extend(start.clone());
        }
        let mut remarks = Vec::new();
        for page in 0..REVIEW_THREAD_PAGES {
            let initial = page == 0 && cursor.is_none();
            let mut variables = t.variables();
            for (key, value) in [
                (
                    "withComments",
                    Value::from(initial || comments_after.is_some()),
                ),
                ("commentsAfter", json!(comments_after)),
                (
                    "withReviews",
                    Value::from(initial || reviews_after.is_some()),
                ),
                ("reviewsAfter", json!(reviews_after)),
                (
                    "withThreads",
                    Value::from(initial || threads_after.is_some()),
                ),
                ("threadsAfter", json!(threads_after)),
                (
                    "withDismissals",
                    Value::from(
                        initial
                            || (page == 0 && reviews_after.is_some())
                            || dismissals_after.is_some(),
                    ),
                ),
                ("dismissalsAfter", json!(dismissals_after)),
            ] {
                variables.insert(key.into(), value);
            }
            let answer = self
                .raw(
                    &t.host,
                    operation,
                    "PullRequestConversation",
                    Value::Object(variables),
                    is_interactive(),
                )
                .await?;
            if !answer.errors.is_empty() {
                return Err(answer_error(&t.host, operation, answer));
            }
            if initial {
                out.remarks_read_at = answer.date;
            }
            let pr = Self::pull_request_of(&answer.data, t, operation)?;
            let mut after = [None, None, None, None];
            for (index, key) in ["comments", "reviews", "reviewThreads", "reviewDismissals"]
                .iter()
                .enumerate()
            {
                let Some(connection) = object(&pr, key) else {
                    continue;
                };
                after[index] = next_cursor(connection);
                let missing = connection.pointer("/pageInfo/hasNextPage")
                    == Some(&Value::Bool(true))
                    && after[index].is_none();
                if missing
                    || after[index]
                        .as_ref()
                        .is_some_and(|next| !seen[index].insert(next.clone()))
                {
                    return Err(invalid());
                }
            }
            remarks.extend(decode::remarks(&pr));
            if let Some(connection) = object(&pr, "reviewThreads") {
                threads.extend(decode::threads(connection, None));
            }
            if let Some(connection) = object(&pr, "reviewDismissals") {
                decode::dismissals(connection, &mut dismissals);
            }
            [
                comments_after,
                reviews_after,
                threads_after,
                dismissals_after,
            ] = after;
            if comments_after.is_none()
                && reviews_after.is_none()
                && threads_after.is_none()
                && dismissals_after.is_none()
            {
                break;
            }
        }
        let top_level_truncated = comments_after.is_some() || reviews_after.is_some();
        out.comment_count =
            remarks.len() as u64 + threads.iter().filter_map(|t| t.comment_count).sum::<u64>();
        out.comments_truncated = top_level_truncated
            || threads_after.is_some()
            || threads.iter().any(|t| t.next_comments_cursor.is_some());
        out.review_threads_truncated = threads_after.is_some();
        for comment in &mut remarks {
            comment.body = decode::review_body(comment, &dismissals);
        }
        remarks.extend(decode::thread_conversation(&threads));
        remarks.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        out.comments = remarks;
        out.review_threads = threads;
        out.next_remarks = top_level_truncated.then_some(RemarkCursor {
            comments_after,
            reviews_after,
        });
        Ok(out)
    }

    /// Commits, comments and reviews, for agents and the commit list.
    pub async fn activity(&self, t: &Target) -> Result<ActivityRead> {
        let operation = "getPullRequestActivity";
        let mut out = ActivityRead::default();
        let mut commit_ids: Vec<String> = Vec::new();
        let mut comments_after: Option<String> = None;
        let mut reviews_after: Option<String> = None;
        let (mut with_comments, mut with_reviews) = (true, true);
        for page in 0..REVIEW_THREAD_PAGES {
            if page > 0 && !with_comments && !with_reviews {
                break;
            }
            let mut variables = t.variables();
            variables.insert("head".into(), (page == 0).into());
            variables.insert("withComments".into(), with_comments.into());
            variables.insert("commentsAfter".into(), json!(comments_after));
            variables.insert("withReviews".into(), with_reviews.into());
            variables.insert("reviewsAfter".into(), json!(reviews_after));
            let data = self
                .gql(
                    &t.host,
                    operation,
                    "PullRequestActivity",
                    Value::Object(variables),
                    is_interactive(),
                )
                .await?;
            let pr = Self::pull_request_of(&data, t, operation)?;
            if page == 0 {
                out.author = pr.get("author").and_then(decode::actor);
                out.commits = decode::commits(&pr);
                commit_ids = nodes(&pr, "commits")
                    .filter_map(|node| node.get("commit"))
                    .filter(|commit| {
                        commit
                            .pointer("/parents/totalCount")
                            .and_then(Value::as_u64)
                            .unwrap_or(0)
                            <= 1
                    })
                    .filter_map(|commit| trimmed(commit, "id"))
                    .collect();
            }
            out.comments.extend(decode::remarks(&pr));
            comments_after = pr.get("comments").and_then(next_cursor);
            reviews_after = pr.get("reviews").and_then(next_cursor);
            with_comments = with_comments && comments_after.is_some();
            with_reviews = with_reviews && reviews_after.is_some();
        }
        out.truncated = comments_after.is_some() || reviews_after.is_some();
        out.comments.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        let stats = self.commit_stats(t, &commit_ids).await;
        for commit in &mut out.commits {
            if let Some((additions, deletions, files)) = stats.get(&commit.oid) {
                commit.additions = Some(*additions);
                commit.deletions = Some(*deletions);
                commit.changed_files = *files;
            }
        }
        Ok(out)
    }

    /// Line counts per commit; held once complete, since a commit never changes.
    async fn commit_stats(
        &self,
        t: &Target,
        ids: &[String],
    ) -> HashMap<String, (u64, u64, Option<u64>)> {
        if ids.is_empty() {
            return HashMap::new();
        }
        let key = ids.join(",");
        if let Some(held) = lock(&self.caches).commit_stats.get(&key) {
            return held;
        }
        let Ok(data) = self
            .gql(
                &t.host,
                "getPullRequestActivity",
                "PullRequestCommitStats",
                json!({ "ids": ids }),
                is_interactive(),
            )
            .await
        else {
            return HashMap::new();
        };
        let stats: HashMap<_, _> = list(&data, "nodes")
            .filter(|commit| text(commit, "__typename") == "Commit")
            .map(|commit| {
                (
                    owned(commit, "oid"),
                    (
                        count(commit, "additions"),
                        count(commit, "deletions"),
                        commit
                            .get("changedFilesIfAvailable")
                            .and_then(Value::as_u64),
                    ),
                )
            })
            .collect();
        if stats
            .values()
            .filter(|(_, _, files)| files.is_some())
            .count()
            == ids.len()
        {
            lock(&self.caches).commit_stats.put(key, stats.clone());
        }
        stats
    }

    /// One further page of one thread's comments.
    pub async fn thread_comments(
        &self,
        t: &Target,
        thread_id: &str,
        cursor: Option<&str>,
        conversation: bool,
    ) -> Result<ThreadCommentsPage> {
        let operation = "getReviewThreadComments";
        let mut variables = t.variables();
        variables.insert("threadId".into(), thread_id.into());
        variables.insert("after".into(), json!(cursor));
        let name = if conversation {
            "ConversationThreadComments"
        } else {
            "ReviewThreadComments"
        };
        let data = self
            .gql(
                &t.host,
                operation,
                name,
                Value::Object(variables),
                is_interactive(),
            )
            .await?;
        let (belongs, page) = decode::thread_comments_page(&data);
        if belongs {
            Ok(page)
        } else {
            Err(Error::refused(
                "GitHubSubjectScopeError",
                "The named subject did not belong to the named pull request.",
            ))
        }
    }

    /// Every review thread, with reactions, avatars and who was asked to review.
    pub async fn review_threads(&self, t: &Target) -> Result<ThreadRead> {
        let operation = "listReviewThreadComments";
        let data = self
            .read_requested_reviewers(t, operation, "ReviewThreads", t.variables(), 50)
            .await?;
        let pr = Self::pull_request_of(&data, t, operation)?;
        let viewer = data.pointer("/viewer/login").and_then(Value::as_str);
        let mut out = ThreadRead {
            viewer: ViewerFields {
                can_update: pr.get("viewerCanUpdate") != Some(&Value::Bool(false)),
                did_author: flag(&pr, "viewerDidAuthor"),
            },
            ..ThreadRead::default()
        };
        let requested: Vec<&Value> = nodes(&pr, "reviewRequests")
            .filter_map(|node| object(node, "requestedReviewer"))
            .collect();
        let latest: Vec<&Value> = nodes(&pr, "latestReviews")
            .filter(|node| !flag(node, "isMinimized"))
            .filter_map(|node| node.get("author"))
            .collect();
        let remarks: Vec<&Value> = nodes(&pr, "comments")
            .chain(nodes(&pr, "reviews"))
            .collect();
        let authors = pr
            .get("author")
            .into_iter()
            .chain(remarks.iter().filter_map(|node| node.get("author")))
            .chain(requested.iter().copied())
            .chain(latest.iter().copied());
        collect_actors(authors, &mut out);
        let mut names = HashSet::new();
        for raw in requested.iter().chain(&latest) {
            let actor = decode::actor(raw).or_else(|| {
                Some(Actor {
                    login: trimmed(raw, "combinedSlug")?,
                    name: trimmed(raw, "teamName"),
                    avatar_url: trimmed(raw, "teamAvatarUrl"),
                    is_bot: None,
                })
            });
            if let Some(actor) = actor.filter(|actor| names.insert(actor.login.clone())) {
                out.reviewers.push(actor);
            }
        }
        for node in remarks {
            let Some(id) = trimmed(node, "id") else {
                continue;
            };
            if let Some(edited) = trimmed(node, "lastEditedAt") {
                out.edited_at_by_id.insert(id.clone(), edited);
            }
            let reactions = decode::reactions(node, viewer);
            if !reactions.is_empty() {
                out.reactions_by_id.insert(id, reactions);
            }
        }
        out.reactions = decode::reactions(&pr, viewer);

        let mut cursor = None;
        if let Some(connection) = object(&pr, "reviewThreads") {
            out.threads = decode::threads(connection, viewer);
            cursor = next_cursor(connection);
            collect_thread_actors(connection, &mut out);
        }
        for _ in 1..REVIEW_THREAD_PAGES {
            let Some(after) = cursor.clone() else {
                break;
            };
            let mut variables = t.variables();
            variables.insert("after".into(), after.into());
            let data = self
                .gql(
                    &t.host,
                    operation,
                    "ReviewThreadPages",
                    Value::Object(variables),
                    is_interactive(),
                )
                .await?;
            let connection = data
                .pointer("/repository/pullRequest/reviewThreads")
                .ok_or_else(|| Self::not_found(&t.host, operation))?;
            out.threads.extend(decode::threads(connection, viewer));
            cursor = next_cursor(connection);
            collect_thread_actors(connection, &mut out);
        }

        if let Some(connection) = object(&pr, "reviewDismissals") {
            decode::dismissals(connection, &mut out.dismissals);
            let mut after = next_cursor(connection);
            let mut seen = HashSet::new();
            for _ in 0..REVIEW_THREAD_PAGES {
                let Some(cursor) = after.take().filter(|cursor| seen.insert(cursor.clone())) else {
                    break;
                };
                let mut variables = t.variables();
                variables.insert("after".into(), cursor.into());
                let data = self
                    .gql(
                        &t.host,
                        operation,
                        "ReviewDismissals",
                        Value::Object(variables),
                        is_interactive(),
                    )
                    .await?;
                let page = data
                    .pointer("/repository/pullRequest/timelineItems")
                    .ok_or_else(|| Self::not_found(&t.host, operation))?;
                decode::dismissals(page, &mut out.dismissals);
                after = next_cursor(page);
            }
        }

        self.name_reactors(t, viewer, &mut out).await;
        out.comment_count = out.threads.iter().filter_map(|t| t.comment_count).sum();
        out.truncated =
            cursor.is_some() || out.threads.iter().any(|t| t.next_comments_cursor.is_some());
        out.threads_truncated = cursor.is_some();
        out.comments = decode::thread_conversation(&out.threads);
        Ok(out)
    }

    /// Names who reacted, only where someone other than the viewer did.
    async fn name_reactors(&self, t: &Target, viewer: Option<&str>, read: &mut ThreadRead) {
        let unnamed: Vec<String> = read
            .threads
            .iter()
            .flat_map(|thread| &thread.comments)
            .filter(|c| {
                c.reactions
                    .as_deref()
                    .is_some_and(decode::has_reactors_to_name)
            })
            .map(|c| c.id.clone())
            .chain(
                read.reactions_by_id
                    .iter()
                    .filter(|(_, reactions)| decode::has_reactors_to_name(reactions))
                    .map(|(id, _)| id.clone()),
            )
            .collect();
        for chunk in unnamed.chunks(100) {
            let Ok(answer) = self
                .raw(
                    &t.host,
                    "listReviewThreadComments",
                    "ReactorNames",
                    json!({ "ids": chunk }),
                    is_interactive(),
                )
                .await
            else {
                continue;
            };
            for node in list(&answer.data, "nodes") {
                let id = owned(node, "id");
                let named = decode::reactions(node, viewer);
                for comment in read.threads.iter_mut().flat_map(|t| &mut t.comments) {
                    if comment.id == id {
                        comment.reactions = Some(named.clone());
                    }
                }
                if read.reactions_by_id.contains_key(&id) {
                    read.reactions_by_id.insert(id, named);
                }
            }
        }
    }

    // --- Diffs ---

    async fn diff_files_page(
        &self,
        t: &Target,
        commit: Option<&str>,
        page: u64,
    ) -> Result<DiffSlice> {
        let operation = "getPullRequestDiff";
        let paging = format!("per_page={DIFF_FILES_PAGE_SIZE}&page={page}");
        let path = match commit {
            None => format!("{}/pulls/{}/files?{paging}", t.rest_root(), t.number),
            Some(commit) => format!("{}/commits/{commit}?{paging}", t.rest_root()),
        };
        let mut rest = Rest::get(&t.host, operation, path);
        rest.max_bytes = DIFF_MAX_BYTES;
        rest.timeout = DIFF_TIMEOUT;
        let response = self.github.rest(rest).await?;
        if response.truncated {
            return Err(Error::read(
                operation,
                format!("Page {page} of the changed files was too large to read."),
            ));
        }
        let body: Value = response.json(operation)?;
        let entries = match commit {
            None => body.as_array(),
            Some(_) => body.get("files").and_then(Value::as_array),
        };
        let files = decode::files_patch(entries.map_or(&[][..], Vec::as_slice));
        Ok(DiffSlice {
            patch: files.patch,
            truncated: files.truncated,
            next_cursor: (files.raw_count >= DIFF_FILES_PAGE_SIZE).then(|| (page + 1).to_string()),
            omitted_file_stats: files.omitted,
            withheld_files_readable: None,
        })
    }

    /// The diff, page by page once GitHub will not send it whole. `path` reads one file it left out.
    pub async fn diff(
        &self,
        t: &Target,
        commit: Option<&str>,
        cursor: Option<&str>,
        path: Option<&str>,
    ) -> Result<DiffSlice> {
        let operation = "getPullRequestDiff";
        if commit.is_some_and(|commit| !is_commit_sha(commit)) {
            return Err(commit_error());
        }
        let full = |max_bytes: usize| {
            let target = match commit {
                None => format!("{}/pulls/{}", t.rest_root(), t.number),
                Some(commit) => format!("{}/commits/{commit}", t.rest_root()),
            };
            let mut rest = Rest::get(&t.host, operation, target);
            rest.accept = "application/vnd.github.diff";
            rest.max_bytes = max_bytes;
            rest.timeout = DIFF_TIMEOUT;
            self.github.rest(rest)
        };
        if let Some(path) = path {
            let response = full(WITHHELD_FILE_DIFF_MAX_BYTES).await?;
            if response.truncated {
                return Err(Error::read(
                    operation,
                    format!("The diff for {path} is too large to load."),
                ));
            }
            let Some(section) = super::diff::file_section(&response.body, path) else {
                return Err(Error::read(
                    operation,
                    format!("GitHub's diff does not include {path}."),
                ));
            };
            return Ok(DiffSlice {
                patch: super::diff::truncate_long_lines(section, WITHHELD_FILE_MAX_LINE),
                ..DiffSlice::default()
            });
        }
        if let Some(cursor) = cursor {
            let valid = (1..=7).contains(&cursor.len())
                && cursor.bytes().all(|byte| byte.is_ascii_digit())
                && !cursor.starts_with('0');
            let Some(page) = valid.then(|| cursor.parse().ok()).flatten() else {
                return Err(Error::refused(
                    "GitHubDiffCursorError",
                    "The diff cursor was not one this pull request handed out.",
                ));
            };
            return self.diff_files_page(t, commit, page).await;
        }
        let first_page = || async {
            let mut slice = self.diff_files_page(t, commit, 1).await?;
            slice.withheld_files_readable = Some(true);
            Ok(slice)
        };
        if commit.is_some() {
            return first_page().await;
        }
        match full(DIFF_MAX_BYTES).await {
            Ok(response) if response.truncated => first_page().await,
            Ok(response) => Ok(DiffSlice {
                patch: response.body,
                ..DiffSlice::default()
            }),
            Err(error @ Error::Response { .. }) => {
                self.diff_files_page(t, None, 1).await.map_err(|_| error)
            }
            Err(error) => Err(error),
        }
    }

    /// Both sides of one file of the diff, for expanding its context.
    pub async fn file_contents(
        &self,
        t: &Target,
        commit: Option<&str>,
        change_type: &str,
        old_path: &str,
        new_path: &str,
    ) -> Result<FileContents> {
        let operation = "getPullRequestDiffFileContents";
        if commit.is_some_and(|commit| !is_commit_sha(commit)) {
            return Err(commit_error());
        }
        let root = t.rest_root();
        let path = match commit {
            None => format!("{root}/pulls/{}", t.number),
            Some(commit) => format!("{root}/commits/{commit}"),
        };
        let refs = self.rest_json(&t.host, operation, path).await?;
        let at = |pointer: &str| {
            refs.pointer(pointer)
                .and_then(Value::as_str)
                .unwrap_or_default()
        };
        let (base, head) = match commit {
            None => (at("/base/sha"), at("/head/sha")),
            Some(_) => (at("/parents/0/sha"), at("/sha")),
        };
        let root_new_file = commit.is_some() && change_type == "new" && base.is_empty();
        if (!root_new_file && !is_commit_sha(base)) || !is_commit_sha(head) {
            let message = match commit {
                None => format!(
                    "Pull request #{} reported no usable base and head revisions.",
                    t.number
                ),
                Some(commit) => {
                    format!("Commit {commit} reported no usable revisions for this file.")
                }
            };
            return Err(Error::refused(
                "GitHubDiffRevisionsUnavailableError",
                message,
            ));
        }
        // The diff compares against the merge base, which may be behind the base branch.
        let mut old_ref = base.to_owned();
        if commit.is_none() && change_type != "new" {
            let compare = self
                .rest_json(
                    &t.host,
                    operation,
                    format!("{root}/compare/{base}...{head}?per_page=1&page=2"),
                )
                .await;
            if let Some(sha) = compare
                .ok()
                .as_ref()
                .and_then(|c| c.pointer("/merge_base_commit/sha"))
                .and_then(Value::as_str)
                .filter(|sha| is_commit_sha(sha))
            {
                sha.clone_into(&mut old_ref);
            }
        }
        let read = |revision: String, file: &str| {
            let file = file.to_owned();
            let encoded: Vec<String> = file.split('/').map(encode).collect();
            let mut rest = Rest::get(
                &t.host,
                operation,
                format!(
                    "{root}/contents/{}?ref={}",
                    encoded.join("/"),
                    encode(&revision)
                ),
            );
            rest.accept = "application/vnd.github.raw+json";
            rest.max_bytes = DIFF_FILE_MAX_BYTES;
            rest.timeout = DIFF_TIMEOUT;
            async move {
                let response = self.github.rest(rest).await?;
                if response.truncated || response.invalid_utf8 || response.body.contains('\0') {
                    let reason = if response.truncated {
                        "exceeds the 1 MB expansion limit."
                    } else {
                        "is binary."
                    };
                    return Err(Error::refused(
                        "GitHubDiffFileContentsUnavailableError",
                        format!("The diff file '{file}' {reason}"),
                    ));
                }
                Ok(response.body)
            }
        };
        let old = async {
            if change_type == "new" {
                Ok(String::new())
            } else {
                read(old_ref, old_path).await
            }
        };
        let new = async {
            if change_type == "deleted" {
                Ok(String::new())
            } else {
                read(head.to_owned(), new_path).await
            }
        };
        let (old_contents, new_contents) = tokio::try_join!(old, new)?;
        Ok(FileContents {
            old_contents,
            new_contents,
        })
    }

    // --- Viewed files ---

    async fn files(
        &self,
        t: &Target,
        operation: &'static str,
        name: &str,
    ) -> Result<(Vec<Value>, bool)> {
        let mut files = Vec::new();
        let mut after: Option<String> = None;
        let mut seen = HashSet::new();
        for _ in 0..FILES_VIEWED_MAX_PAGES {
            let mut variables = t.variables();
            variables.insert("after".into(), json!(after));
            let data = self
                .gql(
                    &t.host,
                    operation,
                    name,
                    Value::Object(variables),
                    is_interactive(),
                )
                .await?;
            let connection = data
                .pointer("/repository/pullRequest/files")
                .cloned()
                .unwrap_or_default();
            files.extend(
                list(&connection, "nodes")
                    .filter(|f| !text(f, "path").is_empty())
                    .cloned(),
            );
            after = next_cursor(&connection);
            match &after {
                None => return Ok((files, false)),
                Some(next) if !seen.insert(next.clone()) => break,
                Some(_) => {}
            }
        }
        Ok((files, true))
    }

    pub async fn files_viewed(&self, t: &Target) -> Result<FilesViewed> {
        let (files, truncated) = self
            .files(t, "getPullRequestFilesViewed", "PullRequestFilesViewed")
            .await?;
        Ok(FilesViewed {
            files: files
                .iter()
                .map(|file| FileViewed {
                    path: owned(file, "path"),
                    state: decode::file_viewed_state(text(file, "viewerViewedState")),
                })
                .collect(),
            truncated,
        })
    }

    /// Path, additions and deletions of every file.
    pub async fn file_stats(&self, t: &Target) -> Result<(Vec<OmittedFile>, bool)> {
        let (files, truncated) = self
            .files(t, "getPullRequestFileStats", "PullRequestFileStats")
            .await?;
        let stats = files
            .iter()
            .map(|file| OmittedFile {
                path: owned(file, "path"),
                additions: count(file, "additions"),
                deletions: count(file, "deletions"),
            })
            .collect();
        Ok((stats, truncated))
    }

    pub async fn set_files_viewed(&self, t: &Target, files: &[FileViewedChange]) -> Result<()> {
        if files.is_empty() {
            return Ok(());
        }
        let operation = "setPullRequestFilesViewed";
        let id = self.node_id(t, operation).await?;
        let inputs: Vec<_> = files
            .iter()
            .map(|file| {
                object_of(json!({ "pullRequestId": id, "path": file.path, "viewed": file.viewed }))
            })
            .collect();
        let send = self.github.query_batch(
            &t.host,
            operation,
            "SetFileViewed",
            &inputs,
            FILES_VIEWED_PER_REQUEST,
        );
        interactive(send)
            .await
            .into_iter()
            .try_for_each(|r| r.map(drop))
    }

    // --- Writes ---

    async fn mutate(
        &self,
        t: &Target,
        operation: &'static str,
        name: &str,
        variables: Value,
    ) -> Result<Value> {
        self.gql(&t.host, operation, name, variables, is_interactive())
            .await
    }

    pub async fn comment(&self, t: &Target, body: &str) -> Result<()> {
        let operation = "commentOnPullRequest";
        let id = self.node_id(t, operation).await?;
        self.mutate(
            t,
            operation,
            "AddComment",
            json!({ "subjectId": id, "body": body }),
        )
        .await
        .map(drop)
    }

    pub async fn reply(&self, t: &Target, thread_id: &str, body: &str) -> Result<()> {
        let operation = "replyToReviewThread";
        self.require_subject(t, thread_id, operation).await?;
        self.mutate(
            t,
            operation,
            "AddReviewThreadReply",
            json!({ "threadId": thread_id, "body": body }),
        )
        .await
        .map(drop)
    }

    pub async fn set_thread_resolution(
        &self,
        t: &Target,
        thread_id: &str,
        resolved: bool,
    ) -> Result<()> {
        let operation = "setReviewThreadResolution";
        self.require_subject(t, thread_id, operation).await?;
        let name = if resolved {
            "ResolveReviewThread"
        } else {
            "UnresolveReviewThread"
        };
        self.mutate(t, operation, name, json!({ "threadId": thread_id }))
            .await
            .map(drop)
    }

    pub async fn set_reaction(
        &self,
        t: &Target,
        subject_id: Option<&str>,
        content: Reaction,
        reacted: bool,
    ) -> Result<()> {
        let operation = "setReaction";
        let subject = match subject_id {
            None => self.node_id(t, operation).await?,
            Some(subject) => {
                self.require_subject(t, subject, operation).await?;
                subject.to_owned()
            }
        };
        let name = if reacted {
            "AddReaction"
        } else {
            "RemoveReaction"
        };
        let variables =
            json!({ "subjectId": subject, "content": decode::github_reaction(content) });
        self.mutate(t, operation, name, variables).await.map(drop)
    }

    pub async fn update_pull_request(
        &self,
        t: &Target,
        title: Option<&str>,
        body: Option<&str>,
        maintainer_can_modify: Option<bool>,
    ) -> Result<()> {
        let operation = "updatePullRequest";
        let id = self.node_id(t, operation).await?;
        let mut variables = object_of(json!({ "pullRequestId": id }));
        if let Some(title) = title {
            variables.insert("title".into(), title.into());
        }
        if let Some(body) = body {
            variables.insert("body".into(), body.into());
        }
        if let Some(can_modify) = maintainer_can_modify {
            variables.insert("maintainerCanModify".into(), can_modify.into());
        }
        self.mutate(t, operation, "UpdatePullRequest", Value::Object(variables))
            .await
            .map(drop)
    }

    pub async fn update_comment(
        &self,
        t: &Target,
        comment_id: &str,
        kind: CommentKind,
        body: &str,
    ) -> Result<()> {
        let operation = "updateComment";
        self.require_subject(t, comment_id, operation).await?;
        let name = if kind == CommentKind::IssueComment {
            "UpdateIssueComment"
        } else {
            "UpdateReviewComment"
        };
        self.mutate(
            t,
            operation,
            name,
            json!({ "commentId": comment_id, "body": body }),
        )
        .await
        .map(drop)
    }

    async fn send(
        &self,
        host: &str,
        operation: &'static str,
        method: Method,
        path: String,
        body: Option<Value>,
    ) -> Result<()> {
        let mut rest = Rest::send(host, operation, method, path);
        rest.body = body;
        self.github.rest(rest).await.map(drop)
    }

    pub async fn set_reviewer_request(
        &self,
        t: &Target,
        reviewers: &[ReviewerRequest],
        requested: bool,
    ) -> Result<()> {
        let ids = |team: bool| -> Vec<&str> {
            reviewers
                .iter()
                .filter(|r| {
                    (r.kind == Some(ReviewerKind::Team)) == team && (team || r.kind.is_some())
                })
                .map(|r| r.id.as_str())
                .collect()
        };
        let body = json!({ "reviewers": ids(false), "team_reviewers": ids(true) });
        let method = if requested {
            Method::Post
        } else {
            Method::Delete
        };
        let path = format!("{}/pulls/{}/requested_reviewers", t.rest_root(), t.number);
        self.send(&t.host, "setReviewerRequest", method, path, Some(body))
            .await
    }

    pub async fn set_labels(&self, t: &Target, labels: &[String], applied: bool) -> Result<()> {
        let issue = format!("{}/issues/{}/labels", t.rest_root(), t.number);
        if applied {
            let body = json!({ "labels": labels });
            return self
                .send(&t.host, "setLabels", Method::Post, issue, Some(body))
                .await;
        }
        for label in labels {
            let path = format!("{issue}/{}", encode(label));
            self.send(&t.host, "setLabels", Method::Delete, path, None)
                .await?;
        }
        Ok(())
    }

    pub async fn submit_review(
        &self,
        t: &Target,
        verdict: Verdict,
        body: &str,
        comments: &[ReviewCommentDraft],
        expected_head_sha: Option<&str>,
    ) -> Result<()> {
        let submission = review_submission(verdict, body, comments, expected_head_sha)?;
        let path = format!("{}/pulls/{}/reviews", t.rest_root(), t.number);
        self.send(
            &t.host,
            "submitReview",
            Method::Post,
            path,
            Some(submission),
        )
        .await
    }
}

/// The body of a review; comments on one anchor are joined, since GitHub takes one per place.
pub fn review_submission(
    verdict: Verdict,
    body: &str,
    comments: &[ReviewCommentDraft],
    expected_head_sha: Option<&str>,
) -> Result<Value> {
    let place = |position: &ReviewPosition| -> Result<(u64, &'static str)> {
        let left = position.kind == "deleted"
            || (position.kind == "context" && position.side.as_deref() == Some("left"));
        let line = if left {
            position.old_line
        } else {
            position.new_line
        };
        let line =
            line.ok_or_else(|| Error::read("submitReview", "A review comment names no line."))?;
        Ok((line, if left { "LEFT" } else { "RIGHT" }))
    };
    let mut anchors: Vec<(Value, String)> = Vec::new();
    for comment in comments {
        let (line, side) = place(&comment.position)?;
        let mut anchor = object_of(json!({ "path": comment.path }));
        if let Some(start) = &comment.start_position {
            let (start_line, start_side) = place(start)?;
            if (start_line, start_side) != (line, side) {
                anchor.insert("start_line".into(), start_line.into());
                anchor.insert("start_side".into(), start_side.into());
            }
        }
        anchor.insert("line".into(), line.into());
        anchor.insert("side".into(), side.into());
        let anchor = Value::Object(anchor);
        match anchors.iter_mut().find(|(held, _)| *held == anchor) {
            Some((_, held)) => {
                held.push_str("\n\n");
                held.push_str(&comment.body);
            }
            None => anchors.push((anchor, comment.body.clone())),
        }
    }
    let comments: Vec<Value> = anchors
        .into_iter()
        .map(|(mut anchor, body)| {
            if let Some(anchor) = anchor.as_object_mut() {
                anchor.insert("body".into(), body.into());
            }
            anchor
        })
        .collect();
    let event = match verdict {
        Verdict::Comment => "COMMENT",
        Verdict::Approve => "APPROVE",
        Verdict::RequestChanges => "REQUEST_CHANGES",
    };
    let mut submission = object_of(json!({ "event": event, "body": body, "comments": comments }));
    if let Some(sha) = expected_head_sha {
        submission.insert("commit_id".into(), sha.into());
    }
    Ok(Value::Object(submission))
}

fn collect_actors<'a>(actors: impl Iterator<Item = &'a Value>, read: &mut ThreadRead) {
    for raw in actors {
        let Some(login) = trimmed(raw, "login") else {
            continue;
        };
        if let Some(avatar) = trimmed(raw, "avatarUrl") {
            read.avatars_by_login.insert(login.clone(), avatar);
        }
        if text(raw, "__typename") == "Bot" {
            read.bot_logins.insert(login);
        }
    }
}

fn collect_thread_actors(connection: &Value, read: &mut ThreadRead) {
    let authors = list(connection, "nodes")
        .flat_map(|thread| nodes(thread, "comments"))
        .filter_map(|comment| comment.get("author"));
    collect_actors(authors, read);
}

fn workflow_run(run: &Value) -> WorkflowRun {
    let id = count(run, "id");
    WorkflowRun {
        pull_request_numbers: list(run, "pull_requests")
            .map(|pr| count(pr, "number"))
            .collect(),
        id,
        name: trimmed(run, "name").unwrap_or_else(|| format!("Workflow run {id}")),
        url: trimmed(run, "html_url"),
    }
}

pub(crate) fn repository_selector_error() -> Error {
    Error::refused(
        "GitHubRepositorySelectorError",
        "A repository was named that GitHub cannot address.",
    )
}

fn commit_error() -> Error {
    Error::refused(
        "GitHubDiffCommitError",
        "The named commit was not a commit sha.",
    )
}

pub(crate) fn has_merge_queue(host: &str) -> bool {
    host == "github.com" || host.ends_with(".ghe.com")
}

fn is_missing_pull_ref(error: &GqlError) -> bool {
    error.kind.as_deref() == Some("NOT_FOUND")
        && error.path_text() == "repository.pullRequest.baseRef.compare"
}

fn is_refused_reviewer(error: &GqlError) -> bool {
    error.kind.as_deref() == Some("FORBIDDEN")
        && error.path.len() == 6
        && error
            .path_text()
            .starts_with("repository.pullRequest.reviewRequests.nodes.")
        && error.path[5] == "requestedReviewer"
}

fn is_refused_check_context(error: &GqlError) -> bool {
    let at = |index: usize, name: &str| error.path.get(index).is_some_and(|s| s == name);
    let index = |i: usize| error.path.get(i).is_some_and(Value::is_u64);
    error.kind.as_deref() == Some("FORBIDDEN")
        && matches!(
            error.message.as_str(),
            "Resource not accessible by personal access token"
                | "Resource not accessible by integration"
        )
        && (error.path.len() == 8 || (error.path.len() == 10 && at(8, "nodes") && index(9)))
        && at(0, "repository")
        && at(1, "pullRequest")
        && at(2, "commits")
        && at(3, "nodes")
        && index(4)
        && at(5, "commit")
        && at(6, "statusCheckRollup")
        && at(7, "contexts")
}

/// A pull request whose head ref is gone still reads; only its comparison is missing.
pub(crate) fn tolerating_missing_pull_ref(
    host: &str,
    operation: &'static str,
    answer: crate::api::GraphQlAnswer,
) -> Result<Value> {
    if answer.errors.is_empty()
        || (answer.status == 200 && answer.errors.iter().all(is_missing_pull_ref))
    {
        Ok(answer.data)
    } else {
        Err(answer_error(host, operation, answer))
    }
}
