//! Which pull request a row names, and how a thread's pull requests stack up.

use std::cmp::Reverse;
use std::collections::HashSet;

use crate::ThreadShell;
use crate::contracts::pull::PullPage;
use crate::contracts::pull::chains::{Chain, Key, chains, is_open, key, key_of};
use crate::contracts::{
    DateTimeUtc, PullRequestChecksState as RemoteChecks, PullRequestState as Remote,
    ThreadLinkedPullRequest as Reference, ThreadPullRequestLink as Link,
    ThreadPullRequestLinkSource as Source, ThreadPullRequestSnapshot as Snapshot,
};

use super::model::{Millis, PullRequest, PullRequestState, PullRequests};

/// From a reference that names no host of its own.
fn key_of_reference(reference: &Reference) -> Key {
    match PullPage::parse(&reference.url) {
        Some(page) if page.number == reference.number => {
            key(&page.host, &page.repository, page.number)
        }
        _ => key("unknown", &reference.repository, reference.number),
    }
}

/// Match references from the branch to a saved link, including links on other page tabs.
pub(super) fn matching<'a>(
    reference: &Reference,
    links: impl Iterator<Item = &'a Link>,
) -> Option<&'a Link> {
    let mut candidates = links
        .filter(|link| link.number == reference.number)
        .peekable();
    candidates.peek()?;
    let key = key_of_reference(reference);
    candidates.find(|link| key_of(link) == key)
}

fn is_visible(link: &Link) -> bool {
    link.source != Source::StackDismissed
}

/// The thread's links, without those taken off its stack.
pub(crate) fn visible(shell: &ThreadShell) -> impl Iterator<Item = &Link> {
    shell
        .pull_requests
        .as_deref()
        .unwrap_or_default()
        .iter()
        .filter(|link| is_visible(link))
}

/// The pull request found for the thread's branch, unless someone took it off the thread.
pub(crate) fn of_branch(shell: &ThreadShell) -> Option<&Reference> {
    let branch = shell.branch_pull_request.as_ref()?.as_ref()?;
    let links = shell.pull_requests.as_deref().unwrap_or_default();
    let dismissed = matching(branch, links.iter().filter(|link| !is_visible(link)));
    dismissed.is_none().then_some(branch)
}

/// Whether the thread has a pull request that can still change.
pub(crate) fn has_unfinished(shell: &ThreadShell) -> bool {
    let mut links = visible(shell).peekable();
    if links.peek().is_some() {
        return links.any(is_open);
    }
    of_branch(shell).is_some_and(|branch| {
        let snapshot = branch.snapshot.as_ref();
        snapshot.is_none_or(|snapshot| snapshot.state == Remote::Open)
    })
}

/// Adds every pull request of a thread to a count.
pub(crate) fn collect(shell: &ThreadShell, keys: &mut HashSet<Key>) {
    let mut any = false;
    for link in visible(shell) {
        any = true;
        keys.insert(key_of(link));
    }
    if !any {
        let linked = shell.linked_pull_request.as_ref().and_then(Option::as_ref);
        if let Some(reference) = linked.or_else(|| of_branch(shell)) {
            keys.insert(key_of_reference(reference));
        }
    }
}

/// Whether a thread names this pull request.
pub(crate) fn is_about(shell: &ThreadShell, key: &Key) -> bool {
    let mut keys = HashSet::new();
    collect(shell, &mut keys);
    keys.contains(key)
}

/// What a row shows of its thread's pull requests.
pub(crate) fn of_thread(shell: &ThreadShell) -> PullRequests {
    let raw = shell.pull_requests.as_deref().unwrap_or_default();
    if raw.is_empty() {
        return of_branch(shell).map_or_else(PullRequests::default, |branch| PullRequests {
            shown: Some(PullRequest {
                number: branch.number,
                url: branch.url.clone(),
            }),
            count: 1,
            state: state_of(branch.snapshot.as_ref()),
            checks: checks_of(branch.snapshot.as_ref()),
        });
    }
    let links: Vec<&Link> = raw.iter().filter(|link| is_visible(link)).collect();
    let Some(current) = current(&links) else {
        return of_branch(shell).map_or_else(PullRequests::default, |branch| PullRequests {
            shown: Some(PullRequest {
                number: branch.number,
                url: branch.url.clone(),
            }),
            count: 1,
            state: state_of(branch.snapshot.as_ref()),
            checks: checks_of(branch.snapshot.as_ref()),
        });
    };
    PullRequests {
        shown: Some(PullRequest {
            number: current.number,
            url: current.url.clone(),
        }),
        count: u32::try_from(links.len()).unwrap_or(u32::MAX),
        state: overall_state(&links),
        checks: link_checks(current),
    }
}

/// The outcome of a pull request's checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checks {
    Passing,
    Failing,
    Pending,
}

/// The pull request a thread is about, for wherever only one fits.
#[derive(Debug, Clone, PartialEq)]
pub struct ThreadPullRequest {
    pub shown: PullRequest,
    pub state: PullRequestState,
    /// None while nobody read them, or when the repository has none.
    pub checks: Option<Checks>,
}

/// The checks a server last read, without watching them.
fn checks_of(snapshot: Option<&Snapshot>) -> Option<Checks> {
    Some(match snapshot?.checks_state.flatten()? {
        RemoteChecks::Passing => Checks::Passing,
        RemoteChecks::Failing => Checks::Failing,
        RemoteChecks::Pending => Checks::Pending,
    })
}

/// The checks of a link: what its watch says, or else what the server last read.
pub(super) fn link_checks(link: &Link) -> Option<Checks> {
    match &link.watch {
        Some(watch) if !watch.failed_checks.is_empty() => Some(Checks::Failing),
        Some(watch) if watch.passed => Some(Checks::Passing),
        // Not pending and not passed: the repository has none.
        Some(watch) => (watch.checks_pending != Some(false)).then_some(Checks::Pending),
        None => checks_of(link.snapshot.as_ref()),
    }
}

fn of_link(link: &Link) -> ThreadPullRequest {
    ThreadPullRequest {
        shown: PullRequest {
            number: link.number,
            url: link.url.clone(),
        },
        state: state_of(link.snapshot.as_ref()),
        checks: link_checks(link),
    }
}

fn of_reference(reference: &Reference) -> ThreadPullRequest {
    let snapshot = reference.snapshot.as_ref();
    ThreadPullRequest {
        shown: PullRequest {
            number: reference.number,
            url: reference.url.clone(),
        },
        state: state_of(snapshot),
        checks: checks_of(snapshot),
    }
}

#[must_use]
pub fn pull_request(shell: &ThreadShell) -> Option<ThreadPullRequest> {
    let links: Vec<&Link> = visible(shell).collect();
    let linked = current(&links).map(of_link);
    linked.or_else(|| of_branch(shell).map(of_reference))
}

/// A pull request in the full list of a thread.
#[derive(Debug, Clone, PartialEq)]
pub struct ListedPullRequest {
    pub pull_request: ThreadPullRequest,
    /// None until a server read it.
    pub title: Option<String>,
    /// The server tells the thread what happens to it.
    pub watched: bool,
    /// Host and repository of its link; none for one that only belongs to the thread's branch.
    pub link: Option<(String, String)>,
}

fn title_of(snapshot: Option<&Snapshot>) -> Option<String> {
    let title = snapshot?.title.trim();
    (!title.is_empty()).then(|| title.to_owned())
}

/// Every pull request of a thread: the one it is about, then stack by stack, the last changed
/// first and each from its top.
#[must_use]
pub fn pull_requests(shell: &ThreadShell) -> Vec<ListedPullRequest> {
    let links: Vec<&Link> = visible(shell).collect();
    let mut chains = chains(&links);
    let Some(current) = only_open(&links).or_else(|| current_in(&links, &chains)) else {
        let branch = of_branch(shell).map(|branch| ListedPullRequest {
            pull_request: of_reference(branch),
            title: title_of(branch.snapshot.as_ref()),
            watched: false,
            link: None,
        });
        return branch.into_iter().collect();
    };
    chains
        .sort_by_key(|chain| Reverse(chain.layers.iter().map(|(link, _)| updated_at(link)).max()));
    let mut seen = HashSet::new();
    std::iter::once(current)
        .chain(chains.iter().flat_map(|chain| from_top(&chain.layers)))
        .filter(|link| seen.insert(key_of(link)))
        .map(|link| ListedPullRequest {
            pull_request: of_link(link),
            title: title_of(link.snapshot.as_ref()),
            watched: link.watch.is_some() && is_open(link),
            link: Some((link.host.clone(), link.repository.clone())),
        })
        .collect()
}

/// The state a server last read; what is not known yet counts as open.
pub(crate) fn state_of(snapshot: Option<&Snapshot>) -> PullRequestState {
    match snapshot {
        Some(snapshot) => match snapshot.state {
            Remote::Merged => PullRequestState::Merged,
            Remote::Closed => PullRequestState::Closed,
            Remote::Open if snapshot.is_draft => PullRequestState::Draft,
            Remote::Open => PullRequestState::Open,
        },
        None => PullRequestState::Open,
    }
}

fn overall_state(links: &[&Link]) -> PullRequestState {
    let all = |state| {
        links
            .iter()
            .all(|link| state_of(link.snapshot.as_ref()) == state)
    };
    if all(PullRequestState::Draft) {
        PullRequestState::Draft
    } else if links.iter().any(|link| is_open(link)) {
        PullRequestState::Open
    } else if all(PullRequestState::Merged) {
        PullRequestState::Merged
    } else {
        PullRequestState::Closed
    }
}

fn parse(at: &str) -> Option<Millis> {
    DateTimeUtc::parse(at).map(DateTimeUtc::epoch_millis)
}

/// The one a thread is about: its open one, the top of its open stack, or else the last changed.
fn current<'a>(links: &[&'a Link]) -> Option<&'a Link> {
    if links.len() < 2 {
        return links.first().copied();
    }
    only_open(links).or_else(|| current_in(links, &chains(links)))
}

fn only_open<'a>(links: &[&'a Link]) -> Option<&'a Link> {
    let mut open = links.iter().copied().filter(|link| is_open(link));
    let first = open.next()?;
    open.next().is_none().then_some(first)
}

fn current_in<'a>(links: &[&'a Link], chains: &[Chain<'a>]) -> Option<&'a Link> {
    // The chain linked last leads; the first of equals. Within a chain the last of
    // equally deep layers comes first, just as in from_top.
    let leading = chains
        .iter()
        .rev()
        .filter_map(|chain| {
            let open = chain.layers.iter().filter(|(link, _)| is_open(link));
            let linked = open
                .clone()
                .map(|(link, _)| parse(&link.linked_at).unwrap_or(0))
                .max()?;
            let (top, _) = open.max_by_key(|(_, depth)| *depth)?;
            Some((linked, *top))
        })
        .max_by_key(|(linked, _)| *linked);
    if let Some((_, top)) = leading {
        return Some(top);
    }
    if let [chain] = chains {
        return chain
            .layers
            .iter()
            .max_by_key(|(_, depth)| *depth)
            .map(|(link, _)| *link);
    }
    links
        .iter()
        .copied()
        .rev()
        .max_by_key(|link| updated_at(link))
}

pub(crate) fn updated_at(link: &Link) -> Millis {
    let updated = link
        .snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.updated_at.as_deref());
    parse(updated.unwrap_or(&link.linked_at)).unwrap_or(0)
}

/// A link and how far above the base of its chain it lies.
type Layer<'a> = (&'a Link, usize);

fn from_top<'a>(chain: &[Layer<'a>]) -> impl Iterator<Item = &'a Link> {
    let mut layers: Vec<(usize, Layer)> = chain.iter().copied().enumerate().collect();
    layers.sort_by_key(|(at, (_, depth))| Reverse((*depth, *at)));
    layers.into_iter().map(|(_, (link, _))| link)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::super::sample::home;
    use super::*;

    fn link(number: u64, state: &str, watch: &Value) -> Value {
        json!({
            "host": "github.com", "repository": "a/b", "number": number,
            "url": format!("https://github.com/a/b/pull/{number}"),
            "source": "agent", "linkedAt": format!("2026-01-0{number}T00:00:00.000Z"),
            "snapshot": {
                "state": state, "title": "Title", "headBranch": format!("branch-{number}"),
                "baseBranch": "main", "isDraft": false, "updatedAt": null,
                "syncedAt": "2026-01-09T00:00:00.000Z",
            },
            "stack": null, "watch": watch,
        })
    }

    fn watch(failed: &[&str], passed: bool) -> Value {
        json!({
            "startedAt": "2026-01-01T00:00:00.000Z", "headSha": null, "failedChecks": failed,
            "passed": passed, "remarksThrough": "2026-01-01T00:00:00.000Z", "remarkIds": [],
            "conflicting": false, "wakes": 0,
        })
    }

    fn of(links: &[Value]) -> Option<(u64, PullRequestState, Option<Checks>)> {
        let mut server = home(&[("one", json!({ "pullRequests": links }))]);
        let threads = std::mem::take(&mut server.chats.threads);
        let shell = threads.values().next()?;
        let found = pull_request(shell)?;
        assert_eq!(of_thread(shell).checks, found.checks);
        Some((found.shown.number, found.state, found.checks))
    }

    #[test]
    fn dismissing_a_branch_link_only_affects_the_same_instance() {
        let host = "https://git.example:3080/Code";
        let branch = json!({
            "projectId": "app", "repository": "A/B", "number": 1,
            "url": format!("{host}/A/B/pulls/1/files#diff"),
        });
        for (root, dismissed) in [
            (host, true),
            ("https://git.example:3080/Code/", true),
            ("https://git.example:3080/code", false),
            ("http://git.example:3080/Code", false),
            ("https://git.example:3081/Code", false),
        ] {
            let mut gone = link(1, "open", &Value::Null);
            gone["host"] = root.into();
            gone["source"] = "stack-dismissed".into();
            gone["url"] = format!("{root}/a/b/pulls/1").into();
            let server = home(&[(
                "one",
                json!({
                    "branchPullRequest": branch, "pullRequests": [gone]
                }),
            )]);
            let shell = server
                .chats
                .threads
                .values()
                .next()
                .expect("the thread is there");
            assert_eq!(of_branch(shell).is_none(), dismissed, "{root}");
            assert_eq!(is_about(shell, &key(host, "a/b", 1)), !dismissed);
        }
    }

    #[test]
    fn a_card_lists_the_current_one_first_and_each_once() {
        let listed = |links: &[Value]| -> Vec<(u64, bool)> {
            let mut server = home(&[("one", json!({ "pullRequests": links }))]);
            let threads = std::mem::take(&mut server.chats.threads);
            let shell = threads.values().next().expect("the thread is there");
            let found = pull_requests(shell).into_iter();
            found
                .map(|one| (one.pull_request.shown.number, one.watched))
                .collect()
        };
        let none = Value::Null;
        assert_eq!(listed(&[]), []);
        let mut left = link(2, "open", &none);
        let mut right = link(3, "open", &none);
        for child in [&mut left, &mut right] {
            child["snapshot"]["baseBranch"] = "branch-1".into();
        }
        let mut equal = link(4, "open", &none);
        equal["linkedAt"] = right["linkedAt"].clone();
        assert_eq!(
            listed(&[link(1, "open", &none), left, right, equal]),
            [(3, false), (2, false), (1, false), (4, false)]
        );
        assert_eq!(
            listed(&[
                link(1, "merged", &none),
                link(2, "open", &watch(&[], false)),
                link(3, "merged", &watch(&[], true)),
                link(3, "merged", &none),
            ]),
            [(2, true), (3, false), (1, false)]
        );
    }

    #[test]
    fn a_title_names_the_open_one_and_what_its_checks_say() {
        use PullRequestState::{Merged, Open};
        let none = Value::Null;
        assert_eq!(of(&[]), None);
        assert_eq!(
            of(&[
                link(1, "merged", &none),
                link(2, "closed", &none),
                link(3, "open", &none)
            ]),
            Some((3, Open, None))
        );
        assert_eq!(
            of(&[link(1, "merged", &watch(&[], true))]),
            Some((1, Merged, Some(Checks::Passing)))
        );
        assert_eq!(
            of(&[link(1, "open", &watch(&["lint"], false))]),
            Some((1, Open, Some(Checks::Failing)))
        );
        assert_eq!(
            of(&[link(1, "open", &watch(&[], false))]),
            Some((1, Open, Some(Checks::Pending)))
        );
    }
}
