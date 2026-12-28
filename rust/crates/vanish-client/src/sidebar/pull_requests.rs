//! Which pull request a row names, and how a thread's pull requests stack up.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use crate::ThreadShell;
use crate::contracts::pull::PullPage;
use crate::contracts::{
    DateTimeUtc, PullRequestChecksState as RemoteChecks, PullRequestState as Remote,
    ThreadLinkedPullRequest as Reference, ThreadPullRequestLink as Link,
    ThreadPullRequestLinkSource as Source, ThreadPullRequestSnapshot as Snapshot,
};

use super::model::{Millis, PullRequest, PullRequestState, PullRequests};

/// Repository names are case insensitive. Gitea installation paths are case sensitive.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Key {
    /// `host/owner/name`.
    repository: String,
    number: u64,
}

impl Key {
    pub(crate) fn new(host: &str, repository: &str, number: u64) -> Self {
        let mut key = String::with_capacity(host.len() + repository.len() + 1);
        key.push_str(host.trim());
        if !host.contains("://") {
            key.make_ascii_lowercase();
        }
        key.push('/');
        key.extend(repository.trim().chars().flat_map(char::to_lowercase));
        Self {
            repository: key,
            number,
        }
    }

    fn of(link: &Link) -> Self {
        Self::new(&link.host, &link.repository, link.number)
    }

    /// From a reference that names no host of its own.
    fn of_reference(reference: &Reference) -> Self {
        match PullPage::parse(&reference.url) {
            Some(page) if page.number == reference.number => {
                Self::new(&page.host, &page.repository, page.number)
            }
            _ => Self::new("unknown", &reference.repository, reference.number),
        }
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
    let key = Key::of_reference(reference);
    candidates.find(|link| Key::of(link) == key)
}

fn is_visible(link: &Link) -> bool {
    link.source != Source::StackDismissed
}

fn is_open(link: &Link) -> bool {
    link.snapshot
        .as_ref()
        .is_none_or(|snapshot| snapshot.state == Remote::Open)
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
        keys.insert(Key::of(link));
    }
    if !any {
        let linked = shell.linked_pull_request.as_ref().and_then(Option::as_ref);
        if let Some(reference) = linked.or_else(|| of_branch(shell)) {
            keys.insert(Key::of_reference(reference));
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
    let Some(current) = current(&links) else {
        let branch = of_branch(shell).map(|branch| ListedPullRequest {
            pull_request: of_reference(branch),
            title: title_of(branch.snapshot.as_ref()),
            watched: false,
            link: None,
        });
        return branch.into_iter().collect();
    };
    let mut chains = chains(&links);
    chains.sort_by_key(|chain| Reverse(chain.iter().map(|(link, _)| updated_at(link)).max()));
    let mut seen = HashSet::new();
    std::iter::once(current)
        .chain(chains.iter().flat_map(|chain| from_top(chain)))
        .filter(|link| seen.insert(Key::of(link)))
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
pub(crate) fn current<'a>(links: &[&'a Link]) -> Option<&'a Link> {
    let mut open = links.iter().copied().filter(|link| is_open(link));
    let first_open = open.next();
    if first_open.is_some() && open.next().is_none() {
        return first_open;
    }
    if links.len() < 2 {
        return links.first().copied();
    }
    let chains = chains(links);
    if first_open.is_some() {
        // The chain linked last leads; the first of equals.
        return chains
            .iter()
            .filter_map(|chain| {
                let open: Vec<&Link> = from_top(chain).filter(|link| is_open(link)).collect();
                let linked = open
                    .iter()
                    .map(|link| parse(&link.linked_at).unwrap_or(0))
                    .max()?;
                Some((linked, open[0]))
            })
            .rev()
            .max_by_key(|(linked, _)| *linked)
            .map(|(_, link)| link);
    }
    if let [chain] = chains.as_slice() {
        return from_top(chain).next();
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

/// The stacks among visible links: GitHub's own, and those their branches show.
fn chains<'a>(links: &[&'a Link]) -> Vec<Vec<Layer<'a>>> {
    let mut chains: Vec<Vec<Layer>> = Vec::new();
    let mut placed: HashSet<Key> = HashSet::new();
    let mut stacks: Vec<((String, &str), Vec<&Link>)> = Vec::new();
    for link in links {
        let Some(stack) = &link.stack else { continue };
        let key = (Key::of(link).repository, stack.id.as_str());
        match stacks.iter_mut().find(|(other, _)| *other == key) {
            Some((_, members)) => members.push(link),
            None => stacks.push((key, vec![link])),
        }
    }
    for (_, mut members) in stacks {
        // A saved snapshot can lag behind newer members of its stack: the fullest one counts.
        let numbers: HashSet<u64> = members.iter().map(|member| member.number).collect();
        let layers = members
            .iter()
            .filter_map(|member| member.stack.as_ref())
            .map(|stack| &stack.layers)
            .rev()
            .max_by_key(|layers| {
                let known = layers
                    .iter()
                    .filter(|layer| numbers.contains(&layer.number))
                    .count();
                (known, layers.len())
            });
        members.sort_by_key(|member| {
            layers
                .and_then(|layers| {
                    layers
                        .iter()
                        .rposition(|layer| layer.number == member.number)
                })
                .unwrap_or(usize::MAX)
        });
        placed.extend(members.iter().map(|member| Key::of(member)));
        chains.push(
            members
                .into_iter()
                .enumerate()
                .map(|(depth, link)| (link, depth))
                .collect(),
        );
    }
    let remaining: Vec<(&Link, Key)> = links
        .iter()
        .map(|link| (*link, Key::of(link)))
        .filter(|(_, key)| !placed.contains(key))
        .collect();
    let mut heads: HashMap<(&str, &str), Vec<usize>> = HashMap::new();
    for (at, (link, key)) in remaining.iter().enumerate() {
        if let Some(snapshot) = &link.snapshot {
            heads
                .entry((&key.repository, &snapshot.head_branch))
                .or_default()
                .push(at);
        }
    }
    let parent_of = |at: usize| {
        let (link, key) = &remaining[at];
        let snapshot = link.snapshot.as_ref()?;
        let candidates = heads.get(&(key.repository.as_str(), snapshot.base_branch.as_str()))?;
        // A reopened branch keeps its closed and merged ones; its single open one is the parent.
        let mut open = candidates.iter().filter(|at| is_open(remaining[**at].0));
        let parent = match candidates.as_slice() {
            [only] => *only,
            _ => *open.next().filter(|_| open.next().is_none())?,
        };
        (parent != at && !landed_before_linked(link, remaining[parent].0)).then_some(parent)
    };
    let parents: Vec<Option<usize>> = (0..remaining.len()).map(parent_of).collect();
    let mut children: HashMap<&Key, Vec<usize>> = HashMap::new();
    for (at, parent) in parents.iter().enumerate() {
        if let Some(parent) = parent {
            children.entry(&remaining[*parent].1).or_default().push(at);
        }
    }
    for base in (0..remaining.len()).filter(|at| parents[*at].is_none()) {
        let mut chain = Vec::new();
        let mut pending = vec![(base, 0)];
        while let Some((at, depth)) = pending.pop() {
            let (link, key) = &remaining[at];
            // Two links can name the same pull request; its children count once.
            if !placed.insert(key.clone()) {
                continue;
            }
            chain.push((*link, depth));
            let above = children.get(key).map_or(&[][..], Vec::as_slice);
            pending.extend(above.iter().rev().map(|child| (*child, depth + 1)));
        }
        if !chain.is_empty() {
            chains.push(chain);
        }
    }
    // Links in a circle have no base; each stands alone.
    for (link, key) in &remaining {
        if !placed.contains(key) {
            chains.push(vec![(*link, 0)]);
        }
    }
    chains
}

/// One that landed on a branch before the pull request from that branch was linked does not lie
/// on top of it.
fn landed_before_linked(link: &Link, parent: &Link) -> bool {
    let Some(snapshot) = &link.snapshot else {
        return false;
    };
    if snapshot.state == Remote::Open {
        return false;
    }
    let at = |at: &Option<Option<String>>| at.clone().flatten();
    let landed = at(&snapshot.merged_at)
        .or_else(|| at(&snapshot.closed_at))
        .and_then(|at| parse(&at));
    matches!((landed, parse(&parent.linked_at)), (Some(landed), Some(linked)) if landed < linked)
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
            assert_eq!(is_about(shell, &Key::new(host, "a/b", 1)), !dismissed);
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
