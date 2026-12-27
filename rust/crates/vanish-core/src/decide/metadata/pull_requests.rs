//! The pull requests a thread links and watches.

use std::borrow::Cow;

use vanish_contracts::{
    DateTimeUtc, MonitorNotificationSource, MonitorNotificationSourcePullRequest,
    OrchestrationV2AppThread, OrchestrationV2CommandThreadPullRequestLink,
    OrchestrationV2CommandThreadPullRequestLinkSync, OrchestrationV2CommandThreadPullRequestSync,
    OrchestrationV2CommandThreadPullRequestUnlink, OrchestrationV2CommandThreadPullRequestWatch,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEvent, OrchestrationV2NotificationSource,
    OrchestrationV2ThreadHandoff, PullRequestChecksState, PullRequestState, PullRequestWatchUntil,
    ThreadLinkedPullRequest, ThreadPullRequestLink, ThreadPullRequestLinkSource as Source,
    ThreadPullRequestWatch, ThreadPullRequestWatchAwaitingBaseline as Baseline, lit,
};

use crate::decide::pull_requests::{
    asleep_until_change, legacy_link, links_of, same_pull_request, snapshot_ends_watch,
};
use crate::decide::thread_change::{Change, queued_message};
use crate::decide::{PlanBuilder, limit_recovery, messages, thread_state};
use crate::model::{Error, EventBody, PullRequestWake, PullRequestWatchRead};
use crate::store::reads;

/// The key of a link as it is stored.
fn canonical(part: &str) -> String {
    part.trim().to_lowercase()
}

/// A link nobody has read from the host yet.
fn new_link(
    host: &str,
    repository: &str,
    number: u64,
    url: &str,
    source: Source,
    now: DateTimeUtc,
) -> ThreadPullRequestLink {
    ThreadPullRequestLink {
        host: canonical(host),
        repository: canonical(repository),
        number,
        url: url.to_owned(),
        repository_web_url: None,
        source,
        review_target: None,
        linked_at: now.to_string(),
        snapshot: None,
        stack: None,
        watch: None,
        ended_watch: None,
    }
}

/// Puts `watch` on the link. Without one, the last watch stays as the ended one: a watch that
/// starts again must not repeat its news.
fn set_watch(link: &mut ThreadPullRequestLink, watch: Option<ThreadPullRequestWatch>) {
    if watch.is_some() {
        link.watch = watch;
        link.ended_watch = None;
    } else if let Some(ended) = link.watch.take() {
        link.ended_watch = Some(ended);
    }
}

/// Settled and archived threads watch nothing until they come back.
pub(crate) fn put_away_watches(thread: &mut OrchestrationV2AppThread, now: DateTimeUtc) {
    for link in thread.pull_requests.iter_mut().flatten() {
        if let Some(watch) = &mut link.watch {
            watch.put_away_at = Some(now.to_string());
        }
        set_watch(link, None);
    }
}

/// The watches that ended when the thread was put away go on where they were, so that what was
/// said meanwhile is told. Returns whether there were any.
pub(crate) fn resume_watches(thread: &mut OrchestrationV2AppThread) -> bool {
    let mut resumed = false;
    for link in thread.pull_requests.iter_mut().flatten() {
        let is_open = link
            .snapshot
            .as_ref()
            .is_none_or(|snapshot| snapshot.state == PullRequestState::Open);
        if link.watch.is_some() || link.source == Source::StackDismissed || !is_open {
            continue;
        }
        let put_away = link
            .ended_watch
            .take_if(|watch| watch.put_away_at.take().is_some());
        if put_away.is_some() {
            link.watch = put_away;
            resumed = true;
        }
    }
    resumed
}

fn set_until(watch: &mut ThreadPullRequestWatch, until: Option<PullRequestWatchUntil>) {
    match until {
        Some(PullRequestWatchUntil::Merged) => watch.until = Some(lit::Merged),
        Some(PullRequestWatchUntil::Checks) => watch.until = None,
        None => {}
    }
}

/// The links with the one legacy field replaced: the link it stood for goes, the new one comes
/// last and keeps the watch of a link to the same pull request.
pub(super) fn replace_legacy(
    thread: &mut OrchestrationV2AppThread,
    linked: Option<&ThreadLinkedPullRequest>,
    now: DateTimeUtc,
) {
    let previous = thread.linked_pull_request.clone().flatten();
    let mut links = links_of(thread).into_owned();
    let added = linked.map(|linked| {
        let mut link = legacy_link(linked);
        link.linked_at = now.to_string();
        if let Some(existing) = links
            .iter()
            .find(|existing| same_pull_request(existing, &link.host, &link.repository, link.number))
        {
            link.repository_web_url
                .clone_from(&existing.repository_web_url);
            link.watch.clone_from(&existing.watch);
            if link.watch.is_none() {
                link.ended_watch.clone_from(&existing.ended_watch);
            }
        }
        link
    });
    for gone in previous.iter().chain(linked) {
        let gone = legacy_link(gone);
        links.retain(|link| !same_pull_request(link, &gone.host, &gone.repository, gone.number));
    }
    links.extend(added);
    thread.pull_requests = Some(links);
    thread.linked_pull_request = Some(linked.cloned());
}

/// The legacy field names a pull request only while a visible link does.
fn store_links(thread: &mut OrchestrationV2AppThread, links: Vec<ThreadPullRequestLink>) {
    let linked = thread
        .linked_pull_request
        .take()
        .flatten()
        .filter(|linked| {
            let key = legacy_link(linked);
            links.iter().any(|link| {
                link.source != Source::StackDismissed
                    && same_pull_request(link, &key.host, &key.repository, key.number)
            })
        });
    thread.linked_pull_request = Some(linked);
    thread.pull_requests = Some(links);
}

/// Links stored before keys were compared as they are now can name one pull request twice. One
/// stands for all of them in the place of the first: a visible one if there is one, with the
/// watch any of them holds. Its position, or `None` when nothing names the pull request.
fn fold_duplicates(
    links: &mut Vec<ThreadPullRequestLink>,
    (host, repository, number): (&str, &str, u64),
) -> Option<usize> {
    let same: Vec<usize> = (0..links.len())
        .filter(|&at| same_pull_request(&links[at], host, repository, number))
        .collect();
    let first = *same.first()?;
    if same.len() > 1 {
        let kept = same
            .iter()
            .copied()
            .find(|&at| links[at].source != Source::StackDismissed)
            .unwrap_or(first);
        let mut survivor = links[kept].clone();
        if survivor.watch.is_none()
            && let Some(watch) = same.iter().find_map(|&at| links[at].watch.clone())
        {
            set_watch(&mut survivor, Some(watch));
        }
        links[first] = survivor;
        let mut at = 0;
        links.retain(|_| {
            at += 1;
            at - 1 == first || !same.contains(&(at - 1))
        });
    }
    Some(first)
}

/// `thread.pull-request.link`. A pull request that is linked already changes nothing, but the
/// event is written all the same.
pub(super) fn link(
    plan: &mut PlanBuilder<'_>,
    change: &Change,
    command: &OrchestrationV2CommandThreadPullRequestLink,
) -> Result<(), Error> {
    let mut thread = (*change.thread).clone();
    if let Some(links) = with_link(&change.thread, command, plan.decision().now) {
        store_links(&mut thread, links);
        thread.updated_at = plan.decision().now;
    }
    change.commit(plan, ThreadEvent::ThreadPullRequestSynced, thread)
}

fn with_link(
    thread: &OrchestrationV2AppThread,
    command: &OrchestrationV2CommandThreadPullRequestLink,
    now: DateTimeUtc,
) -> Option<Vec<ThreadPullRequestLink>> {
    let links = links_of(thread);
    let names = |link: &&ThreadPullRequestLink| {
        same_pull_request(link, &command.host, &command.repository, command.number)
    };
    let link = match links.iter().find(names) {
        Some(existing) => {
            let undismisses = existing.source == Source::StackDismissed
                && !matches!(command.source, Source::Stack | Source::StackDismissed);
            if !undismisses {
                return None;
            }
            // Bringing a dismissed link back links it anew: settlement and sync read `linkedAt`.
            let mut link = existing.clone();
            link.source = command.source;
            link.linked_at = now.to_string();
            link.url.clone_from(&command.url);
            if command.repository_web_url.is_some() {
                link.repository_web_url
                    .clone_from(&command.repository_web_url);
            }
            link
        }
        None => {
            // A synced link has the host's address, which can give another key for the same
            // pull request.
            if links
                .iter()
                .any(|link| link.source != Source::StackDismissed && link.url == command.url)
            {
                return None;
            }
            let mut link = new_link(
                &command.host,
                &command.repository,
                command.number,
                &command.url,
                command.source,
                now,
            );
            link.repository_web_url
                .clone_from(&command.repository_web_url);
            link
        }
    };
    let mut next = Vec::new();
    // A link hides the branch's pull request, so the first one keeps it: always when the user
    // links, and for one opened here only when it is in another repository.
    if let Some(Some(branch)) = &thread.branch_pull_request {
        let mut kept = legacy_link(branch);
        kept.linked_at = now.to_string();
        let keeps = command.source == Source::Manual
            || (command.source == Source::Created
                && (kept.host != link.host || kept.repository != link.repository));
        if keeps
            && links
                .iter()
                .all(|link| link.source == Source::StackDismissed)
            && !same_pull_request(&kept, &link.host, &link.repository, link.number)
            && !links
                .iter()
                .any(|other| same_pull_request(other, &kept.host, &kept.repository, kept.number))
        {
            next.push(kept);
        }
    }
    next.extend(links.iter().filter(|link| !names(link)).cloned());
    next.push(link);
    Some(next)
}

/// `thread.pull-request.unlink`. The link stays as a tombstone, so that stack sync, discovery and
/// the branch do not bring it back.
pub(super) fn unlink(
    plan: &mut PlanBuilder<'_>,
    change: &Change,
    command: &OrchestrationV2CommandThreadPullRequestUnlink,
) -> Result<(), Error> {
    let mut thread = (*change.thread).clone();
    let mut links = links_of(&change.thread).into_owned();
    let key = (
        command.host.as_str(),
        command.repository.as_str(),
        command.number,
    );
    if let Some(at) = fold_duplicates(&mut links, key) {
        let link = &mut links[at];
        set_watch(link, None);
        link.source = Source::StackDismissed;
        link.snapshot = None;
        link.stack = None;
        link.review_target = None;
        store_links(&mut thread, links);
        thread.updated_at = plan.decision().now;
    }
    change.commit(plan, ThreadEvent::ThreadPullRequestSynced, thread)
}

/// Only the changed link travels: a sync runs for every pull request of every thread.
fn emit_link(
    plan: &mut PlanBuilder<'_>,
    change: &Change,
    link: ThreadPullRequestLink,
) -> Result<(), Error> {
    let meta = plan
        .meta(&change.thread_id)?
        .instance(&change.thread.provider_instance_id);
    plan.push(
        meta,
        EventBody::ThreadPullRequestLinkUpdated(Box::new(link)),
    );
    Ok(())
}

/// `thread.pull-request-link.sync`: what a read of the host found.
pub(super) fn sync_link(
    plan: &mut PlanBuilder<'_>,
    change: &Change,
    command: &OrchestrationV2CommandThreadPullRequestLinkSync,
) -> Result<(), Error> {
    let mut links = links_of(&change.thread).into_owned();
    let key = (
        command.host.as_str(),
        command.repository.as_str(),
        command.number,
    );
    let Some(at) = fold_duplicates(&mut links, key) else {
        return Ok(());
    };
    let mut link = links.swap_remove(at);
    link.host = canonical(&command.host);
    link.repository = canonical(&command.repository);
    if let Some(url) = &command.url {
        link.url.clone_from(url);
    }
    link.snapshot = Some(command.snapshot.clone());
    link.stack.clone_from(&command.stack);
    emit_link(plan, change, link)
}

/// `thread.pull-request.sync`: what the branch's discovery found, unless the thread moved on.
pub(super) fn sync_thread(
    plan: &mut PlanBuilder<'_>,
    change: &Change,
    command: &OrchestrationV2CommandThreadPullRequestSync,
) -> Result<(), Error> {
    change.ensure_not_archived()?;
    let view = plan.decision().view;
    let expected = &command.expected;
    let thread = &change.thread;
    let project = view
        .project(&command.project_id)?
        .filter(|project| project.deleted_at.is_none());
    let unchanged = project.is_some_and(|project| project.workspace_root == expected.workspace_root)
        && thread.project_id == command.project_id
        && thread.branch == expected.branch
        && thread.worktree_path == expected.worktree_path
        && thread.linked_pull_request.clone().flatten() == expected.linked_pull_request
        && thread.branch_pull_request.clone().flatten() == expected.branch_pull_request
        // A replacement rewrites the links, which the expected fields do not hold.
        && (command.linked_pull_request.is_none()
            || reads::latest_sequence(view.conn(), Some(&change.thread_id))?
                <= command.snapshot_sequence);
    if !unchanged {
        return Err(change.refuse_thread("changed before pull request discovery."));
    }
    let mut thread = (**thread).clone();
    thread.branch_pull_request = Some(command.branch_pull_request.clone());
    if let Some(linked) = &command.linked_pull_request {
        replace_legacy(&mut thread, Some(linked), plan.decision().now);
    }
    change.commit(plan, ThreadEvent::ThreadPullRequestSynced, thread)
}

/// `thread.pull-request-watch.checks-reopen`: the agent pushed or ran the checks again, so the
/// answer every watch holds is an old one.
pub(super) fn reopen_checks(
    plan: &mut PlanBuilder<'_>,
    change: &Change,
    after_push: bool,
) -> Result<(), Error> {
    let now = plan.decision().now;
    let mut links = links_of(&change.thread).into_owned();
    let mut changed = false;
    for watch in links.iter_mut().filter_map(|link| link.watch.as_mut()) {
        if after_push {
            watch.pushed_at = Some(now.to_string());
        } else if watch.checks_pending.is_none() {
            continue;
        }
        watch.checks_pending = None;
        changed = true;
    }
    if !changed {
        return Ok(());
    }
    let mut thread = (*change.thread).clone();
    thread.pull_requests = Some(links);
    change.commit(plan, ThreadEvent::ThreadPullRequestSynced, thread)
}

/// Who may start a watch.
fn ensure_can_watch(
    plan: &PlanBuilder<'_>,
    change: &Change,
    command: &OrchestrationV2CommandThreadPullRequestWatch,
) -> Result<(), Error> {
    let thread = &change.thread;
    if thread_state::is_native_subagent_thread(thread) {
        return Err(Error::SubagentThreadReadOnly {
            command_id: change.command_id.clone(),
            thread_id: change.thread_id.clone(),
        });
    }
    if change.is_settled() || thread.settled_at.is_some() || thread.archived_at.is_some() {
        return Err(change.refuse_thread("is settled or archived and cannot watch pull requests."));
    }
    // A child reports to its parent; a watch of its own would wake it for nothing.
    if thread_state::is_subagent_lineage(&thread.lineage) {
        return Err(change.refuse_thread("is a subagent; its parent thread watches pull requests."));
    }
    // The call of an agent can race Stop. The user can still watch.
    if command
        .link
        .as_ref()
        .is_some_and(|link| link.source == Source::Agent)
    {
        let view = plan.decision().view;
        let latest = limit_recovery::latest_executed_run(view.conn(), &change.thread_id)?;
        if let Some(latest) = latest
            && view.stop_reached(&change.thread_id, &latest.id)?
        {
            return Err(change.refuse_thread("was stopped."));
        }
    }
    Ok(())
}

/// A new watch. After an ended one it goes on from what that one told.
fn start_watch(
    link: &ThreadPullRequestLink,
    checks_pending: Option<bool>,
    now: DateTimeUtc,
) -> ThreadPullRequestWatch {
    let started_at = now.to_string();
    let ended = link.ended_watch.as_ref();
    // Checks that run with no failure yet may fail before the first read. The caller's fresh
    // read beats the last sync; "finished" from the last watch may be about an older head.
    let pending = checks_pending.unwrap_or_else(|| {
        link.snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.checks_state.flatten())
            == Some(PullRequestChecksState::Pending)
            || ended.is_some_and(|ended| ended.checks_pending == Some(true))
    });
    ThreadPullRequestWatch {
        started_at: started_at.clone(),
        head_sha: ended.and_then(|ended| ended.head_sha.clone()),
        failed_checks: ended.map_or_else(Vec::new, |ended| ended.failed_checks.clone()),
        passed: ended.is_some_and(|ended| ended.passed),
        passed_checks: ended.map_or_else(Vec::new, |ended| ended.passed_checks.clone()),
        owed_checks: ended.and_then(|ended| ended.owed_checks.clone()),
        awaiting_approval: ended.and_then(|ended| ended.awaiting_approval.clone()),
        approval_announced: ended.and_then(|ended| ended.approval_announced),
        remarks_through: started_at,
        remark_ids: Vec::new(),
        conflicting: ended.is_some_and(|ended| ended.conflicting),
        rebase_required: ended.and_then(|ended| ended.rebase_required),
        merge_queue_removal_id: None,
        wakes: 0,
        awaiting_baseline: match ended {
            Some(ended) => ended.awaiting_baseline,
            None => Some(Baseline::All),
        },
        checks_awaited_since: ended.and_then(|ended| ended.checks_awaited_since.clone()),
        checks_pending: pending.then_some(true),
        pushed_at: None,
        until: None,
        stopped_at: None,
        put_away_at: None,
    }
}

/// `thread.pull-request.watch`: starts, changes or ends a watch. No event when nothing changes.
pub(super) fn watch(
    plan: &mut PlanBuilder<'_>,
    change: &Change,
    command: &OrchestrationV2CommandThreadPullRequestWatch,
) -> Result<(), Error> {
    if command.watching {
        ensure_can_watch(plan, change, command)?;
    }
    let now = plan.decision().now;
    let names = |link: &ThreadPullRequestLink| {
        same_pull_request(link, &command.host, &command.repository, command.number)
    };
    let mut links: Cow<'_, [ThreadPullRequestLink]> = links_of(&change.thread);
    let visible = |links: &[ThreadPullRequestLink]| {
        links
            .iter()
            .position(|link| link.source != Source::StackDismissed && names(link))
    };
    let mut at = visible(&links);
    // The caller saw another ended watch than the one that is stored now.
    if command.watching
        && let Some(expected) = &command.expected_ended_watch
        && let Some(link) = at.map(|at| &links[at])
        && link.watch.is_none()
        && link.ended_watch.as_ref().map(|watch| &watch.started_at) != expected.as_ref()
    {
        return Ok(());
    }
    let mut changed = false;
    if command.watching
        && at.is_none()
        && let Some(wanted) = &command.link
    {
        let dismissed = links.iter().find(|link| names(link)).cloned();
        let mut link = new_link(
            &command.host,
            &command.repository,
            command.number,
            &wanted.url,
            wanted.source,
            now,
        );
        link.repository_web_url
            .clone_from(&wanted.repository_web_url);
        if let Some(dismissed) = dismissed {
            link.repository_web_url = link.repository_web_url.or(dismissed.repository_web_url);
            link.ended_watch = dismissed.ended_watch;
        }
        let links = links.to_mut();
        links.retain(|link| !names(link));
        links.push(link);
        at = Some(links.len() - 1);
        changed = true;
    }
    let Some(at) = at else {
        return Ok(());
    };
    let existing = &links[at];
    let watch = command.watching.then(|| {
        let mut watch = existing
            .watch
            .clone()
            .unwrap_or_else(|| start_watch(existing, command.checks_pending, now));
        set_until(&mut watch, command.until);
        watch
    });
    if watch == existing.watch && !changed {
        return Ok(());
    }
    let mut links = links.into_owned();
    set_watch(&mut links[at], watch);
    let mut thread = (*change.thread).clone();
    thread.pull_requests = Some(links);
    thread.updated_at = now;
    change.commit(plan, ThreadEvent::ThreadPullRequestSynced, thread)
}

/// One watch of a sync: the read and the link it is about.
struct Read<'c> {
    read: &'c PullRequestWatchRead,
    /// The news are remarks, which a push does not make old.
    includes_remarks: bool,
    link: Option<ThreadPullRequestLink>,
}

/// `thread.pull-request-watch.sync`: what a read found for one or more watches, and the message
/// that tells the agent. Checked against the stored state, since the read took a while.
pub(super) fn sync_watches(
    plan: &mut PlanBuilder<'_>,
    change: &Change,
    first: &PullRequestWatchRead,
    others: &[PullRequestWatchRead],
    wake: Option<&PullRequestWake>,
) -> Result<(), Error> {
    let thread = &change.thread;
    let links = links_of(thread);
    let first_includes_remarks = wake.and_then(|wake| wake.includes_remarks);
    let reads: Vec<Read<'_>> = std::iter::once((first, first_includes_remarks))
        .chain(others.iter().map(|other| (other, other.includes_remarks)))
        .map(|(read, includes_remarks)| Read {
            read,
            includes_remarks: includes_remarks == Some(true),
            link: links
                .iter()
                .find(|link| {
                    link.source != Source::StackDismissed
                        && same_pull_request(link, &read.host, &read.repository, read.number)
                })
                .cloned(),
        })
        .collect();
    let stored = |entry: &Read<'_>| entry.link.as_ref().and_then(|link| link.watch.clone());

    let is_monitor = wake.is_some_and(|wake| {
        matches!(
            wake.notification.source,
            OrchestrationV2NotificationSource::Monitor(_)
        )
    });
    // An idle thread starts the wake at once, without the check a queued wake gets.
    let outdated = |entry: &Read<'_>| {
        is_monitor
            && entry.read.watch.is_some()
            && snapshot_ends_watch(
                entry.link.as_ref().and_then(|link| link.snapshot.as_ref()),
                &entry.read.started_at,
            )
    };
    let inactive = thread.archived_at.is_some()
        || asleep_until_change(thread).is_some()
        || change.is_settled()
        || thread.settled_at.is_some()
        || matches!(
            thread.handoff,
            Some(
                OrchestrationV2ThreadHandoff::Departing(_)
                    | OrchestrationV2ThreadHandoff::Departed(_)
            )
        )
        || thread_state::is_native_subagent_thread(thread);
    // A push or a rerun during the read makes its news those of the replaced head. The read
    // after the push reports instead.
    let raced = reads.iter().any(|entry| {
        entry.read.watch.is_some()
            && !entry.includes_remarks
            && entry.read.checks_pending_before.is_some()
            && stored(entry).is_none_or(|watch| watch.checks_pending.is_none())
    });
    let replaced = reads.iter().any(|entry| match stored(entry) {
        Some(watch) => {
            watch.started_at != entry.read.started_at
                || (entry.read.watch.is_some() && entry.read.pushed_at_before != watch.pushed_at)
        }
        None => true,
    });
    if replaced
        || (wake.is_some() && (inactive || raced))
        // One wake cannot drop the news of some of its pull requests: the sender splits it.
        || (reads.len() > 1 && reads.iter().any(outdated))
    {
        return Err(change.refuse(
            "The pull request watch ended, its thread settled or a push replaced its head while it was read.",
        ));
    }
    for entry in &reads {
        if let Some(link) = &entry.link {
            emit_link(plan, change, with_read(link.clone(), entry.read))?;
        }
    }
    let Some(wake) = wake.filter(|_| !reads.first().is_some_and(outdated)) else {
        return Ok(());
    };
    let mut notification = wake.notification.clone();
    if is_monitor {
        let mut stamps = stamps(&reads, wake).into_iter();
        let pull_request = stamps.next();
        let others: Vec<_> = stamps.collect();
        notification.source = OrchestrationV2NotificationSource::Monitor(
            MonitorNotificationSource {
                kind: lit::Monitor,
                pull_request,
                other_pull_requests: (!others.is_empty()).then_some(others),
            }
            .into(),
        );
    }
    let mut message = queued_message(
        &change.command_id,
        &change.thread_id,
        wake.message_id.clone(),
        wake.text.clone(),
    );
    message.notification = Some(notification);
    messages::send(plan, &message, false)
}

/// The link with what the read left of its watch.
fn with_read(
    mut link: ThreadPullRequestLink,
    read: &PullRequestWatchRead,
) -> ThreadPullRequestLink {
    match &read.watch {
        Some(watch) => {
            let mut watch = watch.clone();
            let existing = link.watch.as_ref();
            // Only the agent says until when to watch, so what the watch has now counts.
            watch.until = existing.and_then(|existing| existing.until);
            // A push took the answer back while this read was on its way.
            if read.checks_pending_before.is_some()
                && existing.is_none_or(|existing| existing.checks_pending.is_none())
            {
                watch.checks_pending = None;
            }
            set_watch(&mut link, Some(watch));
        }
        None => {
            if let Some(ended) = &read.ended_watch {
                link.watch = Some(ended.clone());
            }
            set_watch(&mut link, None);
        }
    }
    link
}

/// What the wake says about each pull request, for the check before it is delivered.
fn stamps(reads: &[Read<'_>], wake: &PullRequestWake) -> Vec<MonitorNotificationSourcePullRequest> {
    reads
        .iter()
        .enumerate()
        .map(|(index, entry)| MonitorNotificationSourcePullRequest {
            host: canonical(&entry.read.host),
            repository: canonical(&entry.read.repository),
            number: entry.read.number,
            watch_started_at: entry.read.started_at.clone(),
            head_sha: entry
                .read
                .watch
                .as_ref()
                .filter(|_| !entry.includes_remarks)
                .and_then(|watch| watch.head_sha.clone()),
            watch_ended: entry.read.watch.is_none().then_some(true),
            section: wake
                .sections
                .as_ref()
                .filter(|_| reads.len() > 1)
                .and_then(|sections| sections.get(index).cloned()),
        })
        .collect()
}
