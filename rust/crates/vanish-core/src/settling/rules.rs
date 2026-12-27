//! When a chat may settle by itself. Pure: everything it needs is given.

use vanish_contracts::{
    DateTimeUtc, OrchestrationV2AppThread, OrchestrationV2AppThreadSettledOverride as Settled,
    OrchestrationV2PendingRuntimeRequestSummaryKind as RequestKind,
    OrchestrationV2ShellThreadStatus as Status, OrchestrationV2ThreadShell, ProjectId,
    PullRequestState, RunId, ServerSettings, ThreadPullRequestLink, ThreadPullRequestLinkSource,
    ThreadPullRequestSnapshot,
};

use crate::decide::background::{holds_completion_tasks, task_id};
use crate::decide::pull_requests::{legacy_link, links_of};
use crate::decide::thread_state::is_delegated_app_thread;
use crate::pulls::chains::{chains, key_of};

const DAY: f64 = 24.0 * 60.0 * 60_000.0;
/// A message this new may be about to start a run. The bound holds in both directions, so a
/// clock that is off does not block a chat for long.
const QUEUED_TURN_START_GRACE: i64 = 2 * 60_000;

/// The user's settings for the chats of one project.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Rules {
    pub after_days: Option<f64>,
    pub on_merge: bool,
    pub keep_pull_requests: bool,
}

impl Rules {
    pub(super) fn of(settings: &ServerSettings, project: &ProjectId) -> Self {
        let own = settings.project_settings_overrides.get(project);
        Self {
            after_days: own
                .and_then(|own| own.sidebar_auto_settle_after_days)
                .unwrap_or(settings.sidebar_auto_settle_after_days),
            on_merge: own
                .and_then(|own| own.sidebar_auto_settle_on_merge)
                .unwrap_or(settings.sidebar_auto_settle_on_merge),
            keep_pull_requests: own
                .and_then(|own| own.sidebar_auto_settle_keep_pull_requests)
                .unwrap_or(settings.sidebar_auto_settle_keep_pull_requests),
        }
    }
}

/// A chat that is neither settled nor archived. Times are in milliseconds.
pub(super) struct Facts<'a> {
    pub thread: &'a OrchestrationV2AppThread,
    pub shell: &'a OrchestrationV2ThreadShell,
    /// The last message by which the user, or an agent for them, went on with the chat.
    pub resumed_at: Option<i64>,
    /// The pull request of the branch, unless another chat has it as a link of its own.
    pub branch: Option<&'a ThreadPullRequestSnapshot>,
    /// The run whose end is the reason to look.
    pub just_ended: Option<&'a RunId>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Verdict {
    Settle {
        /// The time to settle it at; the time of the decision without one.
        at: Option<i64>,
        /// Because of the pull request of its branch, which it does not link.
        by_branch: bool,
    },
    /// Nothing before this time, unless something happens to the chat.
    Later(i64),
    /// Nothing until something happens to the chat.
    Wait,
}

fn millis(at: Option<DateTimeUtc>) -> Option<i64> {
    at.map(DateTimeUtc::epoch_millis)
}

fn parsed(at: &str) -> Option<i64> {
    DateTimeUtc::parse(at).map(DateTimeUtc::epoch_millis)
}

/// When a pull request was merged or closed.
fn ended_at(snapshot: Option<&ThreadPullRequestSnapshot>) -> Option<i64> {
    let snapshot = snapshot?;
    let at = match snapshot.state {
        PullRequestState::Merged => &snapshot.merged_at,
        _ => &snapshot.closed_at,
    };
    parsed(at.as_ref()?.as_deref()?)
}

pub(super) fn is_open(snapshot: &ThreadPullRequestSnapshot) -> bool {
    snapshot.state == PullRequestState::Open
}

/// Whether the snooze still holds: a new question or a new failure ends it early.
fn is_snoozed(facts: &Facts<'_>, now: i64) -> bool {
    let shell = facts.shell;
    if millis(facts.thread.snoozed_until.flatten()).is_none_or(|until| until <= now) {
        return false;
    }
    let snoozed_at = millis(facts.thread.snoozed_at.flatten());
    if let Some(request) = &shell.pending_runtime_request
        && (request.kind != RequestKind::UserInput
            || snoozed_at.is_none_or(|at| request.created_at.epoch_millis() > at))
    {
        return false;
    }
    let completed_at = millis(shell.latest_run_completed_at.flatten());
    let failed = shell.status == Status::Failed
        && snoozed_at.is_none_or(|at| completed_at.is_some_and(|ended| ended > at));
    !failed
}

/// The time a message that may be about to start a run stops counting.
fn queued_turn_until(shell: &OrchestrationV2ThreadShell, now: i64) -> Option<i64> {
    let sent_at = millis(shell.latest_user_message_at)?;
    if shell.status == Status::Failed || (now - sent_at).abs() > QUEUED_TURN_START_GRACE {
        return None;
    }
    let answered = shell.latest_run_id.is_some()
        && [
            shell.latest_run_requested_at,
            shell.latest_run_started_at,
            shell.latest_run_completed_at,
        ]
        .into_iter()
        .any(|at| millis(at.flatten()).is_some_and(|at| at >= sent_at));
    (!answered).then_some(sent_at + QUEUED_TURN_START_GRACE + 1)
}

fn active_at(facts: &Facts<'_>) -> i64 {
    let shell = facts.shell;
    [
        shell.latest_user_message_at,
        shell.latest_run_requested_at.flatten(),
        shell.latest_run_started_at.flatten(),
        shell.latest_run_completed_at.flatten(),
    ]
    .into_iter()
    .filter_map(millis)
    .max()
    .unwrap_or_else(|| facts.thread.created_at.epoch_millis())
}

/// The links whose end the chat waits for. One added after its end only records it.
fn awaited(links: &[ThreadPullRequestLink]) -> Vec<&ThreadPullRequestLink> {
    links
        .iter()
        .filter(|link| link.source != ThreadPullRequestLinkSource::StackDismissed)
        .filter(|link| {
            link.snapshot.as_ref().is_none_or(is_open)
                || parsed(&link.linked_at).is_none_or(|linked_at| {
                    ended_at(link.snapshot.as_ref()).is_some_and(|ended| ended >= linked_at)
                })
        })
        .collect()
}

/// Agents also link pull requests they handle from another checkout, so only those the chat is
/// about count.
fn owns(thread: &OrchestrationV2AppThread, link: &ThreadPullRequestLink) -> bool {
    use ThreadPullRequestLinkSource::{Created, Manual};
    matches!(link.source, Created | Manual)
        || link.review_target == Some(true)
        || thread
            .branch_pull_request
            .as_ref()
            .and_then(Option::as_ref)
            .is_some_and(|branch| key_of(&legacy_link(branch)) == key_of(link))
}

/// The pull request that ended last among the chat's own and those stacked with them.
fn last_owned<'a>(
    thread: &OrchestrationV2AppThread,
    links: &[&'a ThreadPullRequestLink],
) -> Option<&'a ThreadPullRequestSnapshot> {
    let is_own = |link: &ThreadPullRequestLink| owns(thread, link);
    let candidates: Vec<&ThreadPullRequestLink> = if links.iter().all(|link| is_own(link)) {
        links.to_vec()
    } else {
        chains(links)
            .into_iter()
            .filter(|chain| chain.layers.iter().any(|(link, _)| is_own(link)))
            .flat_map(|chain| chain.layers.into_iter().map(|(link, _)| link))
            .collect()
    };
    let ended = |link: &ThreadPullRequestLink| ended_at(link.snapshot.as_ref());
    // Of equals the first.
    let last = candidates.into_iter().reduce(|last, link| {
        if ended(link) > ended(last) {
            link
        } else {
            last
        }
    });
    last.and_then(|link| link.snapshot.as_ref())
}

/// Whether the user did nothing in the chat since its pull request ended, and has nothing to look
/// at: a last turn that failed is not done with the merge.
fn settles(facts: &Facts<'_>, pull: &ThreadPullRequestSnapshot, on_merge: bool) -> bool {
    let counts = match pull.state {
        PullRequestState::Closed => true,
        PullRequestState::Merged => on_merge,
        _ => false,
    };
    let Some(ended) = ended_at(Some(pull)).filter(|_| counts) else {
        return false;
    };
    if facts.shell.status == Status::Failed {
        return false;
    }
    // The chat came back to tell the user of this end.
    let news = facts.thread.snooze_news.as_ref().and_then(Option::as_ref);
    if news.is_some_and(|news| news.at.epoch_millis() >= ended) {
        return false;
    }
    let kept_active = facts.thread.settled_override == Some(Settled::Active);
    let snoozed_at = facts.thread.snoozed_at.flatten().filter(|_| kept_active);
    ended >= facts.thread.created_at.epoch_millis()
        && facts.resumed_at.is_none_or(|at| ended >= at)
        && millis(snoozed_at).is_none_or(|at| ended >= at)
}

/// Whether the agent stopped at something it was not allowed to do, and the user has not looked.
/// Nobody looks at a delegate: its report goes to the agent that asked.
fn is_blocked(facts: &Facts<'_>) -> bool {
    let ended = millis(facts.shell.latest_run_completed_at.flatten());
    facts.shell.latest_run_permission_denied.is_some()
        && !is_delegated_app_thread(facts.thread)
        && millis(facts.thread.last_visited_at) < ended
}

/// Whether something about the chat itself keeps it open.
fn is_held(facts: &Facts<'_>, now: i64) -> bool {
    let (thread, shell) = (facts.thread, facts.shell);
    let tasks = &shell.pending_background_tasks;
    let kept_active = thread.settled_override == Some(Settled::Active)
        && (thread.snoozed_at.flatten().is_none() || !is_snoozed(facts, now));
    kept_active
        || thread.pinned_at.flatten().is_some()
        || thread.auto_settle_disabled_at.flatten().is_some()
        || shell.pending_runtime_request.is_some()
        || is_blocked(facts)
        || shell.activity_run_status.flatten().is_some()
        || holds_completion_tasks(tasks)
        // Settling ends a watch, which would drop a reviewer's later comments without a word.
        || tasks
            .iter()
            .any(|task| task_id(task).starts_with("pull-request-watch:"))
}

pub(super) fn verdict(facts: &Facts<'_>, rules: Rules, now: i64) -> Verdict {
    if is_held(facts, now) {
        return Verdict::Wait;
    }
    if let Some(until) = queued_turn_until(facts.shell, now) {
        return Verdict::Later(until);
    }
    let thread = facts.thread;
    let snoozed_until = millis(thread.snoozed_until.flatten());
    let is_snoozed = is_snoozed(facts, now);
    // A delegate is done with its task, whatever the settings say. So is a chat whose run only
    // looked and said nothing.
    let was_quiet = facts.shell.latest_run_quiet == Some(true)
        && facts.just_ended.is_some()
        && facts.shell.latest_run_id.as_ref() == facts.just_ended;
    if is_delegated_app_thread(thread) || was_quiet {
        if !is_snoozed {
            return Verdict::Settle {
                at: None,
                by_branch: false,
            };
        }
        if !was_quiet {
            return snoozed_until.map_or(Verdict::Wait, Verdict::Later);
        }
    }
    let links = links_of(thread);
    let is_visible =
        |link: &&ThreadPullRequestLink| link.source != ThreadPullRequestLinkSource::StackDismissed;
    // The pull request of the branch counts only for a chat without one of its own.
    let branch = facts.branch.filter(|_| {
        links.iter().filter(is_visible).all(|link| {
            link.snapshot.as_ref().is_some_and(|known| !is_open(known)) && !owns(thread, link)
        })
    });
    let awaited = awaited(&links);
    let is_unfinished = awaited
        .iter()
        .any(|link| link.snapshot.as_ref().is_none_or(is_open));
    let own = last_owned(thread, &awaited);
    let pull = own.or(branch).filter(|_| !is_unfinished);
    let active_at = active_at(facts);
    if pull.is_some_and(|pull| settles(facts, pull, rules.on_merge)) {
        return Verdict::Settle {
            at: Some(active_at),
            by_branch: own.is_none(),
        };
    }
    if is_snoozed {
        return snoozed_until.map_or(Verdict::Wait, Verdict::Later);
    }
    let has_pull_request = !awaited.is_empty()
        || thread.linked_pull_request.clone().flatten().is_some()
        || thread.branch_pull_request.clone().flatten().is_some();
    let Some(days) = rules
        .after_days
        .filter(|_| !(rules.keep_pull_requests && has_pull_request))
    else {
        return Verdict::Wait;
    };
    let rested_since = [
        Some(active_at),
        millis(thread.last_snooze_wake_at.flatten()),
        snoozed_until.filter(|until| *until <= now),
    ]
    .into_iter()
    .flatten()
    .max()
    .unwrap_or(active_at);
    // Days can be broken numbers; a time beyond the end of the calendar never comes.
    #[allow(
        clippy::cast_possible_truncation,
        reason = "a float cast to an integer saturates"
    )]
    let due = rested_since.saturating_add((days * DAY) as i64);
    if due < now {
        Verdict::Settle {
            at: Some(rested_since),
            by_branch: false,
        }
    } else {
        Verdict::Later(due.saturating_add(1))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use serde_json::{Value, json};

    use super::*;
    use crate::testing::decode;

    const HOUR: i64 = 60 * 60_000;
    const DAYS: i64 = 24 * HOUR;

    fn now() -> i64 {
        parsed("2026-06-10T12:00:00.000Z").unwrap()
    }

    fn at(offset: i64) -> Value {
        json!(
            DateTimeUtc::from_epoch_millis(now() + offset)
                .unwrap()
                .to_string()
        )
    }

    fn shell(fields: Value) -> Value {
        let mut shell = json!({
            "id": "thread-1", "projectId": "project-1", "title": "Thread",
            "providerInstanceId": "codex",
            "modelSelection": { "instanceId": "codex", "model": "gpt-5.4" },
            "runtimeMode": "full-access", "interactionMode": "default", "worktreePath": null,
            "activeProviderThreadId": null, "branch": null, "forkedFrom": null,
            "lineage": {
                "rootThreadId": "thread-1", "parentThreadId": null, "relationshipToParent": null,
            },
            "createdBy": "user", "creationSource": "web", "activeRunId": null,
            "latestVisibleMessage": null, "hasActionableProposedPlan": false, "itemCount": 0,
            "visibleItemCount": 0, "lastVisitedAt": null, "deletedAt": null, "status": "idle",
            "activityRunStatus": null, "pendingRuntimeRequest": null, "pendingBackgroundTasks": [],
            "latestRunId": null, "latestRunRequestedAt": null, "latestRunStartedAt": null,
            "latestRunCompletedAt": null, "latestUserMessageAt": null,
            "providerInstanceHistory": [], "createdAt": at(-30 * DAYS), "updatedAt": at(-10 * DAYS),
            "archivedAt": null,
            "settledOverride": null, "settledAt": null,
        });
        for (name, value) in fields.as_object().unwrap() {
            shell[name] = value.clone();
        }
        shell
    }

    fn link(state: Option<&str>, linked: i64, source: &str) -> Value {
        let snapshot = state.map(|state| {
            json!({
                "state": state, "title": "Pull request", "headBranch": "feature",
                "baseBranch": "main", "isDraft": false, "updatedAt": at(linked),
                "syncedAt": at(linked), "mergedAt": (state == "merged").then(|| at(-1_000)),
            })
        });
        json!({
            "host": "example.test", "repository": "owner/repository", "number": 42,
            "url": "https://example.test/owner/repository/pull/42", "source": source,
            "linkedAt": at(linked), "snapshot": snapshot, "stack": null,
        })
    }

    fn ended(state: &str, at_offset: i64) -> ThreadPullRequestSnapshot {
        decode(
            &json!({
                "state": state, "title": "Pull request", "headBranch": "feature",
                "baseBranch": "main", "isDraft": false, "updatedAt": at(at_offset),
                "syncedAt": at(at_offset), "mergedAt": at(at_offset), "closedAt": at(at_offset),
            }),
            "snapshot",
        )
        .unwrap()
    }

    fn rules(after_days: Option<f64>) -> Rules {
        Rules {
            after_days,
            on_merge: true,
            keep_pull_requests: false,
        }
    }

    fn judge_at(
        shell: &Value,
        branch: Option<&ThreadPullRequestSnapshot>,
        rules: Rules,
        now: i64,
    ) -> Verdict {
        let thread: OrchestrationV2AppThread = decode(shell, "thread").unwrap();
        let shell: OrchestrationV2ThreadShell = decode(shell, "shell").unwrap();
        let facts = Facts {
            resumed_at: millis(shell.latest_user_message_at),
            thread: &thread,
            shell: &shell,
            branch,
            just_ended: None,
        };
        verdict(&facts, rules, now)
    }

    fn judge(shell: &Value, branch: Option<&ThreadPullRequestSnapshot>, rules: Rules) -> Verdict {
        judge_at(shell, branch, rules, now())
    }

    /// The time it settles at, from now.
    fn settled(verdict: Verdict) -> Option<i64> {
        match verdict {
            Verdict::Settle { at, .. } => at.map(|at| at - now()),
            _ => None,
        }
    }

    #[test]
    fn a_command_left_running_holds_nothing_but_a_watch_does() {
        let dev = json!({ "taskId": "dev", "kind": "command", "description": "vp run dev" });
        let shell_with = |task: Value| shell(json!({ "pendingBackgroundTasks": [task] }));
        assert!(settled(judge(&shell_with(dev), None, rules(Some(3.0)))).is_some());
        let watch = json!({ "taskId": "pull-request-watch:github.com/a/b#1", "kind": "monitor" });
        assert_eq!(
            judge(&shell_with(watch), None, rules(Some(3.0))),
            Verdict::Wait
        );
    }

    #[test]
    fn a_merge_from_another_checkout_does_not_settle_a_planning_chat() {
        let merged = link(Some("merged"), -5 * 60_000, "agent");
        let planning = shell(json!({
            "branch": "planning", "latestUserMessageAt": at(-6 * 60_000),
            "latestRunId": "run-1", "latestRunCompletedAt": at(-100), "pullRequests": [merged],
        }));
        let seven = rules(Some(7.0));
        assert_eq!(settled(judge(&planning, None, seven)), None);

        let mut review = merged.clone();
        review["reviewTarget"] = json!(true);
        let mut worktree = planning.clone();
        worktree["pullRequests"] = json!([review]);
        assert_eq!(settled(judge(&worktree, None, seven)), Some(-100));
        let mut open = link(Some("open"), -60_000, "manual");
        open["number"] = json!(43);
        worktree["pullRequests"] = json!([review, open]);
        assert_eq!(settled(judge(&worktree, None, seven)), None);

        // A checked-out fork can have a different local branch name.
        let mut own = planning;
        own["branchPullRequest"] = json!({
            "projectId": "project-1", "repository": "owner/repository", "number": 42,
            "url": "https://example.test/owner/repository/pull/42",
        });
        assert_eq!(settled(judge(&own, None, seven)), Some(-100));
    }

    #[test]
    fn unfinished_pull_requests_keep_a_chat_only_when_asked() {
        let legacy = json!({
            "projectId": "project-1", "repository": "owner/repo", "number": 1,
            "url": "https://example.test/owner/repo/pull/1",
        });
        let keep = Rules {
            keep_pull_requests: true,
            ..rules(Some(3.0))
        };
        for fields in [
            json!({ "linkedPullRequest": legacy }),
            json!({ "pullRequests": [link(Some("open"), -5 * DAYS, "agent")] }),
            json!({ "pullRequests": [link(None, -5 * DAYS, "manual")] }),
        ] {
            let mut idle = shell(fields);
            idle["latestUserMessageAt"] = at(-4 * DAYS);
            assert_eq!(judge(&idle, None, keep), Verdict::Wait);
            assert_eq!(
                settled(judge(&idle, None, rules(Some(3.0)))),
                Some(-4 * DAYS)
            );
            // Not even the merge of its branch settles it.
            let merged = ended("merged", -1);
            assert_eq!(judge(&idle, Some(&merged), rules(None)), Verdict::Wait);
        }
    }

    #[test]
    fn inactivity_counts_from_the_last_thing_that_happened() {
        let idle = shell(json!({
            "latestUserMessageAt": at(-4 * DAYS), "latestRunRequestedAt": at(-4 * DAYS),
            "latestRunStartedAt": at(-4 * DAYS), "latestRunCompletedAt": at(-3 * DAYS),
        }));
        assert_eq!(
            settled(judge(&idle, None, rules(Some(2.0)))),
            Some(-3 * DAYS)
        );
        let later = Verdict::Later(now() + 2 * DAYS + 1);
        assert_eq!(judge(&idle, None, rules(Some(5.0))), later);
        assert_eq!(judge(&idle, None, rules(None)), Verdict::Wait);

        let empty = shell(json!({ "createdAt": at(-3 * DAYS) }));
        assert_eq!(
            settled(judge(&empty, None, rules(Some(2.0)))),
            Some(-3 * DAYS)
        );
        for woken in [
            json!({ "lastSnoozeWakeAt": at(-1_000) }),
            json!({ "snoozedAt": at(-3 * DAYS), "snoozedUntil": at(-1_000) }),
        ] {
            let mut woken = shell(woken);
            woken["latestRunCompletedAt"] = at(-4 * DAYS);
            let one = rules(Some(1.0));
            assert_eq!(
                judge(&woken, None, one),
                Verdict::Later(now() + DAYS - 1_000 + 1)
            );
            assert_eq!(
                settled(judge_at(&woken, None, one, now() + DAYS)),
                Some(-1_000)
            );
        }
    }

    #[test]
    fn a_pull_request_settles_only_what_the_user_left_since() {
        let chat = shell(json!({
            "latestUserMessageAt": at(-2 * HOUR), "latestRunCompletedAt": at(-90 * 60_000),
        }));
        let merged = ended("merged", -HOUR);
        assert_eq!(
            judge(&chat, Some(&merged), rules(None)),
            Verdict::Settle {
                at: Some(now() - 90 * 60_000),
                by_branch: true
            }
        );
        let off = Rules {
            on_merge: false,
            ..rules(None)
        };
        assert_eq!(judge(&chat, Some(&merged), off), Verdict::Wait);
        assert_eq!(
            judge(&chat, Some(&ended("merged", -3 * HOUR)), rules(None)),
            Verdict::Wait
        );
        let closed = judge(&shell(json!({})), Some(&ended("closed", -1)), off);
        assert_eq!(settled(closed), Some(-30 * DAYS));
    }

    #[test]
    fn a_snoozed_chat_waits_for_its_time_a_merge_or_trouble() {
        let snoozed = json!({
            "snoozedAt": at(-2 * DAYS), "snoozedUntil": at(DAYS), "status": "completed",
            "latestRunRequestedAt": at(-2 * DAYS + 1), "latestRunStartedAt": at(-DAYS - 1),
            "latestRunCompletedAt": at(-DAYS),
        });
        let zero = rules(Some(0.0));
        let mut chat = shell(snoozed);
        let merged = ended("merged", -1);
        assert_eq!(judge(&chat, None, zero), Verdict::Later(now() + DAYS));
        assert_eq!(settled(judge(&chat, Some(&merged), zero)), Some(-DAYS));
        chat["settledOverride"] = json!("active");
        assert_eq!(settled(judge(&chat, Some(&merged), zero)), Some(-DAYS));
        assert_eq!(
            settled(judge(&chat, Some(&ended("merged", -3 * DAYS)), zero)),
            None
        );
        // A run that failed since then wakes it, and a chat kept active then stays.
        chat["status"] = json!("failed");
        assert_eq!(judge(&chat, Some(&merged), zero), Verdict::Wait);
        // One that had failed before sleeps on: its failure still needs the user after the merge.
        chat["latestRunCompletedAt"] = at(-2 * DAYS);
        assert_eq!(
            judge(&chat, Some(&merged), zero),
            Verdict::Later(now() + DAYS)
        );
    }

    #[test]
    fn a_chat_whose_last_turn_failed_stays_after_the_merge() {
        let mut chat = shell(json!({
            "status": "failed", "latestRunCompletedAt": at(-HOUR),
        }));
        for state in ["merged", "closed"] {
            let pull = ended(state, -HOUR + 60_000);
            assert_eq!(judge(&chat, Some(&pull), rules(None)), Verdict::Wait);
        }
        // The days without anything new still count.
        let merged = ended("merged", -1);
        assert_eq!(
            settled(judge(&chat, Some(&merged), rules(Some(0.0)))),
            Some(-HOUR)
        );
        chat["status"] = json!("completed");
        assert_eq!(
            settled(judge(&chat, Some(&merged), rules(None))),
            Some(-HOUR)
        );
    }

    #[test]
    fn a_chat_that_came_back_with_the_merge_stays_for_the_user() {
        let mut chat = shell(json!({
            "latestRunCompletedAt": at(-HOUR), "snoozedAt": at(-HOUR), "snoozedUntil": at(-1_000),
        }));
        let merged = ended("merged", -60_000);
        assert_eq!(
            settled(judge(&chat, Some(&merged), rules(None))),
            Some(-HOUR)
        );
        chat["snoozeNews"] = json!({ "at": at(-1_000), "text": "#42: merged" });
        assert_eq!(judge(&chat, Some(&merged), rules(None)), Verdict::Wait);
        // It told of a comment, and the merge came later.
        chat["snoozeNews"] = json!({ "at": at(-120_000), "text": "#42: new comment" });
        assert_eq!(
            settled(judge(&chat, Some(&merged), rules(None))),
            Some(-HOUR)
        );
    }

    #[test]
    fn a_message_about_to_start_a_run_holds_for_two_minutes() {
        let sent = shell(json!({ "latestUserMessageAt": at(-60_000) }));
        let zero = rules(Some(0.0));
        assert_eq!(judge(&sent, None, zero), Verdict::Later(now() + 60_001));
        assert_eq!(
            settled(judge_at(&sent, None, zero, now() + 60_001)),
            Some(-60_000)
        );
    }

    #[test]
    fn a_run_that_only_looked_settles_its_chat_when_it_ends() {
        let chat = shell(json!({
            "latestRunId": "run-1", "latestRunQuiet": true, "latestUserMessageAt": at(-DAYS),
        }));
        let thread: OrchestrationV2AppThread = decode(&chat, "thread").unwrap();
        let shell: OrchestrationV2ThreadShell = decode(&chat, "shell").unwrap();
        let run = |id: &str| RunId::new(id).unwrap();
        let after = |ended: Option<&RunId>| {
            let facts = Facts {
                thread: &thread,
                shell: &shell,
                resumed_at: None,
                branch: None,
                just_ended: ended,
            };
            verdict(&facts, rules(None), now())
        };
        let at_once = Verdict::Settle {
            at: None,
            by_branch: false,
        };
        assert_eq!(after(Some(&run("run-1"))), at_once);
        assert_eq!(after(Some(&run("run-0"))), Verdict::Wait);
        assert_eq!(after(None), Verdict::Wait);
    }

    #[test]
    fn a_chat_that_ended_at_a_refused_call_stays_until_it_is_seen() {
        let mut chat = shell(json!({
            "latestRunId": "run-1", "latestRunPermissionDenied": true,
            "latestRunCompletedAt": at(-4 * DAYS), "lastVisitedAt": at(-5 * DAYS),
        }));
        let three = rules(Some(3.0));
        let merged = ended("merged", -1);
        assert_eq!(judge(&chat, Some(&merged), three), Verdict::Wait);
        chat["lastVisitedAt"] = at(-DAYS);
        assert_eq!(settled(judge(&chat, None, three)), Some(-4 * DAYS));
    }

    #[test]
    fn a_delegate_settles_with_every_setting_off() {
        let mut delegate = shell(json!({ "latestRunCompletedAt": at(-10) }));
        delegate["lineage"]["relationshipToParent"] = json!("subagent");
        let off = Rules {
            on_merge: false,
            ..rules(None)
        };
        let at_once = Verdict::Settle {
            at: None,
            by_branch: false,
        };
        assert_eq!(judge(&delegate, None, off), at_once);
        delegate["pinnedAt"] = at(-1);
        assert_eq!(judge(&delegate, None, off), Verdict::Wait);
    }
}
