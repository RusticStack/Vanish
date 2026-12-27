//! What a reading means for the watches of a pull request, and the messages that wake their agents.

use std::collections::HashSet;

use vanish_contracts::{
    CommandId, MessageId, MonitorNotificationSource, MonitorNotificationSourcePullRequestSection,
    MonitorNotificationSourcePullRequestSectionOutcome as Outcome, OrchestrationV2Notification,
    OrchestrationV2NotificationSource, ThreadId, ThreadPullRequestLink, ThreadPullRequestWatch,
    lit,
};
use vanish_github::model::{Comment, State};
use vanish_github::pull::{Detail, PullRef, PullRequest};
use vanish_github::watch::{self, Change, Wake, WatchState};

use super::{PullRequests, due, links};
use crate::model::{Error, PullRequestWake, PullRequestWatchRead, ServerCommand};

/// GitHub can still answer with the commit before a push. A push can also be to another branch,
/// so an unchanged head holds a watch back only this long.
const PUSH_GRACE: i64 = 30_000;
/// Reads that fail in a row before a watch is given up.
pub(super) const FAILURE_LIMIT: u32 = 8;

/// One watch: the thread, and its link as it was before the read.
#[derive(Debug, Clone)]
pub(super) struct Target {
    pub thread_id: ThreadId,
    pub pull: PullRef,
    pub link: ThreadPullRequestLink,
    pub watch: ThreadPullRequestWatch,
    /// The chat sleeps until the pull request changes: the news wake it for the user, and its
    /// agent does not run.
    pub asleep: bool,
}

/// Names one watch: a watch that starts again is another one.
pub(super) type WatchKey = (ThreadId, String);

impl Target {
    pub(super) fn key(&self) -> WatchKey {
        (self.thread_id.clone(), self.watch.started_at.clone())
    }

    pub(super) fn state(&self) -> WatchState {
        serde_json::to_value(&self.watch)
            .and_then(serde_json::from_value)
            .unwrap_or_default()
    }

    fn read(
        &self,
        watch: Option<ThreadPullRequestWatch>,
        ended_watch: Option<ThreadPullRequestWatch>,
    ) -> PullRequestWatchRead {
        PullRequestWatchRead {
            host: self.pull.host.clone(),
            repository: self.link.repository.clone(),
            number: self.pull.number,
            started_at: self.watch.started_at.clone(),
            watch,
            checks_pending_before: self.watch.checks_pending,
            pushed_at_before: self.watch.pushed_at.clone(),
            ended_watch,
            includes_remarks: None,
        }
    }

    /// Whether a reading at `now` may still show the commit before the agent's push.
    fn may_be_before_push(&self, head_sha: Option<&str>, now: i64) -> bool {
        let Some(pushed_at) = due::millis(self.watch.pushed_at.as_deref()) else {
            return false;
        };
        let head = self.watch.head_sha.as_deref();
        head.is_some()
            && head_sha.is_none_or(|sha| Some(sha) == head)
            && now - pushed_at < PUSH_GRACE
    }
}

/// A wake that a pass holds back, so that each thread gets one for everything the pass found.
#[derive(Debug, Clone)]
pub(super) struct Held {
    pub target: Target,
    read: PullRequestWatchRead,
    wake: Wake,
    includes_remarks: bool,
}

/// The watch as stored, from the state a reading left it in.
fn stored(state: &WatchState, before: &ThreadPullRequestWatch) -> Option<ThreadPullRequestWatch> {
    let mut watch: ThreadPullRequestWatch = serde_json::to_value(state)
        .and_then(serde_json::from_value)
        .inspect_err(|error| tracing::warn!(%error, "a pull request watch cannot be stored"))
        .ok()?;
    // GitHub never asks for a rebase; an older value stays as it is.
    watch.rebase_required = before.rebase_required;
    Some(watch)
}

/// Whether a reading left the watch as it was. When it was pushed to does not count.
fn unchanged(left: &ThreadPullRequestWatch, right: &ThreadPullRequestWatch) -> bool {
    let plain = |watch: &ThreadPullRequestWatch| ThreadPullRequestWatch {
        owed_checks: Some(watch.owed_checks.clone().unwrap_or_default()),
        awaiting_approval: Some(watch.awaiting_approval.clone().unwrap_or_default()),
        approval_announced: Some(watch.approval_announced == Some(true)),
        merge_queue_removal_id: Some(watch.merge_queue_removal_id.clone().flatten()),
        checks_awaited_since: Some(watch.checks_awaited_since.clone().flatten()),
        pushed_at: None,
        stopped_at: None,
        put_away_at: None,
        ..watch.clone()
    };
    plain(left) == plain(right)
}

fn outcome(name: &str) -> Outcome {
    match name {
        "failed" => Outcome::Failed,
        "completed" => Outcome::Completed,
        _ => Outcome::Updated,
    }
}

/// The message for a watch whose pull request is merged or closed.
fn end_of(
    target: &Target,
    state: State,
    base: &str,
    by: Option<&str>,
    commit: Option<&str>,
) -> Held {
    Held {
        wake: watch::end_message(
            target.pull.number,
            &target.link.url,
            state == State::Merged,
            base,
            by,
            commit,
        ),
        read: target.read(None, None),
        target: target.clone(),
        includes_remarks: false,
    }
}

impl PullRequests {
    /// The pull request is merged or closed: its watches end. An agent that did it itself needs
    /// no message; an `--auto` merge that happens later is news.
    pub(super) async fn finish(
        &self,
        targets: &[Target],
        pull: &PullRequest,
        held: &mut Vec<Held>,
    ) {
        for target in targets {
            if target.asleep
                || self
                    .agents
                    .ended_by_agent(&target.thread_id, target.pull.number)
            {
                self.record(target, target.read(None, None)).await;
            } else {
                held.push(end_of(
                    target,
                    pull.state,
                    &pull.base_branch,
                    pull.merged_by.as_deref(),
                    pull.merge_commit_sha.as_deref(),
                ));
            }
        }
    }

    /// Ends the watches whose link already shows a merge while GitHub cannot be asked: such a
    /// watch keeps its chat from settling. Returns the others.
    pub(super) async fn finish_merged_snapshots(
        &self,
        targets: Vec<Target>,
        held: &mut Vec<Held>,
    ) -> Vec<Target> {
        let mut open = Vec::new();
        for target in targets {
            let merged =
                target.link.snapshot.clone().filter(|snapshot| {
                    snapshot.state == vanish_contracts::PullRequestState::Merged
                });
            match merged {
                None => open.push(target),
                Some(_)
                    if self
                        .agents
                        .ended_by_agent(&target.thread_id, target.pull.number) =>
                {
                    self.record(&target, target.read(None, None)).await;
                }
                Some(snapshot) => held.push(end_of(
                    &target,
                    State::Merged,
                    &snapshot.base_branch,
                    None,
                    None,
                )),
            }
        }
        open
    }

    /// Compares a full read of an open pull request with what each watch has told. Returns the
    /// watches this read counts for; the others are read again.
    pub(super) async fn evaluate(
        &self,
        targets: &[Target],
        detail: &Detail,
        remarks: Option<&[Comment]>,
        now: i64,
        held: &mut Vec<Held>,
    ) -> HashSet<WatchKey> {
        let pull = &detail.pull_request;
        let mut covered = HashSet::new();
        for target in targets {
            if target.may_be_before_push(pull.head_sha.as_deref(), now) {
                continue;
            }
            covered.insert(target.key());
            let report = watch::evaluate(&target.state(), &detail.reading(), remarks, now);
            let Some(next) = stored(&report.next, &target.watch) else {
                continue;
            };
            if report.changes.is_empty() {
                if !unchanged(&next, &target.watch) {
                    self.record(target, target.read(Some(next), None)).await;
                }
                continue;
            }
            let wake = watch::message(
                target.pull.number,
                &target.link.url,
                &pull.base_branch,
                report.next.head_sha.as_deref(),
                &report,
            );
            // An ending watch keeps what this read saw, so watching again starts from it.
            let read = if report.exhausted {
                target.read(None, Some(next))
            } else {
                target.read(Some(next), None)
            };
            if target.asleep {
                let is_change = |change: &Change| !matches!(change, Change::NoChecks { .. });
                if report.changes.iter().any(is_change) {
                    self.end_snooze(&target.thread_id, wake.summary).await;
                }
                self.record(target, read).await;
                continue;
            }
            held.push(Held {
                wake,
                includes_remarks: report
                    .changes
                    .iter()
                    .any(|change| matches!(change, Change::Remarks(_))),
                read,
                target: target.clone(),
            });
        }
        covered
    }

    /// Too many reads in a row failed for a reason that does not pass.
    pub(super) async fn give_up(&self, target: &Target, error: &vanish_github::Error) {
        use vanish_github::Error::{Authentication, CliMissing, NotSignedIn};
        let (number, url) = (target.pull.number, &target.link.url);
        let unusable = matches!(
            error,
            CliMissing { .. } | NotSignedIn { .. } | Authentication { .. }
        );
        let wake = if unusable {
            Wake {
                text: format!(
                    "Vanish stopped watching pull request #{number} ({url}) because the Vanish server cannot use the host: {error} Fix that on the server, then call watch_pull_request only if it is still open."
                ),
                outcome: "failed",
                summary: format!("#{number}: stopped watching, host not set up on the server"),
            }
        } else {
            Wake {
                text: format!(
                    "Vanish stopped watching pull request #{number} ({url}) because it failed to read it from the host {FAILURE_LIMIT} times in a row. Check it yourself, and call watch_pull_request only if it is still open."
                ),
                outcome: "failed",
                summary: format!("#{number}: stopped watching, could not read it"),
            }
        };
        if target.asleep {
            self.end_snooze(&target.thread_id, wake.summary).await;
            self.end(target).await;
            return;
        }
        let held = Held {
            read: target.read(None, None),
            target: target.clone(),
            wake,
            includes_remarks: false,
        };
        if self.send(&[&held]).await.is_err() {
            self.record(target, target.read(None, None)).await;
        }
    }

    /// Ends a watch without a word: its thread moved away or answers to another one.
    pub(super) async fn end(&self, target: &Target) {
        self.record(target, target.read(None, None)).await;
    }

    /// Stores what a read left of a watch. The decision takes it only while the same watch is
    /// on, so a stop during the read wins.
    async fn record(&self, target: &Target, read: PullRequestWatchRead) {
        let result = self
            .watch_command(&target.thread_id, |command_id, _| {
                ServerCommand::ThreadPullRequestWatchSync {
                    command_id,
                    thread_id: target.thread_id.clone(),
                    watch: Box::new(read),
                    others: None,
                    wake: None,
                }
            })
            .await;
        if let Err(error) = result {
            tracing::info!(thread = %target.thread_id, pull = %target.pull.url(), %error, "a pull request watch was not updated");
        }
    }

    async fn watch_command(
        &self,
        thread_id: &ThreadId,
        command: impl FnOnce(CommandId, MessageId) -> ServerCommand,
    ) -> Result<(), Error> {
        let id = self.new_id("watch");
        let command_id = super::command_id(&format!("server:pr-watch:{thread_id}:{id}"))?;
        let message_id = MessageId::new(format!("message:pr-watch:{id}")).map_err(|error| {
            Error::StoredRecord {
                table: "messages",
                cause: error.to_string(),
            }
        })?;
        self.dispatch(command(command_id, message_id)).await
    }

    /// Sends each thread one message for everything the pass found. Returns the pull requests
    /// whose news did not arrive and must be read again.
    pub(super) async fn send_held(&self, held: Vec<Held>) -> HashSet<PullRef> {
        let mut unsent = HashSet::new();
        let mut rest = held;
        while let Some(first) = rest.first() {
            let thread_id = first.target.thread_id.clone();
            let (same, others): (Vec<Held>, Vec<Held>) = rest
                .into_iter()
                .partition(|item| item.target.thread_id == thread_id);
            rest = others;
            let together: Vec<&Held> = same.iter().collect();
            let sent = self.send(&together).await;
            if sent.is_ok() {
                continue;
            }
            // One watch that ended meanwhile fails the whole command: each goes on its own.
            for item in &same {
                let alone = if same.len() == 1 {
                    &sent
                } else {
                    &self.send(&[item]).await
                };
                if let Err(error) = alone {
                    tracing::info!(thread = %thread_id, pull = %item.target.pull.url(), %error, "a pull request wake was refused");
                    unsent.insert(item.target.pull.clone());
                }
            }
        }
        unsent
    }

    async fn send(&self, items: &[&Held]) -> Result<(), Error> {
        let Some((first, others)) = items.split_first() else {
            return Ok(());
        };
        let Some(wake) = watch::combine(items.iter().map(|item| item.wake.clone()).collect())
        else {
            return Ok(());
        };
        let thread_id = &first.target.thread_id;
        self.watch_command(thread_id, |command_id, message_id| {
            let others: Vec<PullRequestWatchRead> = others
                .iter()
                .map(|item| PullRequestWatchRead {
                    includes_remarks: item.includes_remarks.then_some(true),
                    ..item.read.clone()
                })
                .collect();
            let sections = items.iter().map(|item| section(&item.wake)).collect();
            ServerCommand::ThreadPullRequestWatchSync {
                command_id,
                thread_id: thread_id.clone(),
                watch: Box::new(first.read.clone()),
                wake: Some(Box::new(PullRequestWake {
                    message_id,
                    text: wake.text,
                    notification: OrchestrationV2Notification {
                        source: OrchestrationV2NotificationSource::Monitor(
                            MonitorNotificationSource {
                                kind: lit::Monitor,
                                pull_request: None,
                                other_pull_requests: None,
                            }
                            .into(),
                        ),
                        source_run_id: None,
                        outcome: outcome(wake.outcome),
                        summary: wake.summary,
                        detail: None,
                        threads: None,
                    },
                    includes_remarks: first.includes_remarks.then_some(true),
                    sections: (!others.is_empty()).then_some(sections),
                })),
                others: (!others.is_empty()).then_some(others),
            }
        })
        .await
    }

    /// The watches of the threads that can be woken, and ends those that cannot.
    pub(super) fn targets(chats: &[links::Chat]) -> (Vec<Target>, Vec<Target>) {
        let mut live = Vec::new();
        let mut ending = Vec::new();
        for chat in chats {
            // The watch must survive a move that fails, but it cannot wake the thread meanwhile.
            if chat.moving == Some(links::Moving::Departing) {
                continue;
            }
            let ends = chat.is_subagent || chat.moving == Some(links::Moving::Departed);
            for (linked, watch) in chat.watches() {
                let list = if ends { &mut ending } else { &mut live };
                list.push(Target {
                    thread_id: chat.id.clone(),
                    pull: linked.pull.clone(),
                    link: linked.link.clone(),
                    watch: watch.clone(),
                    asleep: chat.asleep_since.is_some(),
                });
            }
        }
        (live, ending)
    }
}

fn section(wake: &Wake) -> MonitorNotificationSourcePullRequestSection {
    MonitorNotificationSourcePullRequestSection {
        text: wake.text.clone(),
        outcome: outcome(wake.outcome),
        summary: wake.summary.clone(),
    }
}
