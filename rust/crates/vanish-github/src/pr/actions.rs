//! Merging, closing and the other state changes of a pull request.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};
use vanish_git::Git;

use super::api::{PullApi, Target, tolerating_missing_pull_ref};
use super::decode;
use crate::api::{interactive, is_interactive};
use crate::documents::document;
use crate::error::{Error, Result};
use crate::model::*;
use crate::value::*;

/// One requested state change.
#[derive(Debug, Clone)]
pub struct ActionRequest {
    pub action: Action,
    pub merge_method: Option<MergeMethod>,
    pub update_method: Option<UpdateMethod>,
    pub expected_head_sha: Option<String>,
    pub stack_number: Option<u64>,
    pub expected_stack_heads: Vec<StackHead>,
    pub remove_agent_credits: bool,
}

impl ActionRequest {
    #[must_use]
    pub fn new(action: Action) -> Self {
        Self {
            action,
            merge_method: None,
            update_method: None,
            expected_head_sha: None,
            stack_number: None,
            expected_stack_heads: Vec::new(),
            remove_agent_credits: false,
        }
    }
}

/// The method to merge with: the requested one if allowed, else the first allowed.
pub(crate) fn merge_method(
    branch: &str,
    capabilities: &MergeCapabilities,
    requested: Option<MergeMethod>,
) -> Result<MergeMethod> {
    let allowed: Vec<MergeMethod> = [
        (MergeMethod::Merge, capabilities.merge),
        (MergeMethod::Squash, capabilities.squash),
        (MergeMethod::Rebase, capabilities.rebase),
    ]
    .into_iter()
    .filter_map(|(method, allowed)| allowed.then_some(method))
    .collect();
    let method = match requested {
        None => allowed.first().copied(),
        Some(requested) => allowed.iter().copied().find(|method| *method == requested),
    };
    method.ok_or_else(|| {
        let message = match requested.filter(|_| !allowed.is_empty()) {
            None => format!("No merge method is allowed for {branch}."),
            Some(requested) => format!(
                "The {} merge method is unavailable for {branch}. Allowed methods: {}.",
                requested.name(),
                allowed
                    .iter()
                    .map(|m| m.name())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        };
        Error::refused("GitHubMergeMethodUnavailableError", message)
    })
}

fn graphql_method(method: MergeMethod) -> String {
    method.name().to_ascii_uppercase()
}

fn refused_deletion(reason: &str) -> Error {
    Error::refused("GitHubBranchDeletionRefusedError", reason)
}

impl PullApi {
    async fn mutation(&self, t: &Target, name: &str, variables: Value) -> Result<Value> {
        self.gql(
            &t.host,
            "runPullRequestAction",
            name,
            variables,
            is_interactive(),
        )
        .await
    }

    /// Runs a mutation and answers the pull request it returned, if it did.
    async fn changed(
        &self,
        t: &Target,
        name: &str,
        variables: Value,
        pointer: &str,
    ) -> Result<Option<Summary>> {
        let data = self.mutation(t, name, variables).await?;
        Ok(data
            .pointer(pointer)
            .filter(|pr| pr.get("number").is_some())
            .map(decode::summary))
    }

    async fn delete_branch(&self, t: &Target) -> Result<()> {
        let operation = "deletePullRequestBranch";
        let data = self
            .gql(
                &t.host,
                operation,
                "PullRequestBranchToDelete",
                t.variables_value(),
                true,
            )
            .await?;
        let branch = data
            .pointer("/repository/pullRequest")
            .filter(|pr| !pr.is_null())
            .ok_or_else(|| Error::NotFound {
                host: t.host.clone(),
                operation,
                github_errors: Vec::new(),
                account: None,
                repository_visible: false,
            })?;
        if text(branch, "state") == "OPEN" {
            return Err(refused_deletion(&format!(
                "Close or merge pull request #{} before deleting its source branch.",
                t.number
            )));
        }
        let unavailable = || {
            refused_deletion(&format!(
                "GitHub did not report a complete source branch for pull request #{}.",
                t.number
            ))
        };
        let unsafe_branch = || {
            refused_deletion(
                "The source branch is a default or base branch and cannot be deleted here.",
            )
        };
        let repository_id = branch.pointer("/headRepository/id").and_then(Value::as_str);
        let head = text(branch, "headRefName");
        let head_oid = text(branch, "headRefOid");
        let (Some(repository_id), false, false) =
            (repository_id, head.is_empty(), head_oid.is_empty())
        else {
            return Err(unavailable());
        };
        if head == text(branch, "baseRefName") {
            return Err(unsafe_branch());
        }
        let reference = format!("refs/heads/{head}");
        let source = self
            .gql(
                &t.host,
                operation,
                "PullRequestSourceBranch",
                json!({ "repositoryId": repository_id, "ref": reference }),
                true,
            )
            .await?;
        let repository = source
            .get("node")
            .filter(|node| text(node, "__typename") == "Repository")
            .ok_or_else(unavailable)?;
        let Some(current) = object(repository, "ref") else {
            return Ok(());
        };
        if repository
            .pointer("/defaultBranchRef/name")
            .and_then(Value::as_str)
            .is_none_or(|default| default == head)
        {
            return Err(unsafe_branch());
        }
        if current.pointer("/target/oid").and_then(Value::as_str) != Some(head_oid) {
            return Err(refused_deletion(
                "The source branch has new commits and was not deleted.",
            ));
        }
        let input = json!({ "input": {
            "repositoryId": repository_id,
            "refUpdates": [{
                "name": reference,
                "beforeOid": head_oid,
                "afterOid": "0".repeat(40),
            }],
        }});
        self.gql(
            &t.host,
            operation,
            "DeletePullRequestBranch",
            input,
            is_interactive(),
        )
        .await
        .map(drop)
    }

    /// Re-reads the pull request and its runs before each approval, so only this head is approved.
    async fn approve_workflows(&self, t: &Target) -> Result<()> {
        let head_of = async || {
            let core = self.detail(t).await?;
            match (core.head_sha, core.head_repository_owner) {
                (Some(sha), Some(owner)) => {
                    Ok((core.is_cross_repository, sha, core.item.head_branch, owner))
                }
                _ => Err(Error::refused(
                    "GitHubWorkflowApprovalHeadUnavailableError",
                    format!(
                        "GitHub did not report a complete head revision for #{}.",
                        t.number
                    ),
                )),
            }
        };
        let (cross, sha, branch, owner) = head_of().await?;
        let runs = self
            .runs_awaiting_approval(t, &sha, &branch, &owner, cross, None)
            .await?;
        for run in runs {
            let current = head_of().await?;
            if current.0 != cross
                || current.1 != sha
                || current.2 != branch
                || !current.3.eq_ignore_ascii_case(&owner)
            {
                return Err(Error::refused(
                    "GitHubWorkflowApprovalHeadChangedError",
                    format!(
                        "The head revision of #{} changed before its workflows could be approved.",
                        t.number
                    ),
                ));
            }
            let still = self
                .runs_awaiting_approval(t, &sha, &branch, &owner, cross, None)
                .await?;
            if still.iter().any(|current| current.id == run.id) {
                self.approve_run(t, run.id).await?;
            }
        }
        Ok(())
    }

    /// Carries out an action. The summary is the state GitHub answered with, when it did.
    pub async fn run_action(
        &self,
        t: &Target,
        request: &ActionRequest,
        git: &Git,
    ) -> Result<Option<Summary>> {
        interactive(self.act(t, request, git)).await
    }

    async fn act(&self, t: &Target, request: &ActionRequest, git: &Git) -> Result<Option<Summary>> {
        let action = request.action;
        let operation = "runPullRequestAction";
        if action == Action::DeleteBranch {
            if request.stack_number.is_some() {
                return Err(refused_deletion(
                    "Branch deletion is not supported for a stack.",
                ));
            }
            self.delete_branch(t).await?;
            return Ok(None);
        }
        if let Some(stack) = request.stack_number {
            return self.act_on_stack(t, request, stack, git).await;
        }
        let simple = match action {
            Action::Ready => Some((
                "MarkPullRequestReadyForReview",
                "/markPullRequestReadyForReview/pullRequest",
            )),
            Action::Draft => Some((
                "ConvertPullRequestToDraft",
                "/convertPullRequestToDraft/pullRequest",
            )),
            Action::Close => Some(("ClosePullRequest", "/closePullRequest/pullRequest")),
            Action::Reopen => Some(("ReopenPullRequest", "/reopenPullRequest/pullRequest")),
            _ => None,
        };
        if let Some((name, pointer)) = simple {
            let id = self.node_id(t, operation).await?;
            return self
                .changed(t, name, json!({ "pullRequestId": id }), pointer)
                .await;
        }
        match action {
            Action::Revert => {
                let id = self.node_id(t, "revertPullRequest").await?;
                self.mutation(t, "RevertPullRequest", json!({ "pullRequestId": id }))
                    .await?;
                return Ok(None);
            }
            Action::ApproveWorkflows => {
                self.approve_workflows(t).await?;
                return Ok(None);
            }
            _ => {}
        }
        let mut variables = t.variables_value();
        variables["headRef"] = format!("refs/pull/{}/head", t.number).into();
        let name = if t.host.eq_ignore_ascii_case("github.com") {
            variables["branchRules"] =
                matches!(action, Action::Merge | Action::EnableAutoMerge).into();
            "PullRequestActionState"
        } else {
            "PullRequestActionStateEnterprise"
        };
        let answer = self
            .github()
            .graphql(&t.host, operation, document(name), variables, true)
            .await?;
        let data = tolerating_missing_pull_ref(&t.host, operation, answer)?;
        let missing = || Error::NotFound {
            host: t.host.clone(),
            operation,
            github_errors: Vec::new(),
            account: None,
            repository_visible: false,
        };
        let repository = object(&data, "repository").ok_or_else(missing)?;
        let state = object(repository, "pullRequest").ok_or_else(missing)?;
        let id = owned(state, "id");
        let head = owned(state, "headRefOid");
        let queue_enabled = flag(state, "isMergeQueueEnabled");
        if action == Action::DisableAutoMerge {
            return if flag(state, "isInMergeQueue") {
                self.changed(
                    t,
                    "DequeuePullRequest",
                    json!({ "pullRequestId": id }),
                    "/dequeuePullRequest/mergeQueueEntry/pullRequest",
                )
                .await
            } else {
                self.changed(
                    t,
                    "DisablePullRequestAutoMerge",
                    json!({ "pullRequestId": id }),
                    "/disablePullRequestAutoMerge/pullRequest",
                )
                .await
            };
        }
        if action == Action::UpdateBranch {
            if state
                .pointer("/baseRef/compare/behindBy")
                .and_then(Value::as_u64)
                == Some(0)
            {
                return Ok(None);
            }
            let method = if request.update_method == Some(UpdateMethod::Rebase) {
                "REBASE"
            } else {
                "MERGE"
            };
            let variables =
                json!({ "pullRequestId": id, "expectedHeadOid": head, "updateMethod": method });
            return self
                .changed(
                    t,
                    "UpdatePullRequestBranch",
                    variables,
                    "/updatePullRequestBranch/pullRequest",
                )
                .await;
        }
        let ready = decode::IMMEDIATELY_MERGEABLE.contains(&text(state, "mergeStateStatus"));
        if queue_enabled && (ready || !flag(repository, "autoMergeAllowed")) {
            let expected = request.expected_head_sha.as_deref().unwrap_or(&head);
            let variables =
                json!({ "input": { "pullRequestId": id, "expectedHeadOid": expected } });
            return self
                .changed(
                    t,
                    "EnqueuePullRequest",
                    variables,
                    "/enqueuePullRequest/mergeQueueEntry/pullRequest",
                )
                .await;
        }
        let branch = state
            .pointer("/stack/baseRefName")
            .and_then(Value::as_str)
            .unwrap_or_else(|| text(state, "baseRefName"))
            .to_owned();
        let base = text(state, "baseRefName");
        let read = (branch == base).then(|| {
            (
                repository.clone(),
                state.get("baseRef").cloned().unwrap_or_default(),
            )
        });
        let capabilities = self
            .branch_merge_capabilities(t, operation, &branch, read)
            .await?;
        // A merge queue picks the method itself.
        let requested = request.merge_method.filter(|_| !queue_enabled);
        let method = merge_method(&branch, &capabilities, requested)?;
        let mut body = None;
        let mut body_head = None;
        if !queue_enabled && request.remove_agent_credits && method != MergeMethod::Rebase {
            let mut variables = t.variables_value();
            variables["method"] = graphql_method(method).into();
            let data = self
                .gql(
                    &t.host,
                    operation,
                    "PullRequestMergeMessage",
                    variables,
                    true,
                )
                .await?;
            let message = data
                .pointer("/repository/pullRequest")
                .ok_or_else(missing)?;
            if !flag(message, "isMergeQueueEnabled") {
                let text_of = text(message, "viewerMergeBodyText");
                let cleaned = remove_agent_credits(text_of);
                if cleaned != text_of {
                    body = Some(cleaned);
                    body_head = Some(owned(message, "headRefOid"));
                }
            }
        }
        let auto = queue_enabled || (action == Action::EnableAutoMerge && !ready);
        let mut input = json!({ "pullRequestId": id, "mergeMethod": graphql_method(method) });
        if let Some(expected) = request.expected_head_sha.clone().or(body_head) {
            input["expectedHeadOid"] = expected.into();
        }
        if let Some(body) = body {
            input["commitBody"] = body.into();
        }
        let (name, pointer) = if auto {
            (
                "EnablePullRequestAutoMerge",
                "/enablePullRequestAutoMerge/pullRequest",
            )
        } else {
            ("MergePullRequest", "/mergePullRequest/pullRequest")
        };
        self.changed(t, name, json!({ "input": input }), pointer)
            .await
    }

    async fn act_on_stack(
        &self,
        t: &Target,
        request: &ActionRequest,
        stack: u64,
        git: &Git,
    ) -> Result<Option<Summary>> {
        let operation = "runPullRequestAction";
        if request.action == Action::DisableAutoMerge {
            let id = self.node_id(t, operation).await?;
            return self
                .changed(
                    t,
                    "DisableStackAutoMerge",
                    json!({ "pullRequestId": id }),
                    "/disablePullRequestAutoMerge/pullRequest",
                )
                .await;
        }
        let run = |action| {
            self.stack_action(
                t,
                action,
                stack,
                &request.expected_stack_heads,
                request.merge_method,
                git,
            )
        };
        if request.action != Action::EnableAutoMerge {
            run(request.action).await?;
            return Ok(None);
        }
        let Some(method) = run(Action::EnableAutoMerge).await? else {
            return Ok(None);
        };
        let id = self.node_id(t, operation).await?;
        let mut input = json!({
            "pullRequestId": id,
            "mergeMethod": graphql_method(method),
            "includeStack": true,
        });
        if let Some(head) = request
            .expected_stack_heads
            .iter()
            .find(|layer| layer.number == t.number)
        {
            input["expectedHeadOid"] = head.head_sha.clone().into();
        }
        let enabled = self
            .changed(
                t,
                "EnablePullRequestAutoMerge",
                json!({ "input": input }),
                "/enablePullRequestAutoMerge/pullRequest",
            )
            .await;
        match enabled {
            Err(Error::Response { ref errors, .. })
                if errors
                    .iter()
                    .any(|e| e.message.contains("already mergeable")) =>
            {
                run(Action::Merge).await?;
                Ok(None)
            }
            other => other,
        }
    }
}

const AGENT_EMAILS: [&str; 7] = [
    "noreply@anthropic.com",
    "claude@anthropic.com",
    "noreply@openai.com",
    "codex@openai.com",
    "cursoragent@cursor.com",
    "copilot@github.com",
    "noreply@github.com",
];

// The patterns are literals, so they compile; a test runs them.
static PATTERNS: LazyLock<Option<[Regex; 4]>> = LazyLock::new(|| {
    Some([
        Regex::new(r"^\d+\+copilot@users\.noreply\.github\.com$").ok()?,
        Regex::new(r"(?i)^(?:🤖\s*)?generated (?:with|by)\s+(?:claude(?: code)?|codex|cursor|github copilot|copilot|opencode|grok|antigravity)[.!]?$").ok()?,
        Regex::new(r"(?i)\[([^\[\]\r\n]+)\]\(https://(?:claude\.ai|claude\.com|www\.anthropic\.com|chatgpt\.com|openai\.com|cursor\.com|github\.com|opencode\.ai|x\.ai|antigravity\.google)(?:/[^\s)\[\]]*)?\)").ok()?,
        Regex::new(r"^ {0,3}(`{3,}|~{3,})([^\r\n]*)$").ok()?,
    ])
});

fn is_agent_author(line: &str, copilot: &Regex) -> bool {
    let Some(prefix) = line
        .get(..15)
        .filter(|prefix| prefix.eq_ignore_ascii_case("co-authored-by:"))
    else {
        return false;
    };
    let Some(start) = line.rfind('<').filter(|at| *at >= prefix.len()) else {
        return false;
    };
    let Some(email) = line[start + 1..].strip_suffix('>') else {
        return false;
    };
    let email = email.to_lowercase();
    if copilot.is_match(&email) {
        return true;
    }
    if !AGENT_EMAILS.contains(&email.as_str()) {
        return false;
    }
    let name = line[prefix.len()..start].trim().to_ascii_lowercase();
    email != "noreply@github.com" || name == "copilot" || name == "github copilot"
}

/// Drops agent co-author and "generated by" lines from a merge message.
#[must_use]
pub fn remove_agent_credits(message: &str) -> String {
    let Some([copilot, generated, links, fence_line]) = PATTERNS.as_ref() else {
        return message.to_owned();
    };
    let mut fence: Option<String> = None;
    let mut removed = false;
    let mut lines: Vec<&str> = Vec::new();
    for raw in message.split_inclusive('\n') {
        let line = raw.strip_suffix('\n').unwrap_or(raw);
        let line = line.strip_suffix('\r').unwrap_or(line);
        let keep = if line.starts_with("    ") || line.starts_with('\t') {
            true
        } else if let Some(delimiter) = fence_line.captures(line) {
            let marker = &delimiter[1];
            let remainder = &delimiter[2];
            match &fence {
                None if marker.starts_with('~') || !remainder.contains('`') => {
                    fence = Some(marker.to_owned());
                }
                Some(open)
                    if marker.starts_with(&open[..1])
                        && marker.len() >= open.len()
                        && remainder.chars().all(|c| c == ' ' || c == '\t') =>
                {
                    fence = None;
                }
                _ => {}
            }
            true
        } else if fence.is_some() {
            true
        } else {
            let text = line.trim();
            let text = text
                .strip_prefix(['-', '*'])
                .filter(|rest| rest.starts_with(char::is_whitespace))
                .map_or(text, str::trim_start);
            !is_agent_author(text, copilot) && !generated.is_match(&links.replace_all(text, "$1"))
        };
        if keep {
            lines.push(raw);
        } else {
            removed = true;
        }
    }
    if !removed {
        return message.to_owned();
    }
    while lines.len() > 1
        && lines
            .last()
            .is_some_and(|line| line.trim_matches([' ', '\t', '\r', '\n']).is_empty())
    {
        lines.pop();
    }
    let joined = lines.concat();
    let joined = joined.strip_suffix('\n').unwrap_or(&joined);
    joined.strip_suffix('\r').unwrap_or(joined).to_owned()
}
