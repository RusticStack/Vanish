//! Pull request links of a thread and the watch wakes queued for them. GitHub only, so a link's key
//! is its host, repository and number.

use std::borrow::Cow;

use vanish_contracts::{
    DateTimeUtc, MonitorNotificationSourcePullRequest, OrchestrationV2AppThread,
    OrchestrationV2ConversationMessage, OrchestrationV2Notification,
    OrchestrationV2NotificationSource, PullRequestState, ThreadLinkedPullRequest,
    ThreadPullRequestLink, ThreadPullRequestLinkSource, ThreadPullRequestSnapshot,
    UNTIL_PULL_REQUEST_CHANGES,
};

/// What names one pull request: any casing, any spacing.
#[must_use]
pub fn key_equal(left: (&str, &str, u64), right: (&str, &str, u64)) -> bool {
    left.2 == right.2
        && left.0.trim().eq_ignore_ascii_case(right.0.trim())
        && left.1.trim().eq_ignore_ascii_case(right.1.trim())
}

#[must_use]
pub fn same_pull_request(
    link: &ThreadPullRequestLink,
    host: &str,
    repository: &str,
    number: u64,
) -> bool {
    key_equal(
        (&link.host, &link.repository, link.number),
        (host, repository, number),
    )
}

/// The host of a web address.
fn url_host(url: &str) -> Option<&str> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?;
    let host = host.split(':').next()?;
    (!host.is_empty()).then_some(host)
}

/// The link the one legacy field stands for.
#[must_use]
pub fn legacy_link(linked: &ThreadLinkedPullRequest) -> ThreadPullRequestLink {
    let host = url_host(&linked.url)
        .map(|host| host.trim().to_lowercase())
        .filter(|host| !host.is_empty())
        .unwrap_or_else(|| "unknown".to_owned());
    ThreadPullRequestLink {
        host,
        repository: linked.repository.trim().to_lowercase(),
        number: linked.number,
        url: linked.url.clone(),
        repository_web_url: None,
        source: ThreadPullRequestLinkSource::Manual,
        review_target: None,
        linked_at: "1970-01-01T00:00:00.000Z".to_owned(),
        snapshot: None,
        stack: None,
        watch: None,
        ended_watch: None,
    }
}

/// The thread's links: the stored list, or the one legacy link.
#[must_use]
pub fn links_of(thread: &OrchestrationV2AppThread) -> Cow<'_, [ThreadPullRequestLink]> {
    if let Some(links) = &thread.pull_requests {
        return Cow::Borrowed(links);
    }
    match &thread.linked_pull_request {
        Some(Some(linked)) => Cow::Owned(vec![legacy_link(linked)]),
        _ => Cow::Borrowed(&[]),
    }
}

/// Since when the thread sleeps until one of its pull requests changes, in milliseconds.
#[must_use]
pub fn asleep_until_change(thread: &OrchestrationV2AppThread) -> Option<i64> {
    let until = thread.snoozed_until.flatten()?.epoch_millis();
    let since = thread.snoozed_at.flatten().unwrap_or(thread.updated_at);
    (until == UNTIL_PULL_REQUEST_CHANGES).then(|| since.epoch_millis())
}

/// Whether the thread has a pull request that can still change. Only those are read.
#[must_use]
pub fn has_unfinished(thread: &OrchestrationV2AppThread) -> bool {
    let is_unfinished = |snapshot: Option<&ThreadPullRequestSnapshot>| {
        snapshot.is_none_or(|snapshot| snapshot.state == PullRequestState::Open)
    };
    let links = links_of(thread);
    let mut visible = links
        .iter()
        .filter(|link| link.source != ThreadPullRequestLinkSource::StackDismissed)
        .peekable();
    // A link hides the pull request of the branch.
    if visible.peek().is_some() {
        return visible.any(|link| is_unfinished(link.snapshot.as_ref()));
    }
    let branch = thread.branch_pull_request.as_ref();
    branch
        .and_then(Option::as_ref)
        .is_some_and(|branch| is_unfinished(branch.snapshot.as_ref()))
}

/// The thread's link to the pull request, ignoring one the user removed from a stack.
fn live_link<'a>(
    links: &'a [ThreadPullRequestLink],
    stamp: &MonitorNotificationSourcePullRequest,
) -> Option<&'a ThreadPullRequestLink> {
    links.iter().find(|link| {
        link.source != ThreadPullRequestLinkSource::StackDismissed
            && same_pull_request(link, &stamp.host, &stamp.repository, stamp.number)
    })
}

/// Merged, or closed by a read made after the watch started: a restarted watch can see a closed
/// snapshot from before the pull request reopened.
#[must_use]
pub fn snapshot_ends_watch(
    snapshot: Option<&ThreadPullRequestSnapshot>,
    watch_started_at: &str,
) -> bool {
    let Some(snapshot) = snapshot else {
        return false;
    };
    match snapshot.state {
        PullRequestState::Merged => true,
        PullRequestState::Closed => {
            let synced = DateTimeUtc::parse(&snapshot.synced_at);
            let started = DateTimeUtc::parse(watch_started_at);
            matches!((synced, started), (Some(synced), Some(started)) if synced >= started)
        }
        _ => false,
    }
}

/// The pull requests a monitor wake reports on.
pub fn stamps(
    notification: Option<&OrchestrationV2Notification>,
) -> impl Iterator<Item = &MonitorNotificationSourcePullRequest> {
    let source = match notification.map(|notification| &notification.source) {
        Some(OrchestrationV2NotificationSource::Monitor(source)) => Some(source),
        _ => None,
    };
    source
        .filter(|source| source.pull_request.is_some())
        .into_iter()
        .flat_map(|source| {
            source
                .pull_request
                .iter()
                .chain(source.other_pull_requests.iter().flatten())
        })
}

/// Whether the news a stamp carries no longer holds. `messages` must hold every message with a
/// notification.
#[must_use]
pub fn stamp_is_stale(
    thread: &OrchestrationV2AppThread,
    messages: &[OrchestrationV2ConversationMessage],
    stamp: &MonitorNotificationSourcePullRequest,
) -> bool {
    let links = links_of(thread);
    let Some(link) = live_link(&links, stamp) else {
        return true;
    };
    if stamp.watch_ended == Some(true) {
        // The final notice outlives its watch, but a replacement watch supersedes it.
        let latest = link.watch.as_ref().or(link.ended_watch.as_ref());
        return latest.map(|watch| watch.started_at.as_str()) != Some(&stamp.watch_started_at);
    }
    let Some(watch) = &link.watch else {
        // A watch the server ended with a final notice still owes the wakes it queued before it.
        let ended_with_notice = messages.iter().any(|message| {
            stamps(message.notification.as_ref()).any(|ending| {
                ending.watch_ended == Some(true)
                    && ending.watch_started_at == stamp.watch_started_at
                    && key_equal(
                        (&ending.host, &ending.repository, ending.number),
                        (&stamp.host, &stamp.repository, stamp.number),
                    )
            })
        });
        return !ended_with_notice
            || link
                .ended_watch
                .as_ref()
                .map(|watch| watch.started_at.as_str())
                != Some(&stamp.watch_started_at)
            || snapshot_ends_watch(link.snapshot.as_ref(), &stamp.watch_started_at);
    };
    watch.started_at != stamp.watch_started_at
        || (stamp.head_sha.is_some() && watch.head_sha != stamp.head_sha)
        || snapshot_ends_watch(link.snapshot.as_ref(), &watch.started_at)
}

/// A push cleared the answer of every watch this wake names, and none has read its new head yet:
/// the wake waits for those reads, which start the queue again. A wake with any other current
/// news does not wait.
#[must_use]
pub fn wake_awaits_read(
    thread: &OrchestrationV2AppThread,
    messages: &[OrchestrationV2ConversationMessage],
    message: Option<&OrchestrationV2ConversationMessage>,
) -> bool {
    let links = links_of(thread);
    let mut current = stamps(message.and_then(|message| message.notification.as_ref()))
        .filter(|stamp| !stamp_is_stale(thread, messages, stamp))
        .peekable();
    if current.peek().is_none() {
        return false;
    }
    current.all(|stamp| {
        // A wake with remarks has no head, since a push does not make its news stale.
        stamp.head_sha.is_some()
            && stamp.watch_ended != Some(true)
            && links.iter().any(|link| {
                link.source != ThreadPullRequestLinkSource::StackDismissed
                    && same_pull_request(link, &stamp.host, &stamp.repository, stamp.number)
                    && link.watch.as_ref().is_some_and(|watch| {
                        watch.started_at == stamp.watch_started_at && watch.checks_pending.is_none()
                    })
            })
    })
}

/// Every pull request the wake names is old news.
#[must_use]
pub fn wake_is_stale(
    thread: &OrchestrationV2AppThread,
    messages: &[OrchestrationV2ConversationMessage],
    message: Option<&OrchestrationV2ConversationMessage>,
) -> bool {
    let mut all = stamps(message.and_then(|message| message.notification.as_ref())).peekable();
    all.peek().is_some() && all.all(|stamp| stamp_is_stale(thread, messages, stamp))
}
