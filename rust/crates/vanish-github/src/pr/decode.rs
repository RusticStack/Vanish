//! GitHub's answers as the shapes clients see.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::Value;
use vanish_git::quote_git_path;

use crate::model::*;
use crate::value::*;

const UNSET_TIMESTAMP: &str = "0001-01-01T00:00:00Z";
const STILL_RUNNING: &str = "9999-12-31T23:59:59Z";

pub fn actor(raw: &Value) -> Option<Actor> {
    let login = trimmed(raw, "login")?;
    Some(Actor {
        login,
        name: trimmed(raw, "name"),
        avatar_url: trimmed(raw, "avatarUrl"),
        is_bot: (text(raw, "__typename") == "Bot").then_some(true),
    })
}

fn author_of(raw: &Value) -> Option<Actor> {
    raw.get("author").and_then(actor)
}

fn requested_team(raw: &Value) -> Option<Actor> {
    Some(Actor {
        login: trimmed(raw, "combinedSlug")?,
        name: trimmed(raw, "teamName"),
        avatar_url: trimmed(raw, "teamAvatarUrl"),
        is_bot: None,
    })
}

pub fn state(raw: &Value) -> State {
    if trimmed(raw, "mergedAt").is_some() || trimmed(raw, "merged_at").is_some() {
        return State::Merged;
    }
    match text(raw, "state").trim().to_ascii_uppercase().as_str() {
        "MERGED" => State::Merged,
        "CLOSED" => State::Closed,
        _ => State::Open,
    }
}

pub fn mergeability(value: &str) -> Mergeability {
    match value.trim().to_ascii_uppercase().as_str() {
        "MERGEABLE" => Mergeability::Mergeable,
        "CONFLICTING" => Mergeability::Conflicting,
        _ => Mergeability::Unknown,
    }
}

pub fn merge_method(value: &str) -> Option<MergeMethod> {
    match value.trim().to_ascii_uppercase().as_str() {
        "MERGE" => Some(MergeMethod::Merge),
        "SQUASH" => Some(MergeMethod::Squash),
        "REBASE" => Some(MergeMethod::Rebase),
        _ => None,
    }
}

fn summarized_decision(value: &str) -> Option<ReviewDecision> {
    match value.trim().to_ascii_uppercase().as_str() {
        "APPROVED" => Some(ReviewDecision::Approved),
        "CHANGES_REQUESTED" => Some(ReviewDecision::ChangesRequested),
        "REVIEW_REQUIRED" => Some(ReviewDecision::ReviewRequired),
        _ => None,
    }
}

/// The repository's verdict, corrected by the latest reviews where it says nothing.
fn review_decision<'a>(
    value: &str,
    reviews: impl Iterator<Item = &'a Value>,
) -> Option<ReviewDecision> {
    let summarized = summarized_decision(value);
    if matches!(
        summarized,
        Some(ReviewDecision::Approved | ReviewDecision::ChangesRequested)
    ) {
        return summarized;
    }
    let states: HashSet<String> = reviews
        .filter(|review| !flag(review, "isMinimized"))
        .map(|review| text(review, "state").trim().to_ascii_uppercase())
        .collect();
    if states.contains("CHANGES_REQUESTED") {
        return Some(ReviewDecision::ChangesRequested);
    }
    if summarized.is_none() && states.contains("APPROVED") {
        return Some(ReviewDecision::Approved);
    }
    summarized
}

fn labels(raw: &Value) -> Vec<Label> {
    nodes(raw, "labels")
        .filter_map(|label| {
            Some(Label {
                name: trimmed(label, "name")?,
                color: trimmed(label, "color"),
                description: Some(trimmed(label, "description")),
            })
        })
        .collect()
}

fn check_status(raw: &Value) -> CheckStatus {
    let status = text(raw, "status").trim().to_ascii_uppercase();
    if !status.is_empty() && status != "COMPLETED" {
        return CheckStatus::Pending;
    }
    let conclusion = raw
        .get("conclusion")
        .and_then(Value::as_str)
        .unwrap_or_else(|| text(raw, "state"));
    match conclusion.trim().to_ascii_uppercase().as_str() {
        "SUCCESS" => CheckStatus::Success,
        "ACTION_REQUIRED" => CheckStatus::ActionRequired,
        "FAILURE" | "ERROR" | "TIMED_OUT" | "STARTUP_FAILURE" => CheckStatus::Failure,
        "CANCELLED" => CheckStatus::Cancelled,
        "SKIPPED" => CheckStatus::Skipped,
        "PENDING" | "EXPECTED" => CheckStatus::Pending,
        _ => CheckStatus::Neutral,
    }
}

/// The workflow run behind a check context, if it is one.
struct RunRef {
    lineage: String,
    number: u64,
    pull_request: bool,
}

fn run_of(context: &Value) -> Option<RunRef> {
    let run = context.get("checkSuite")?.get("workflowRun")?;
    let workflow = run.get("workflow")?;
    let event = text(run, "event");
    Some(RunRef {
        lineage: format!("{} {event}", text(workflow, "id")),
        number: count(run, "runNumber"),
        pull_request: event == "pull_request" || event == "pull_request_target",
    })
}

struct Entry {
    check: Check,
    workflow: Option<String>,
    at: Option<String>,
}

fn real_timestamp(raw: &Value, key: &str) -> Option<String> {
    trimmed(raw, key).filter(|at| at != UNSET_TIMESTAMP)
}

/// Drops the cancelled runs a newer run of the same workflow replaced.
fn check_entries(contexts: &[Value]) -> Vec<Entry> {
    let mut newest: HashMap<String, u64> = HashMap::new();
    for context in contexts {
        if let Some(run) = run_of(context).filter(|run| run.pull_request) {
            let named = format!(
                "{} {}",
                run.lineage,
                trimmed(context, "name").unwrap_or_default()
            );
            for key in [run.lineage, named] {
                let entry = newest.entry(key).or_insert(run.number);
                *entry = (*entry).max(run.number);
            }
        }
    }
    contexts
        .iter()
        .filter_map(|context| {
            let name = trimmed(context, "name").or_else(|| trimmed(context, "context"))?;
            let status = check_status(context);
            let required = context.get("isRequired").and_then(Value::as_bool);
            if status == CheckStatus::Cancelled
                && let Some(run) = run_of(context)
            {
                let replaced_by = if required == Some(true) {
                    format!("{} {name}", run.lineage)
                } else {
                    run.lineage.clone()
                };
                if newest
                    .get(&replaced_by)
                    .is_some_and(|number| run.number < *number)
                {
                    return None;
                }
            }
            let workflow = context
                .get("checkSuite")
                .and_then(|suite| suite.get("workflowRun"))
                .and_then(|run| run.get("workflow"))
                .and_then(|workflow| trimmed(workflow, "name"));
            Some(Entry {
                at: if status == CheckStatus::Pending {
                    Some(STILL_RUNNING.to_owned())
                } else {
                    real_timestamp(context, "completedAt")
                        .or_else(|| real_timestamp(context, "startedAt"))
                },
                check: Check {
                    name,
                    status,
                    description: trimmed(context, "description"),
                    url: trimmed(context, "detailsUrl").or_else(|| trimmed(context, "targetUrl")),
                    required,
                    placeholder: None,
                },
                workflow,
            })
        })
        .collect()
}

/// One check per name and workflow, the newest; ported from `pullRequestChecks.ts`.
fn dedupe(entries: Vec<Entry>) -> Vec<Check> {
    let mut order: Vec<(Option<String>, String)> = Vec::new();
    let mut held: HashMap<(Option<String>, String), Entry> = HashMap::new();
    for entry in entries {
        let key = (entry.workflow.clone(), entry.check.name.clone());
        match held.get(&key) {
            None => {
                order.push(key.clone());
                held.insert(key, entry);
            }
            Some(previous) => {
                let newer = match (&entry.at, &previous.at) {
                    (Some(at), Some(before)) => at >= before,
                    (Some(_), None) => true,
                    (None, Some(_)) => false,
                    (None, None) => true,
                };
                if newer {
                    held.insert(key, entry);
                }
            }
        }
    }
    let survivors: Vec<Entry> = order.iter().filter_map(|key| held.remove(key)).collect();
    let mut by_name: HashMap<String, usize> = HashMap::new();
    for entry in &survivors {
        *by_name.entry(entry.check.name.clone()).or_default() += 1;
    }
    let mut checks: Vec<Check> = survivors
        .into_iter()
        .map(
            |Entry {
                 mut check,
                 workflow,
                 ..
             }| {
                match workflow {
                    Some(workflow) if by_name.get(&check.name).is_some_and(|count| *count > 1) => {
                        check.name = format!("{workflow} / {}", check.name);
                    }
                    _ => {}
                }
                check
            },
        )
        .collect();
    // Failures first; the sort is stable.
    checks.sort_by_key(|check| {
        !matches!(check.status, CheckStatus::Failure | CheckStatus::Cancelled)
    });
    checks
}

pub fn checks_state(statuses: impl IntoIterator<Item = CheckStatus>) -> Option<ChecksState> {
    let mut state = None;
    for status in statuses {
        match status {
            CheckStatus::Failure | CheckStatus::Cancelled => {
                return Some(ChecksState::Failing);
            }
            CheckStatus::Pending | CheckStatus::ActionRequired => {
                state = Some(ChecksState::Pending);
            }
            CheckStatus::Success => {
                state = state.or(Some(ChecksState::Passing));
            }
            CheckStatus::Skipped | CheckStatus::Neutral => {}
        }
    }
    state
}

/// The visible checks of a list of contexts and their overall state.
pub fn checks_of(contexts: &[Value]) -> (Vec<Check>, Option<ChecksState>) {
    let checks = dedupe(check_entries(contexts));
    let nameless = contexts
        .iter()
        .filter(|context| {
            trimmed(context, "name").is_none() && trimmed(context, "context").is_none()
        })
        .map(check_status);
    let state = checks_state(checks.iter().map(|check| check.status).chain(nameless));
    (checks, state)
}

/// The state of the rollups on a `commits` connection.
fn rollup_state<'a>(rollups: impl Iterator<Item = &'a Value>) -> Option<ChecksState> {
    checks_state(
        rollups
            .filter_map(|commit| commit.get("statusCheckRollup"))
            .filter(|rollup| trimmed(rollup, "state").is_some())
            .map(check_status),
    )
}

fn commit_rollups(raw: &Value) -> Option<ChecksState> {
    rollup_state(nodes(raw, "commits").filter_map(|node| node.get("commit")))
}

pub fn stack_membership(raw: &Value) -> Option<StackMembership> {
    let stack = object(raw, "stack")?;
    let entry = object(raw, "stackEntry")?;
    Some(StackMembership {
        number: count(stack, "number"),
        size: count(stack, "size"),
        base: owned(stack, "baseRefName"),
        position: count(entry, "position"),
    })
}

/// The fields every read of a pull request shares.
fn base_item(raw: &Value) -> ListItem {
    ListItem {
        number: count(raw, "number"),
        title: owned(raw, "title"),
        url: owned(raw, "url"),
        author: author_of(raw),
        head_branch: owned(raw, "headRefName"),
        base_branch: owned(raw, "baseRefName"),
        state: state(raw),
        is_draft: flag(raw, "isDraft"),
        mergeability: mergeability(text(raw, "mergeable")),
        additions: count(raw, "additions"),
        deletions: count(raw, "deletions"),
        created_at: owned(raw, "createdAt"),
        updated_at: owned(raw, "updatedAt"),
        ..ListItem::default()
    }
}

/// A row of a listing or search; `None` for a node that is not a whole pull request. The second
/// value is the repository it came from.
pub fn row(node: &Value) -> Option<(ListItem, Option<String>)> {
    if count(node, "number") == 0
        || text(node, "url").is_empty()
        || text(node, "updatedAt").is_empty()
    {
        return None;
    }
    let mut logins = Vec::new();
    let mut team = false;
    for request in nodes(node, "reviewRequests") {
        let Some(reviewer) = object(request, "requestedReviewer") else {
            continue;
        };
        if let Some(login) = trimmed(reviewer, "login") {
            logins.push(login);
        } else if trimmed(reviewer, "slug").is_some() {
            team = true;
        }
    }
    let checks_state = node.get("statusCheckRollup").map_or_else(
        || commit_rollups(node),
        |_| rollup_state(std::iter::once(node)),
    );
    let item = ListItem {
        node_id: trimmed(node, "id"),
        stack: stack_membership(node),
        review_decision: review_decision(
            text(node, "reviewDecision"),
            nodes(node, "latestReviews"),
        ),
        review_request_logins: logins,
        has_team_review_request: team,
        labels: labels(node),
        checks_state,
        ..base_item(node)
    };
    let repository = node
        .get("repository")
        .and_then(|repository| trimmed(repository, "nameWithOwner"));
    Some((item, repository))
}

/// What a mutation or a batched summary answers about one pull request.
pub fn summary(raw: &Value) -> Summary {
    Summary {
        provider: "github".to_owned(),
        number: count(raw, "number"),
        title: owned(raw, "title"),
        url: owned(raw, "url"),
        head_branch: owned(raw, "headRefName"),
        base_branch: owned(raw, "baseRefName"),
        state: state(raw),
        is_draft: flag(raw, "isDraft"),
        closed_at: Some(trimmed(raw, "closedAt")),
        merged_at: Some(trimmed(raw, "mergedAt")),
        updated_at: owned(raw, "updatedAt"),
        author: author_of(raw),
        additions: count(raw, "additions"),
        deletions: count(raw, "deletions"),
        changed_files: count(raw, "changedFiles"),
        review_decision: review_decision(text(raw, "reviewDecision"), nodes(raw, "latestReviews")),
        checks_state: commit_rollups(raw),
        mergeability: mergeability(text(raw, "mergeable")),
        stack: stack_membership(raw),
        head_sha: trimmed(raw, "headRefOid"),
        auto_merge_enabled: auto_merge(raw).0,
        auto_merge_method: auto_merge(raw).1,
        merge_queue: auto_merge(raw).2,
        ..Summary::default()
    }
}

/// Auto-merge enabled, its method and the merge queue entry, where the query asked.
pub fn auto_merge(raw: &Value) -> (Option<bool>, Option<MergeMethod>, Option<MergeQueueEntry>) {
    let queued = flag(raw, "isInMergeQueue");
    let request = raw.get("autoMergeRequest");
    let enabled = request.map(|request| !request.is_null() || queued);
    let method = request.and_then(|request| merge_method(text(request, "mergeMethod")));
    let entry = object(raw, "mergeQueueEntry")
        .filter(|_| queued)
        .map(|entry| MergeQueueEntry {
            state: text(entry, "state").to_ascii_lowercase().replace('_', "-"),
            position: count(entry, "position"),
        });
    (enabled, method, entry)
}

/// The counters a watch compares to notice a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchFingerprint {
    pub status: String,
    pub remarks: String,
}

pub fn watch_fingerprint(pr: &Value) -> WatchFingerprint {
    let newest_edit = |key: &str| {
        nodes(pr, key)
            .map(|node| text(node, "lastEditedAt"))
            .max()
            .unwrap_or_default()
            .to_owned()
    };
    let total = |key: &str| pr.get(key).map_or(0, |c| count(c, "totalCount"));
    let contexts = nodes(pr, "commits")
        .next()
        .and_then(|node| node.pointer("/commit/statusCheckRollup/contexts"));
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
    WatchFingerprint {
        status: [
            owned(pr, "state"),
            owned(pr, "mergeable"),
            owned(pr, "headRefOid"),
            states("checkRunCountsByState"),
            states("statusContextCountsByState"),
            pr.get("mergeQueueRemovals")
                .map_or(0, |removals| count(removals, "filteredCount"))
                .to_string(),
        ]
        .join(" "),
        remarks: [
            total("comments").to_string(),
            newest_edit("comments"),
            total("reviews").to_string(),
            newest_edit("reviews"),
            total("reviewThreads").to_string(),
        ]
        .join(" "),
    }
}

pub const IMMEDIATELY_MERGEABLE: [&str; 3] = ["CLEAN", "HAS_HOOKS", "UNSTABLE"];

pub fn can_write(repository: &Value) -> bool {
    match repository.get("viewerPermission") {
        Some(Value::Null) => true,
        Some(permission) => matches!(
            permission
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_ascii_uppercase()
                .as_str(),
            "ADMIN" | "MAINTAIN" | "WRITE"
        ),
        None => false,
    }
}

pub fn can_triage(repository: &Value) -> bool {
    text(repository, "viewerPermission")
        .trim()
        .eq_ignore_ascii_case("TRIAGE")
        || can_write(repository)
}

pub fn repository_merge_methods(repository: &Value) -> MergeCapabilities {
    MergeCapabilities {
        merge: flag(repository, "mergeCommitAllowed"),
        squash: flag(repository, "squashMergeAllowed"),
        rebase: flag(repository, "rebaseMergeAllowed"),
    }
}

/// Narrows the repository's methods by the rules of the base branch.
pub fn apply_merge_rules(capabilities: &mut MergeCapabilities, rules: &Value) {
    for rule in list(rules, "nodes") {
        if text(rule, "type") == "REQUIRED_LINEAR_HISTORY" {
            capabilities.merge = false;
        }
        let Some(parameters) = object(rule, "parameters") else {
            continue;
        };
        if text(parameters, "__typename") != "PullRequestParameters" {
            continue;
        }
        let Some(allowed) = parameters
            .get("allowedMergeMethods")
            .and_then(Value::as_array)
        else {
            continue;
        };
        let has = |method: &str| allowed.iter().any(|entry| entry == method);
        capabilities.merge &= has("MERGE");
        capabilities.squash &= has("SQUASH");
        capabilities.rebase &= has("REBASE");
    }
}

/// The detail read, before workflow approvals, reviewers and merge rules are added.
#[derive(Debug, Clone, Default)]
pub struct Core {
    pub item: ListItem,
    pub is_cross_repository: bool,
    pub head_repository_owner: Option<String>,
    pub head_repository: Option<String>,
    pub head_sha: Option<String>,
    pub body: String,
    pub changed_files: u64,
    pub merged_at: Option<String>,
    pub closed_at: Option<String>,
    pub checks: Vec<Check>,
    pub checks_truncated: bool,
    pub auto_merge_enabled: Option<bool>,
    pub auto_merge_method: Option<MergeMethod>,
    pub merge_queue: Option<MergeQueueEntry>,
    pub merge_queue_removal: Option<MergeQueueRemoval>,
    pub maintainer_can_modify: bool,
    pub can_edit_maintainer_edits: bool,
    pub merge_commit_sha: Option<String>,
    pub merged_by: Option<Actor>,
    pub review_request_teams: Vec<Actor>,
    pub access: ViewerAccess,
    pub merge_capabilities: MergeCapabilities,
    /// Commits the head is behind its base, when GitHub could compare.
    pub behind_by: Option<u64>,
    pub viewer_can_update_branch: bool,
}

/// The check contexts of the head commit and the cursor to the rest.
pub fn check_contexts(pr: &Value) -> (Vec<Value>, Option<String>) {
    let contexts = nodes(pr, "commits")
        .next()
        .and_then(|node| node.pointer("/commit/statusCheckRollup/contexts"));
    contexts.map_or_else(Default::default, |contexts| {
        (
            list(contexts, "nodes").cloned().collect(),
            next_cursor(contexts),
        )
    })
}

/// `repository` is the `repository` of a `PullRequestCore` answer.
pub fn core(repository: &Value) -> Option<Core> {
    let pr = object(repository, "pullRequest")?;
    let rollup = nodes(pr, "commits")
        .next()
        .and_then(|node| node.pointer("/commit/statusCheckRollup"))
        .filter(|rollup| !rollup.is_null());
    let (contexts, more) = check_contexts(pr);
    let (checks, state_of_checks) = match rollup {
        // A credential that may not read individual checks still gets the overall state.
        Some(rollup) if rollup.get("contexts").is_none() => checks_of(&[serde_json::json!({
            "context": "Overall check status",
            "state": rollup.get("state"),
            "description": "Individual checks are unavailable with the current GitHub credential.",
            "targetUrl": format!("{}/checks", text(pr, "url")),
        })]),
        _ => checks_of(&contexts),
    };
    let mut logins = Vec::new();
    let mut teams = Vec::new();
    let mut team_requested = false;
    for request in nodes(pr, "reviewRequests") {
        let Some(reviewer) = object(request, "requestedReviewer") else {
            continue;
        };
        if let Some(team) = requested_team(reviewer) {
            teams.push(team);
        }
        match trimmed(reviewer, "login") {
            Some(login) => logins.push(login),
            None => {
                team_requested |= ["slug", "name", "teamName"]
                    .iter()
                    .any(|key| trimmed(reviewer, key).is_some());
            }
        }
    }
    let head_repository = object(pr, "headRepository");
    let open = text(pr, "state") == "OPEN";
    let removal = nodes(pr, "mergeQueueRemovals")
        .last()
        .filter(|removal| removal.get("id").is_some());
    let compare = pr
        .pointer("/baseRef/compare")
        .filter(|compare| open && !compare.is_null());
    let permission = text(repository, "viewerPermission");
    let (auto_merge_enabled, auto_merge_method, merge_queue) = auto_merge(pr);
    Some(Core {
        item: ListItem {
            review_decision: review_decision(text(pr, "reviewDecision"), std::iter::empty()),
            review_request_logins: logins,
            has_team_review_request: team_requested,
            labels: labels(pr),
            checks_state: state_of_checks,
            ..base_item(pr)
        },
        is_cross_repository: flag(pr, "isCrossRepository"),
        head_repository_owner: pr
            .get("headRepositoryOwner")
            .and_then(|owner| trimmed(owner, "login")),
        head_repository: head_repository.and_then(|head| trimmed(head, "nameWithOwner")),
        head_sha: trimmed(pr, "headRefOid"),
        body: owned(pr, "body"),
        changed_files: count(pr, "changedFiles"),
        merged_at: trimmed(pr, "mergedAt"),
        closed_at: trimmed(pr, "closedAt"),
        checks,
        checks_truncated: more.is_some(),
        auto_merge_enabled,
        auto_merge_method,
        merge_queue,
        merge_queue_removal: removal.map(|removal| MergeQueueRemoval {
            id: owned(removal, "id"),
            removed_at: owned(removal, "createdAt"),
            reason: trimmed(removal, "reason"),
        }),
        maintainer_can_modify: flag(pr, "maintainerCanModify"),
        can_edit_maintainer_edits: open
            && flag(pr, "isCrossRepository")
            && flag(pr, "viewerDidAuthor")
            && pr
                .pointer("/headRepositoryOwner/__typename")
                .and_then(Value::as_str)
                == Some("User")
            && head_repository.is_some()
            && object(pr, "headRef").is_some(),
        merge_commit_sha: pr
            .get("mergeCommit")
            .and_then(|commit| trimmed(commit, "oid")),
        merged_by: pr.get("mergedBy").and_then(actor),
        review_request_teams: teams,
        access: ViewerAccess {
            can_write: can_write(repository),
            approval_advisory: permission == "READ" || permission == "TRIAGE",
            can_delete_branch: head_repository.is_some_and(can_write)
                && object(pr, "headRef").is_some(),
            can_triage: can_triage(repository),
            can_update: pr.get("viewerCanUpdate") != Some(&Value::Bool(false)),
            did_author: flag(pr, "viewerDidAuthor"),
            can_merge_now: IMMEDIATELY_MERGEABLE.contains(&text(pr, "mergeStateStatus")),
            auto_merge_allowed: flag(repository, "autoMergeAllowed"),
            can_update_branch: false,
            head_sha: trimmed(pr, "headRefOid"),
        },
        merge_capabilities: repository_merge_methods(repository),
        behind_by: compare.and_then(|compare| compare.get("behindBy")?.as_u64()),
        viewer_can_update_branch: compare.is_some() && flag(pr, "viewerCanUpdateBranch"),
    })
}

/// The `ViewerPermissions` answer's `repository`.
pub fn viewer_access(repository: &Value) -> ViewerAccess {
    let pr = object(repository, "pullRequest").unwrap_or(&Value::Null);
    ViewerAccess {
        auto_merge_allowed: flag(repository, "autoMergeAllowed"),
        can_write: can_write(repository),
        can_delete_branch: pr.get("headRepository").is_some_and(can_write),
        can_triage: can_triage(repository),
        can_update: pr.get("viewerCanUpdate") != Some(&Value::Bool(false)),
        did_author: flag(pr, "viewerDidAuthor"),
        head_sha: trimmed(pr, "headRefOid"),
        ..ViewerAccess::default()
    }
}

pub fn permissions(access: &ViewerAccess) -> ViewerPermissions {
    let mut actions = Vec::new();
    if access.can_delete_branch {
        actions.push(Action::DeleteBranch);
    }
    if access.can_write {
        actions.push(Action::Merge);
        if access.auto_merge_allowed && !access.can_merge_now {
            actions.push(Action::EnableAutoMerge);
        }
        actions.extend([
            Action::DisableAutoMerge,
            Action::Revert,
            Action::ApproveWorkflows,
        ]);
    }
    if access.can_update {
        actions.extend([Action::Ready, Action::Draft, Action::Close, Action::Reopen]);
    }
    if access.can_update_branch {
        actions.push(Action::UpdateBranch);
    }
    ViewerPermissions {
        stack_rebase: access.can_write.then_some(true),
        actions,
        comment: true,
        resolve: access.can_write || access.did_author,
        verdicts: if access.did_author {
            vec![Verdict::Comment]
        } else {
            vec![Verdict::Comment, Verdict::Approve, Verdict::RequestChanges]
        },
        approval_advisory: (access.approval_advisory && !access.did_author).then_some(true),
        request_reviewers: access.can_write,
        update_methods: access
            .can_update_branch
            .then(|| vec![UpdateMethod::Merge, UpdateMethod::Rebase]),
        labels: access.can_triage,
        maintainer_edits: None,
    }
}

const REACTIONS: [(&str, Reaction); 8] = [
    ("THUMBS_UP", Reaction::ThumbsUp),
    ("THUMBS_DOWN", Reaction::ThumbsDown),
    ("LAUGH", Reaction::Laugh),
    ("HOORAY", Reaction::Hooray),
    ("CONFUSED", Reaction::Confused),
    ("HEART", Reaction::Heart),
    ("ROCKET", Reaction::Rocket),
    ("EYES", Reaction::Eyes),
];

#[must_use]
pub fn github_reaction(content: Reaction) -> &'static str {
    REACTIONS
        .iter()
        .find(|(_, reaction)| *reaction == content)
        .map_or("EYES", |(name, _)| name)
}

pub fn reactions(node: &Value, viewer: Option<&str>) -> Vec<ReactionGroup> {
    list(node, "reactionGroups")
        .filter_map(|group| {
            let name = text(group, "content").trim().to_ascii_uppercase();
            let content = REACTIONS.iter().find(|(key, _)| *key == name)?.1;
            let logins: Vec<String> = nodes(group, "named")
                .filter_map(|node| trimmed(node, "login"))
                .collect();
            let total = group.get("reactors").map_or(0, |r| count(r, "totalCount"));
            let total = total.max(logins.len() as u64);
            (total > 0).then(|| ReactionGroup {
                content: Some(content),
                count: total,
                actors: logins
                    .into_iter()
                    .filter(|login| viewer.is_none_or(|v| !login.eq_ignore_ascii_case(v)))
                    .collect(),
                viewer_has_reacted: flag(group, "viewerHasReacted"),
            })
        })
        .collect()
}

/// Whether someone other than the viewer reacted and is not named yet.
pub fn has_reactors_to_name(reactions: &[ReactionGroup]) -> bool {
    reactions
        .iter()
        .any(|group| group.count > u64::from(group.viewer_has_reacted))
}

fn remark(node: &Value, kind: CommentKind, created_at: String) -> Comment {
    Comment {
        id: owned(node, "id"),
        kind,
        author: author_of(node),
        body: owned(node, "body"),
        created_at,
        edited_at: node
            .get("lastEditedAt")
            .and_then(Value::as_str)
            .map(str::to_owned),
        url: trimmed(node, "url"),
        ..Comment::default()
    }
}

/// Issue comments and reviews of a `pullRequest` node, oldest first.
pub fn remarks(pr: &Value) -> Vec<Comment> {
    let mut out: Vec<Comment> = nodes(pr, "comments")
        .filter(|node| !flag(node, "isMinimized"))
        .map(|node| remark(node, CommentKind::IssueComment, owned(node, "createdAt")))
        .collect();
    out.extend(nodes(pr, "reviews").filter_map(|review| {
        let submitted = trimmed(review, "submittedAt")?;
        let state = trimmed(review, "state");
        let verdict = state.as_deref().is_some_and(|state| {
            ["APPROVED", "CHANGES_REQUESTED", "DISMISSED"]
                .iter()
                .any(|v| state.eq_ignore_ascii_case(v))
        });
        if flag(review, "isMinimized") || (text(review, "body").trim().is_empty() && !verdict) {
            return None;
        }
        Some(Comment {
            review_state: state,
            ..remark(review, CommentKind::Review, submitted)
        })
    }));
    out.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    out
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

/// A dismissed review with no words of its own shows why it was dismissed.
pub fn review_body(comment: &Comment, dismissals: &BTreeMap<String, String>) -> String {
    let dismissed = comment.kind == CommentKind::Review
        && comment
            .review_state
            .as_deref()
            .is_some_and(|state| state.eq_ignore_ascii_case("DISMISSED"))
        && without_html_comments(&comment.body).trim().is_empty();
    dismissed
        .then(|| dismissals.get(&comment.id).cloned())
        .flatten()
        .unwrap_or_else(|| comment.body.clone())
}

pub fn dismissals(connection: &Value, into: &mut BTreeMap<String, String>) {
    for node in list(connection, "nodes") {
        let review = node.get("review").and_then(|review| trimmed(review, "id"));
        if let Some((review, message)) = review.zip(trimmed(node, "dismissalMessage")) {
            into.insert(review, message);
        }
    }
}

fn thread_comment(node: &Value, viewer: Option<&str>) -> ThreadComment {
    ThreadComment {
        id: owned(node, "id"),
        author: author_of(node),
        body: owned(node, "body"),
        created_at: owned(node, "createdAt"),
        edited_at: node
            .get("lastEditedAt")
            .and_then(Value::as_str)
            .map(str::to_owned),
        url: trimmed(node, "url"),
        review_url: node
            .get("pullRequestReview")
            .and_then(|review| trimmed(review, "url")),
        reactions: node.get("reactionGroups").map(|_| reactions(node, viewer)),
    }
}

/// A page of `reviewThreads`; `comment_count` and `next_comments_cursor` are set on each.
pub fn threads(connection: &Value, viewer: Option<&str>) -> Vec<ReviewThread> {
    list(connection, "nodes")
        .filter_map(|thread| {
            let path = Some(owned(thread, "path")).filter(|path| !path.is_empty())?;
            let id = trimmed(thread, "id")?;
            let loaded: Vec<&Value> = nodes(thread, "comments").collect();
            let comments: Vec<ThreadComment> = loaded
                .iter()
                .filter(|comment| !flag(comment, "isMinimized"))
                .map(|comment| thread_comment(comment, viewer))
                .collect();
            if comments.is_empty() {
                return None;
            }
            let connection = thread.get("comments")?;
            let hidden = (loaded.len() - comments.len()) as u64;
            Some(ReviewThread {
                id,
                path,
                line: thread
                    .get("line")
                    .and_then(Value::as_u64)
                    .filter(|line| *line > 0),
                side: if text(thread, "diffSide").eq_ignore_ascii_case("LEFT") {
                    "left".to_owned()
                } else {
                    "right".to_owned()
                },
                is_resolved: flag(thread, "isResolved"),
                is_outdated: flag(thread, "isOutdated"),
                comment_count: Some(count(connection, "totalCount").saturating_sub(hidden)),
                next_comments_cursor: next_cursor(connection),
                comments,
            })
        })
        .collect()
}

/// The thread comments as entries of the conversation.
pub fn thread_conversation(threads: &[ReviewThread]) -> Vec<Comment> {
    threads
        .iter()
        .flat_map(|thread| {
            thread.comments.iter().map(|comment| Comment {
                id: comment.id.clone(),
                kind: CommentKind::ReviewComment,
                author: comment.author.clone(),
                body: comment.body.clone(),
                created_at: comment.created_at.clone(),
                edited_at: comment.edited_at.clone(),
                url: comment.url.clone(),
                path: Some(thread.path.clone()),
                review_state: None,
                reactions: Some(comment.reactions.clone().unwrap_or_default()),
            })
        })
        .collect()
}

pub fn thread_comments_page(data: &Value) -> (bool, ThreadCommentsPage) {
    let viewer = data
        .get("viewer")
        .and_then(|viewer| trimmed(viewer, "login"));
    let thread = object(data, "node")
        .filter(|node| text(node, "__typename") == "PullRequestReviewThread")
        .unwrap_or(&Value::Null);
    let asked = data.pointer("/repository/pullRequest/id");
    let belongs = asked.is_some() && asked == thread.pointer("/pullRequest/id");
    let loaded: Vec<&Value> = nodes(thread, "comments").collect();
    let comments: Vec<ThreadComment> = loaded
        .iter()
        .filter(|comment| !flag(comment, "isMinimized"))
        .map(|comment| thread_comment(comment, viewer.as_deref()))
        .collect();
    let page = ThreadCommentsPage {
        hidden_count: loaded.len() - comments.len(),
        next_cursor: thread.get("comments").and_then(next_cursor),
        comments,
    };
    (belongs, page)
}

pub fn commits(pr: &Value) -> Vec<Commit> {
    nodes(pr, "commits")
        .filter_map(|node| node.get("commit"))
        .map(|commit| Commit {
            oid: owned(commit, "oid"),
            message_headline: owned(commit, "messageHeadline"),
            committed_date: owned(commit, "committedDate"),
            authors: nodes(commit, "authors")
                .filter_map(|author| {
                    let login = author
                        .get("user")
                        .and_then(|user| trimmed(user, "login"))
                        .or_else(|| trimmed(author, "name"))?;
                    Some(Actor {
                        login,
                        name: trimmed(author, "name"),
                        avatar_url: trimmed(author, "avatarUrl"),
                        is_bot: None,
                    })
                })
                .collect(),
            ..Commit::default()
        })
        .collect()
}

pub fn file_viewed_state(raw: &str) -> ViewedState {
    match raw.trim().to_ascii_uppercase().as_str() {
        "VIEWED" => ViewedState::Viewed,
        "DISMISSED" => ViewedState::Dismissed,
        _ => ViewedState::Unviewed,
    }
}

pub struct FilesPatch {
    pub patch: String,
    pub truncated: bool,
    pub raw_count: usize,
    pub omitted: Vec<OmittedFile>,
}

/// A unified diff built from the REST file list, for when the whole diff is refused or too long.
pub fn files_patch(entries: &[Value]) -> FilesPatch {
    let mut patch = String::new();
    let mut omitted = Vec::new();
    for entry in entries {
        let filename = text(entry, "filename");
        if filename.is_empty() {
            continue;
        }
        let hunks = text(entry, "patch");
        let status = text(entry, "status").trim().to_ascii_lowercase();
        let changed = count(entry, "additions") + count(entry, "deletions");
        if hunks.is_empty() && (changed > 0 || status == "modified") {
            omitted.push(OmittedFile {
                path: filename.to_owned(),
                additions: count(entry, "additions"),
                deletions: count(entry, "deletions"),
            });
        }
        let old = if status == "renamed" {
            trimmed(entry, "previous_filename").unwrap_or_else(|| filename.to_owned())
        } else {
            filename.to_owned()
        };
        let a = quote_git_path(&format!("a/{old}"));
        let b = quote_git_path(&format!("b/{filename}"));
        let mut header = vec![format!("diff --git {a} {b}")];
        if status == "added" {
            header.push("new file mode 100644".to_owned());
        }
        if status == "removed" {
            header.push("deleted file mode 100644".to_owned());
        }
        if status == "renamed" {
            let similarity = if !hunks.is_empty() || changed > 0 {
                0
            } else {
                100
            };
            header.push(format!("similarity index {similarity}%"));
            header.push(format!("rename from {}", quote_git_path(&old)));
            header.push(format!("rename to {}", quote_git_path(filename)));
        }
        header.push(format!(
            "--- {}",
            if status == "added" { "/dev/null" } else { &a }
        ));
        header.push(format!(
            "+++ {}",
            if status == "removed" { "/dev/null" } else { &b }
        ));
        patch.push_str(&header.join("\n"));
        patch.push('\n');
        if !hunks.is_empty() {
            patch.push_str(hunks);
            if !hunks.ends_with('\n') {
                patch.push('\n');
            }
        }
    }
    FilesPatch {
        patch,
        truncated: !omitted.is_empty(),
        raw_count: entries.len(),
        omitted,
    }
}

/// The first stack of a REST stack listing.
pub fn stack(stacks: &Value) -> Option<Stack> {
    let stack = stacks.as_array()?.first()?;
    let number = count(stack, "number");
    let id = match stack.get("id") {
        Some(Value::String(id)) => id.clone(),
        Some(Value::Number(id)) => id.to_string(),
        _ => trimmed(stack, "node_id").unwrap_or_else(|| number.to_string()),
    };
    let base = match stack.get("base") {
        Some(Value::String(base)) => base.clone(),
        Some(base) => owned(base, "ref"),
        None => return None,
    };
    Some(Stack {
        id,
        number,
        url: trimmed(stack, "html_url").unwrap_or_else(|| owned(stack, "url")),
        base,
        layers: list(stack, "pull_requests")
            .map(|layer| {
                let head = layer.get("head").unwrap_or(&Value::Null);
                StackLayer {
                    title: layer
                        .get("title")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    is_draft: layer.get("draft").and_then(Value::as_bool),
                    head_sha: head.get("sha").and_then(Value::as_str).map(str::to_owned),
                    number: count(layer, "number"),
                    head_branch: owned(head, "ref"),
                    state: state(layer),
                }
            })
            .collect(),
    })
}
