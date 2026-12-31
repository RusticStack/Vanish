//! The pull requests the stored threads name, and what a reading writes to them.

use vanish_contracts::{
    DateTimeUtc, OrchestrationV2AppThread, OrchestrationV2ThreadHandoff, PullRequestActor,
    PullRequestChecksState, PullRequestMergeability, PullRequestReviewDecision, PullRequestState,
    ThreadId, ThreadLinkedPullRequest, ThreadPullRequestLink, ThreadPullRequestLinkSource,
    ThreadPullRequestSnapshot, ThreadPullRequestWatch,
};
use vanish_db::rusqlite::{Connection, params};
use vanish_github::model::{ChecksState, Mergeability, ReviewDecision, State};
use vanish_github::pull::{PullRef, PullRequest};
use vanish_github::watch::said_since;

use crate::decide::pull_requests::{asleep_until_change, legacy_link, links_of};
use crate::decide::thread_state::is_subagent_lineage;
use crate::model::Error;
use crate::store::reads;

/// The filter of the index `threads_pull_requests`, word for word.
macro_rules! with_pull_requests {
    ($rest:literal) => {
        concat!(
            "SELECT body FROM threads WHERE deleted_at IS NULL
    AND (json_extract(body, '$.pullRequests[0]') IS NOT NULL
      OR json_extract(body, '$.linkedPullRequest') IS NOT NULL
      OR json_extract(body, '$.branchPullRequest') IS NOT NULL) ",
            $rest
        )
    };
}

/// The threads whose pull requests are still read.
pub(super) const ACTIVE: &str =
    with_pull_requests!("AND archived_at IS NULL AND settled_at IS NULL");
/// The settled threads that link a pull request with this number.
pub(super) const SETTLED: &str = with_pull_requests!(
    "AND archived_at IS NULL AND settled_at IS NOT NULL AND EXISTS (
      SELECT 1 FROM json_each(body, '$.pullRequests') WHERE json_extract(value, '$.number') = ?1)"
);
/// All threads that link a pull request with this number.
pub(super) const LINKING: &str = with_pull_requests!(
    "AND EXISTS (
      SELECT 1 FROM json_each(body, '$.pullRequests') WHERE json_extract(value, '$.number') = ?1)"
);

/// Whether a thread moves to another of the user's servers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Moving {
    Departing,
    Departed,
}

/// A link of a thread that the user has not taken off it.
#[derive(Debug, Clone)]
pub(super) struct Linked {
    pub pull: PullRef,
    pub link: ThreadPullRequestLink,
    /// A side chat's copy of its settled parent's link, which nobody looks at.
    pub idle: bool,
}

/// A thread that is not settled, with its pull requests.
#[derive(Debug, Clone)]
pub(super) struct Chat {
    pub id: ThreadId,
    pub is_subagent: bool,
    /// Since when it sleeps until one of its pull requests changes, in milliseconds.
    pub asleep_since: Option<i64>,
    pub moving: Option<Moving>,
    pub links: Vec<Linked>,
    /// The pull request found for the branch. A link hides it.
    pub branch: Option<(PullRef, ThreadLinkedPullRequest)>,
}

impl Chat {
    fn of(conn: &Connection, thread: &OrchestrationV2AppThread) -> Result<Self, Error> {
        let asleep_since = asleep_until_change(thread);
        let mut links = Vec::new();
        for link in links_of(thread).iter() {
            if link.source != ThreadPullRequestLinkSource::StackDismissed {
                links.push(Linked {
                    pull: pull_ref(link),
                    idle: asleep_since.is_none() && is_idle_copy(conn, thread, link, 0)?,
                    link: link.clone(),
                });
            }
        }
        let branch = thread
            .branch_pull_request
            .clone()
            .flatten()
            .and_then(|branch| {
                let link = legacy_link(&branch);
                let pull = pull_ref(&link);
                let hidden = links_of(thread).iter().any(|other| {
                    other.source != ThreadPullRequestLinkSource::StackDismissed
                        || pull_ref(other) == pull
                });
                (!hidden).then_some((pull, branch))
            });
        Ok(Self {
            id: thread.id.clone(),
            is_subagent: is_subagent_lineage(&thread.lineage),
            asleep_since,
            moving: match thread.handoff {
                Some(OrchestrationV2ThreadHandoff::Departing(_)) => Some(Moving::Departing),
                Some(OrchestrationV2ThreadHandoff::Departed(_)) => Some(Moving::Departed),
                _ => None,
            },
            links,
            branch,
        })
    }

    pub(super) fn watches(&self) -> impl Iterator<Item = (&Linked, &ThreadPullRequestWatch)> {
        self.links
            .iter()
            .filter_map(|linked| Some((linked, linked.link.watch.as_ref()?)))
    }
}

/// The name under which a link is asked for.
pub(crate) fn pull_ref(link: &ThreadPullRequestLink) -> PullRef {
    PullRef::new(
        vanish_github::repo::host_key(link.host.trim()),
        link.repository.trim().to_lowercase(),
        link.number,
    )
}

/// Whether this thread still follows Gitea after its last view closes.
pub(super) fn follows_gitea(thread: &OrchestrationV2AppThread) -> bool {
    if is_settled(thread) {
        return false;
    }
    let asleep = asleep_until_change(thread).is_some();
    let can_watch = !is_subagent_lineage(&thread.lineage)
        && !matches!(
            thread.handoff,
            Some(
                OrchestrationV2ThreadHandoff::Departing(_)
                    | OrchestrationV2ThreadHandoff::Departed(_)
            )
        );
    let links = links_of(thread);
    let mut shown = links
        .iter()
        .filter(|link| link.source != ThreadPullRequestLinkSource::StackDismissed)
        .peekable();
    if shown.peek().is_some() {
        return shown.any(|link| {
            (asleep || (can_watch && link.watch.is_some()))
                && vanish_github::repo::is_gitea(link.host.trim())
        });
    }
    asleep
        && thread
            .branch_pull_request
            .as_ref()
            .and_then(Option::as_ref)
            .is_some_and(|branch| pull_ref(&legacy_link(branch)).is_gitea())
}

fn is_settled(thread: &OrchestrationV2AppThread) -> bool {
    use vanish_contracts::OrchestrationV2AppThreadSettledOverride as Override;
    thread.settled_at.is_some() || thread.settled_override == Some(Override::Settled)
}

/// A side chat's unwatched copy of its parent's link (same `linkedAt`) is read only while the
/// parent's is.
fn is_idle_copy(
    conn: &Connection,
    thread: &OrchestrationV2AppThread,
    link: &ThreadPullRequestLink,
    depth: u32,
) -> Result<bool, Error> {
    if thread.lineage.side_chat != Some(true) || link.watch.is_some() || depth > 8 {
        return Ok(false);
    }
    let Some(parent_id) = &thread.lineage.parent_thread_id else {
        return Ok(false);
    };
    let Some(parent) = reads::thread(conn, parent_id)? else {
        return Ok(false);
    };
    let pull = pull_ref(link);
    let links = links_of(&parent);
    let original = links
        .iter()
        .find(|other| other.linked_at == link.linked_at && pull_ref(other) == pull);
    match original {
        Some(_) if is_settled(&parent) => Ok(true),
        Some(original) => is_idle_copy(conn, &parent, original, depth + 1),
        None => Ok(false),
    }
}

pub(super) fn threads(
    conn: &Connection,
    sql: &str,
    params: impl vanish_db::rusqlite::Params,
) -> Result<Vec<OrchestrationV2AppThread>, Error> {
    let mut statement = conn.prepare_cached(sql)?;
    let bodies = statement
        .query_map(params, |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    bodies
        .iter()
        .map(|body| {
            vanish_contracts::json::from_str(body).map_err(|error| Error::StoredRecord {
                table: "threads",
                cause: error.to_string(),
            })
        })
        .collect()
}

/// The threads whose pull requests are still read.
pub(super) fn active(conn: &Connection) -> Result<Vec<Chat>, Error> {
    threads(conn, ACTIVE, [])?
        .iter()
        .filter(|thread| !is_settled(thread))
        .map(|thread| Chat::of(conn, thread))
        .collect()
}

/// The links of settled threads to `pull`.
pub(super) fn settled_links(
    conn: &Connection,
    pull: &PullRef,
) -> Result<Vec<(ThreadId, ThreadPullRequestLink)>, Error> {
    links_to(conn, SETTLED, pull)
}

/// Whether some thread, an archived one too, has a link to `pull` of its own.
pub(crate) fn is_linked(conn: &Connection, pull: &PullRef) -> Result<bool, Error> {
    Ok(!links_to(conn, LINKING, pull)?.is_empty())
}

fn links_to(
    conn: &Connection,
    sql: &str,
    pull: &PullRef,
) -> Result<Vec<(ThreadId, ThreadPullRequestLink)>, Error> {
    let number = i64::try_from(pull.number).unwrap_or(i64::MAX);
    let threads = threads(conn, sql, params![number])?;
    Ok(threads
        .iter()
        .flat_map(|thread| {
            links_of(thread)
                .iter()
                .filter(|link| {
                    link.source != ThreadPullRequestLinkSource::StackDismissed
                        && pull_ref(link) == *pull
                })
                .map(|link| (thread.id.clone(), link.clone()))
                .collect::<Vec<_>>()
        })
        .collect())
}

pub(super) fn state(state: State) -> PullRequestState {
    match state {
        State::Open => PullRequestState::Open,
        State::Closed => PullRequestState::Closed,
        State::Merged => PullRequestState::Merged,
    }
}

/// What a thread keeps of a reading. GitHub briefly answers "unknown" after a push to the base:
/// what was known of an otherwise unchanged pull request then stays.
pub(super) fn snapshot(
    pull: &PullRequest,
    previous: Option<&ThreadPullRequestSnapshot>,
    now: DateTimeUtc,
) -> ThreadPullRequestSnapshot {
    let head_sha = pull
        .head_sha
        .as_ref()
        .filter(|_| pull.state == State::Open && vanish_github::repo::is_gitea(&pull.host));
    let mergeability = match pull.mergeability {
        Mergeability::Mergeable => PullRequestMergeability::Mergeable,
        Mergeability::Conflicting => PullRequestMergeability::Conflicting,
        Mergeability::Unknown => previous
            .filter(|previous| {
                pull.state == State::Open
                    && previous.state == PullRequestState::Open
                    && previous.head_sha.as_ref() == head_sha
                    && previous.updated_at.as_deref() == Some(pull.updated_at.as_str())
            })
            .and_then(|previous| previous.mergeability)
            .unwrap_or(PullRequestMergeability::Unknown),
    };
    ThreadPullRequestSnapshot {
        state: state(pull.state),
        title: pull.title.clone(),
        head_branch: pull.head_branch.clone(),
        head_sha: head_sha.cloned(),
        base_branch: pull.base_branch.clone(),
        is_draft: pull.is_draft,
        updated_at: Some(pull.updated_at.clone()),
        synced_at: now.to_string(),
        closed_at: Some(pull.closed_at.clone()),
        merged_at: Some(pull.merged_at.clone()),
        author: Some(pull.author.clone().map(|login| PullRequestActor {
            login,
            name: None,
            avatar_url: None,
        })),
        additions: None,
        deletions: None,
        changed_files: None,
        review_decision: Some(pull.review_decision.map(|decision| match decision {
            ReviewDecision::Approved => PullRequestReviewDecision::Approved,
            ReviewDecision::ChangesRequested => PullRequestReviewDecision::ChangesRequested,
            ReviewDecision::ReviewRequired => PullRequestReviewDecision::ReviewRequired,
        })),
        checks_state: Some(pull.checks_state.map(|checks| match checks {
            ChecksState::Passing => PullRequestChecksState::Passing,
            ChecksState::Failing => PullRequestChecksState::Failing,
            ChecksState::Pending => PullRequestChecksState::Pending,
        })),
        mergeability: Some(mergeability),
        rebase_required: None,
    }
}

/// A Gitea list never reports checks or a review decision. Keep them only
/// for the same commit, and leave an older unversioned reading intact until
/// the next full read. A full read with no checks still clears the badge.
pub(super) fn branch_snapshot(
    pull: &PullRequest,
    previous: Option<&ThreadPullRequestSnapshot>,
    now: DateTimeUtc,
) -> ThreadPullRequestSnapshot {
    let mut next = snapshot(pull, previous, now);
    if vanish_github::repo::is_gitea(&pull.host)
        && next.state == PullRequestState::Open
        && let Some(previous) = previous.filter(|known| known.state == PullRequestState::Open)
    {
        match (&previous.head_sha, &next.head_sha) {
            (Some(old), Some(new)) if old == new => {
                next.checks_state = previous.checks_state;
                next.review_decision = previous.review_decision;
            }
            (Some(_), Some(_)) => {}
            _ if previous.checks_state.flatten().is_some()
                || previous.review_decision.flatten().is_some() =>
            {
                return previous.clone();
            }
            _ => {}
        }
    }
    next
}

/// What a reading has for a chat that sleeps since `since` until its pull request changes: what
/// is new compared with `known`, and what others said since then. The first reading of an open
/// one only shows how it is.
pub(super) fn news(
    pull: &PullRequest,
    known: Option<&ThreadPullRequestSnapshot>,
    since: i64,
) -> Option<String> {
    let was_open = known.is_none_or(|known| known.state == PullRequestState::Open);
    let mut changes = Vec::new();
    match pull.state {
        State::Merged if was_open => changes.push("merged"),
        State::Closed if was_open => changes.push("closed"),
        State::Merged | State::Closed => {}
        State::Open => {
            changes.extend(said_since(&pull.remarks, since));
            let checks_were = known.map(|known| known.checks_state.flatten());
            match (pull.checks_state, checks_were) {
                (Some(ChecksState::Failing), Some(before))
                    if before != Some(PullRequestChecksState::Failing) =>
                {
                    changes.push("checks failed");
                }
                (Some(ChecksState::Passing), Some(before))
                    if before != Some(PullRequestChecksState::Passing) =>
                {
                    changes.push("checks passed");
                }
                _ => {}
            }
            if pull.mergeability == Mergeability::Conflicting
                && known.is_some_and(|known| {
                    known.mergeability != Some(PullRequestMergeability::Conflicting)
                })
            {
                changes.push("merge conflict");
            }
        }
    }
    (!changes.is_empty()).then(|| format!("#{}: {}", pull.number, changes.join(", ")))
}

/// Whether two readings say the same, whenever they were made. What is absent and what is null
/// mean the same, and so do the counts and pictures only older snapshots carry.
pub(super) fn says_the_same(
    left: &ThreadPullRequestSnapshot,
    right: &ThreadPullRequestSnapshot,
) -> bool {
    let plain = |snapshot: &ThreadPullRequestSnapshot| ThreadPullRequestSnapshot {
        synced_at: String::new(),
        closed_at: Some(snapshot.closed_at.clone().flatten()),
        merged_at: Some(snapshot.merged_at.clone().flatten()),
        author: Some(
            snapshot
                .author
                .clone()
                .flatten()
                .map(|author| PullRequestActor {
                    name: None,
                    avatar_url: None,
                    ..author
                }),
        ),
        additions: None,
        deletions: None,
        changed_files: None,
        review_decision: Some(snapshot.review_decision.flatten()),
        checks_state: Some(snapshot.checks_state.flatten()),
        rebase_required: None,
        ..snapshot.clone()
    };
    plain(left) == plain(right)
}

/// GitHub's own address of the pull request, when the link has another one.
pub(super) fn renamed_url(link: &ThreadPullRequestLink, pull: &PullRequest) -> Option<String> {
    (pull.url != link.url
        && PullRef::from_url(&pull.url).is_some_and(|found| found.number == link.number))
    .then(|| pull.url.clone())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::store::Store;
    use crate::testing::folder;
    use vanish_db::Database;

    #[test]
    fn gitea_discovery_cannot_clear_a_badge_or_wake_for_the_same_checks_twice() {
        let now = DateTimeUtc::from_epoch_millis(1000).unwrap();
        let mut full = PullRequest {
            host: "https://git.example/Code".into(),
            title: "Keep the last checks for the same commit".into(),
            number: 7,
            state: State::Open,
            head_branch: "feature".into(),
            base_branch: "main".into(),
            head_sha: Some("aaaaaaa".into()),
            updated_at: now.to_string(),
            checks_state: Some(ChecksState::Passing),
            mergeability: Mergeability::Conflicting,
            review_decision: Some(ReviewDecision::Approved),
            ..Default::default()
        };
        let list = PullRequest {
            mergeability: Mergeability::Unknown,
            checks_state: None,
            review_decision: None,
            ..full.clone()
        };
        let previous = snapshot(&full, None, now);
        let same = branch_snapshot(&list, Some(&previous), now);
        assert!(says_the_same(&previous, &same));
        assert_eq!(news(&full, Some(&same), 0), None);
        let cleared = snapshot(&list, Some(&previous), now);
        assert!(cleared.checks_state.flatten().is_none());

        // Two pushes can have the same timestamp and branch.
        let mut pushed = list.clone();
        pushed.head_sha = Some("bbbbbbb".into());
        let next = branch_snapshot(&pushed, Some(&previous), now);
        assert!(next.checks_state.flatten().is_none());
        assert!(next.review_decision.flatten().is_none());
        assert_eq!(next.mergeability, Some(PullRequestMergeability::Unknown));
        assert!(!says_the_same(&same, &next));

        let mut future = serde_json::json!(previous);
        assert_eq!(future["headSha"], "aaaaaaa");
        future["unknownField"] = serde_json::json!("old readers ignore extra keys");
        assert_eq!(
            serde_json::from_value::<ThreadPullRequestSnapshot>(future).unwrap(),
            previous
        );
        let mut old = serde_json::json!(previous);
        old.as_object_mut().unwrap().remove("headSha");
        let before: ThreadPullRequestSnapshot = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(serde_json::json!(before), old);
        assert_eq!(branch_snapshot(&list, Some(&before), now), before);
        full.host = "github.com".into();
        assert!(
            serde_json::json!(snapshot(&full, None, now))
                .get("headSha")
                .is_none()
        );
    }

    #[tokio::test]
    async fn every_read_uses_its_index() {
        let dir = folder().unwrap();
        let db = Database::open(dir.join("store.sqlite")).unwrap();
        let store = Store::open(db).await.unwrap();
        for (sql, index) in [
            (ACTIVE, "threads_pull_requests"),
            (SETTLED, "threads_pull_requests"),
            (LINKING, "threads_pull_requests"),
            (crate::pulls::branches::WITH_BRANCH, "threads_unsettled"),
        ] {
            let sql = sql.replace("?1", "'1'");
            let explain = format!("EXPLAIN QUERY PLAN {sql}");
            let plan: Vec<String> = store
                .read(move |conn| {
                    let mut statement = conn.prepare(&explain)?;
                    let steps = statement.query_map([], |row| row.get(3))?;
                    Ok(steps.collect::<Result<_, _>>()?)
                })
                .await
                .unwrap();
            assert!(plan[0].contains(index), "{sql}\n{plan:#?}");
            assert!(
                !plan.iter().any(|step| step.contains("TEMP B-TREE")),
                "{plan:#?}"
            );
        }
    }
}
