//! The rules of cleanup that need no disk: who a worktree belongs to and whether it is due.

use std::collections::{HashMap, HashSet};

use serde::Deserialize;
use serde_json::Value;
use vanish_contracts::{ServerSettings, WorktreeKeepWhen};

use super::host::{PullRequest, Thread};

pub const DAY_MS: i64 = 86_400_000;

/// The worktree rules in force for one project.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rules {
    #[serde(rename = "worktreeKeepWhen")]
    pub keep_when: WorktreeKeepWhen,
    #[serde(rename = "worktreeAfterDays")]
    pub after_days: Option<u32>,
    #[serde(rename = "worktreeSettledAfterDays")]
    pub settled_after_days: Option<u32>,
    #[serde(rename = "worktreeOnMerge")]
    pub on_merge: bool,
    #[serde(rename = "worktreeOnDelete")]
    pub on_delete: bool,
    #[serde(rename = "worktreeUnchanged")]
    pub unchanged: bool,
}

impl Rules {
    pub fn any(&self) -> bool {
        self.after_days.is_some()
            || self.settled_after_days.is_some()
            || self.on_merge
            || self.on_delete
            || self.unchanged
    }

    fn off(keep_when: WorktreeKeepWhen) -> Self {
        Self {
            keep_when,
            after_days: None,
            settled_after_days: None,
            on_merge: false,
            on_delete: false,
            unchanged: false,
        }
    }
}

/// The settings cleanup reads, taken once so one sweep sees one policy.
#[derive(Debug, Clone, PartialEq)]
pub struct Policy {
    global: Rules,
    projects: HashMap<String, Rules>,
    pub browser_artifacts_after_days: Option<u32>,
    pub logs_after_days: Option<u32>,
    limit_recovery: (bool, bool),
}

impl Policy {
    pub fn of(settings: &ServerSettings) -> serde_json::Result<Self> {
        let value = serde_json::to_value(settings)?;
        let storage = &value["storageCleanup"];
        let default: Rules = serde_json::from_value(storage.clone())?;
        let resolve = |policy: &Value| -> serde_json::Result<Rules> {
            match policy["mode"].as_str() {
                Some("custom") => serde_json::from_value(policy["rules"].clone()),
                Some("off") => Ok(Rules::off(default.keep_when)),
                _ => Ok(default.clone()),
            }
        };
        let global = resolve(&value["worktreeCleanup"])?;
        let mut projects = HashMap::new();
        for (project, entry) in value["projectSettingsOverrides"]
            .as_object()
            .into_iter()
            .flatten()
        {
            if let Some(policy) = entry.get("worktreeCleanup") {
                projects.insert(project.clone(), resolve(policy)?);
            }
        }
        let days = |key: &str| storage[key].as_u64().and_then(|days| days.try_into().ok());
        Ok(Self {
            global,
            projects,
            browser_artifacts_after_days: days("browserArtifactsAfterDays"),
            logs_after_days: days("logsAfterDays"),
            limit_recovery: (
                value["autoResumeLimitedThreads"] == true,
                value["snoozeLimitedThreads"] == true,
            ),
        })
    }

    pub fn rules(&self, project: &str) -> &Rules {
        self.projects.get(project).unwrap_or(&self.global)
    }

    pub fn any(&self, predicate: impl Fn(&Rules) -> bool) -> bool {
        predicate(&self.global) || self.projects.values().any(predicate)
    }

    /// Whether what decides the fate of a project's worktrees is still the same.
    pub fn same_for(&self, other: &Self, project: &str) -> bool {
        self.limit_recovery == other.limit_recovery && self.rules(project) == other.rules(project)
    }
}

/// No run, no background work, no question and no turn waiting.
pub fn idle(thread: &Thread) -> bool {
    thread.at_rest
        && !thread.active_run
        && !thread.background_tasks
        && !thread.pending_request
        && !thread.queued_turn
        && !thread.held_for_limit_reset
}

/// The one thread a shared worktree belongs to: every other one must be its subagent or side
/// chat, however deep.
pub fn owner<'a>(threads: &[&'a Thread]) -> Option<&'a Thread> {
    if let [only] = threads {
        return Some(only);
    }
    let by_id: HashMap<&str, &Thread> = threads.iter().map(|t| (t.id.as_str(), *t)).collect();
    let parent = |thread: &Thread| {
        thread
            .parent
            .as_deref()
            .and_then(|parent| by_id.get(parent).copied())
    };
    let mut tops = threads.iter().filter(|thread| parent(thread).is_none());
    let (Some(owner), None) = (tops.next(), tops.next()) else {
        return None;
    };
    for thread in threads {
        let mut current = *thread;
        let mut seen = HashSet::new();
        while current.id != owner.id {
            if !seen.insert(current.id.as_str())
                || !(current.subagent || current.side_chat)
                || current.root != owner.root
            {
                return None;
            }
            current = parent(current)?;
        }
    }
    Some(owner)
}

/// The thread and, for an unsettled subagent, its idle parents up to a settled one. Empty when
/// none settled.
pub fn settlement_chain<'a>(
    thread: &'a Thread,
    by_id: &HashMap<&str, &'a Thread>,
) -> Vec<&'a Thread> {
    let mut chain = vec![thread];
    let mut current = thread;
    while current.settled_at.is_none() {
        if !current.subagent || current.kept_active || current.pinned {
            return Vec::new();
        }
        let Some(parent) = current
            .parent
            .as_deref()
            .and_then(|id| by_id.get(id).copied())
        else {
            return Vec::new();
        };
        if chain.iter().any(|member| member.id == parent.id)
            || parent.project_id != thread.project_id
            || parent.root != thread.root
            || !idle(parent)
        {
            return Vec::new();
        }
        chain.push(parent);
        current = parent;
    }
    chain
}

/// What a merged pull request must say before it vouches for a worktree. Squash and rebase
/// merges leave commits off the default branch, so then it must name this exact head.
pub fn pull_request_merged(
    pull_request: Option<&PullRequest>,
    branch: &str,
    default_branch: &str,
    head: &str,
    integrated: bool,
) -> bool {
    pull_request.is_some_and(|pr| {
        pr.merged
            && (integrated
                || ((pr.head_ref == branch || pr.checked_out)
                    && pr.base_ref == default_branch
                    && pr.head_sha.as_deref() == Some(head)))
    })
}

pub fn days(count: i64) -> String {
    if count == 1 {
        "1 day".to_owned()
    } else {
        format!("{count} days")
    }
}

pub fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}
