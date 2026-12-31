//! Which pull requests are read, and when next. Everything here is found again from the threads
//! after a restart; what is lost is only when they were last read.

use std::collections::{HashMap, HashSet};

use vanish_contracts::{
    ThreadId, ThreadLinkedPullRequest, ThreadPullRequestLink, ThreadPullRequestSnapshot,
};
use vanish_github::pull::PullRef;
use vanish_github::watch::Seen;

use super::PullRequests;
use super::due::{self, Backoff, FRESH, SLOW};
use super::links::Chat;
use super::watches::{Target, WatchKey};
use crate::streams::Live;

/// What the last reads of one pull request found.
#[derive(Default)]
struct Memory {
    /// Somebody wants to know now, whatever the intervals say.
    asked: bool,
    /// GitHub does not have it, or this server cannot ask.
    missing: bool,
    read_at: Option<i64>,
    /// The last read, also a failed one.
    tried_at: Option<i64>,
    backoff: Option<Backoff>,
    /// What the last full read saw, and for which watches.
    seen: Option<(Seen, HashSet<WatchKey>)>,
    /// Full reads for the watches that failed in a row.
    failures: u32,
}

/// Who wants to know about a pull request, and how often in milliseconds.
#[derive(Default)]
struct Need {
    /// A recently closed Gitea pull request may have reopened while nobody looked.
    check_on_open: bool,
    linked: Option<i64>,
    watched: Option<i64>,
    followed: bool,
}

fn sooner(at: &mut Option<i64>, other: i64) {
    *at = Some(at.map_or(other, |at| at.min(other)));
}

/// A chat that sleeps until the pull request changes.
pub(super) struct Sleeper {
    pub thread_id: ThreadId,
    /// In milliseconds.
    pub since: i64,
    /// What the chat has of it.
    pub known: Option<ThreadPullRequestSnapshot>,
}

/// One pull request to read, with everything the reading is for.
pub(super) struct Work {
    pub pull: PullRef,
    pub asked: bool,
    pub links: Vec<(ThreadId, ThreadPullRequestLink)>,
    pub branches: Vec<(ThreadId, ThreadLinkedPullRequest)>,
    pub watches: Vec<Target>,
    pub sleepers: Vec<Sleeper>,
    /// Absent when a watch joined since.
    pub seen: Option<(Seen, HashSet<WatchKey>)>,
    pub failures: u32,
}

impl Work {
    /// A view or workflow can go away while an earlier batch is being read.
    pub(super) fn wanted(&self, live: &Live, followed: impl FnOnce(&PullRef) -> bool) -> bool {
        !self.pull.is_gitea()
            || !self.watches.is_empty()
            || !self.sleepers.is_empty()
            || self.links.iter().any(|(id, _)| live.viewers(id) > 0)
            || self.branches.iter().any(|(id, _)| live.viewers(id) > 0)
            || followed(&self.pull)
    }
}

pub(super) enum Answer {
    Read,
    Missing,
    Failed,
    /// The host answers nothing before this time.
    Paused(i64),
}

pub(super) struct Outcome {
    pub pull: PullRef,
    pub asked: bool,
    pub answer: Answer,
    pub seen: Option<(Seen, HashSet<WatchKey>)>,
    pub failures: u32,
}

/// What there is to do.
pub(super) enum Due {
    Now(Vec<Work>),
    At(i64),
    /// Nothing is linked and open, watched or waited for.
    Never,
}

pub(super) struct Tracker {
    /// Where the grid of the reads starts.
    base: i64,
    pub chats: Vec<Chat>,
    targets: Vec<Target>,
    pulls: HashMap<PullRef, Memory>,
    /// Hosts that wait for their limit to reset.
    paused: HashMap<String, i64>,
}

impl Tracker {
    pub(super) fn new(now: i64) -> Self {
        Self {
            base: now,
            chats: Vec::new(),
            targets: Vec::new(),
            pulls: HashMap::new(),
            paused: HashMap::new(),
        }
    }

    /// Reads `pull` as soon as its host answers.
    pub(super) fn ask(&mut self, pull: &PullRef, now: i64) {
        let memory = self.pulls.entry(pull.clone()).or_default();
        memory.asked = true;
        memory.backoff = memory.backoff.map(|backoff| backoff.asked(now));
    }

    /// The threads as they are stored now. New links, new watches and those whose answer a push
    /// took back are read at once. Returns the watches that must end.
    pub(super) fn replace(&mut self, chats: Vec<Chat>, now: i64) -> Vec<Target> {
        let (targets, ending) = PullRequests::targets(&chats);
        let mut ask = Vec::new();
        let answers: HashMap<WatchKey, (Option<bool>, Option<String>)> = self
            .targets
            .iter()
            .map(|target| {
                let watch = &target.watch;
                (
                    target.key(),
                    (watch.checks_pending, watch.pushed_at.clone()),
                )
            })
            .collect();
        for target in &targets {
            let watch = &target.watch;
            let news = match answers.get(&target.key()) {
                None => true,
                Some((pending, pushed_at)) => {
                    watch.checks_pending.is_none()
                        && (pending.is_some() || *pushed_at != watch.pushed_at)
                }
            };
            if news {
                ask.push(target.pull.clone());
            }
        }
        let known: HashSet<(&ThreadId, &PullRef, &str)> = self
            .chats
            .iter()
            .flat_map(|chat| {
                chat.links
                    .iter()
                    .map(|linked| (&chat.id, &linked.pull, linked.link.linked_at.as_str()))
            })
            .collect();
        for chat in &chats {
            for linked in chat.links.iter().filter(|linked| !linked.idle) {
                let missing = self
                    .pulls
                    .get(&linked.pull)
                    .is_some_and(|memory| memory.missing);
                if linked.link.snapshot.is_none()
                    && !missing
                    && !known.contains(&(&chat.id, &linked.pull, linked.link.linked_at.as_str()))
                {
                    ask.push(linked.pull.clone());
                }
            }
        }
        self.chats = chats;
        self.targets = targets;
        for pull in ask {
            self.ask(&pull, now);
        }
        ending
    }

    /// Somebody came to look: reads again what no interval covers.
    pub(super) fn look(&mut self, now: i64) {
        let mut ask = Vec::new();
        for chat in &self.chats {
            let links = chat.links.iter().filter(|link| !link.idle);
            let links = links.map(|link| (&link.pull, link.link.snapshot.as_ref()));
            let branch = chat.branch.iter();
            let branch = branch.map(|(pull, reference)| (pull, reference.snapshot.as_ref()));
            for (pull, snapshot) in links.chain(branch) {
                let memory = self.pulls.get(pull);
                let is_old = memory
                    .and_then(|memory| memory.tried_at)
                    .is_none_or(|at| now - at >= SLOW);
                let is_missing = memory.is_some_and(|memory| memory.missing);
                let may_reopen = snapshot.is_some_and(|known| due::may_reopen(known, now));
                if is_old && (is_missing || may_reopen) {
                    ask.push(pull.clone());
                }
            }
        }
        for pull in ask {
            self.ask(&pull, now);
        }
    }

    /// Whether checks of a watched pull request run.
    pub(super) fn checks_running(&self) -> bool {
        self.targets.iter().any(|target| {
            // A stored pending check can outlive the account or the connection.
            target.watch.checks_pending == Some(true)
                && !(target.pull.is_gitea()
                    && self.pulls.get(&target.pull).is_some_and(|memory| {
                        memory.missing || memory.backoff.is_some_and(Backoff::repeated)
                    }))
        })
    }

    fn needs(
        &self,
        now: i64,
        looking: bool,
        followed: &HashSet<PullRef>,
        live: &Live,
    ) -> HashMap<PullRef, Need> {
        let mut needs: HashMap<PullRef, Need> = HashMap::new();
        let mut linked =
            |pull: &PullRef, snapshot: Option<&ThreadPullRequestSnapshot>, chat: &Chat| {
                if pull.is_gitea() {
                    if chat.asleep_since.is_none() && live.viewers(&chat.id) == 0 {
                        return;
                    }
                    // A manual refresh or a look can request a reading even without an interval.
                    let need = needs.entry(pull.clone()).or_default();
                    need.check_on_open |= snapshot.is_some_and(|known| due::may_reopen(known, now));
                }
                if let Some(every) = due::linked(snapshot, now) {
                    // Nobody sees the badge now; a look makes up for it.
                    let every = if looking { every } else { every.max(SLOW) };
                    sooner(&mut needs.entry(pull.clone()).or_default().linked, every);
                }
            };
        for chat in &self.chats {
            for link in &chat.links {
                if !link.idle || link.pull.is_gitea() {
                    linked(&link.pull, link.link.snapshot.as_ref(), chat);
                }
            }
            if let Some((pull, reference)) = &chat.branch {
                linked(pull, reference.snapshot.as_ref(), chat);
            }
        }
        for target in &self.targets {
            let need = needs.entry(target.pull.clone()).or_default();
            sooner(&mut need.watched, due::watched(&target.watch));
        }
        for pull in followed {
            needs.entry(pull.clone()).or_default().followed = true;
        }
        needs
    }

    fn due_at(&self, pull: &PullRef, need: &Need, now: i64) -> Option<i64> {
        let fresh = Memory::default();
        let memory = self.pulls.get(pull).unwrap_or(&fresh);
        let mut at = None;
        if memory.asked {
            sooner(&mut at, memory.backoff.map_or(now, |backoff| backoff.until));
        }
        if let Some(every) = need.linked.filter(|_| !memory.missing) {
            let next = memory
                .read_at
                .map_or(now, |read_at| due::next(self.base, read_at, every));
            let until = memory.backoff.map_or(next, |backoff| backoff.until);
            sooner(&mut at, next.max(until));
        }
        // A missing installation or account ends a watch after repeated attempts.
        // Back off a Gitea outage without giving up on the watch.
        for every in need
            .watched
            .into_iter()
            .chain(need.followed.then_some(FRESH))
        {
            let next = memory
                .tried_at
                .map_or(now, |tried_at| due::next(self.base, tried_at, every));
            let next = if pull.is_gitea() {
                memory
                    .backoff
                    .map_or(next, |backoff| next.max(backoff.until))
            } else {
                next
            };
            sooner(&mut at, next);
        }
        let paused = self.paused.get(&pull.host).copied().unwrap_or(i64::MIN);
        at.map(|at| at.max(paused))
    }

    /// What is due now, or when something is next.
    pub(super) fn due(
        &mut self,
        now: i64,
        looking: bool,
        followed: &HashSet<PullRef>,
        live: &Live,
    ) -> Due {
        self.paused.retain(|_, until| *until > now);
        let mut needs = self.needs(now, looking, followed, live);
        for (pull, need) in &needs {
            if need.check_on_open && !self.pulls.contains_key(pull) {
                self.ask(pull, now);
            }
        }
        // What nobody names any more is forgotten.
        self.pulls
            .retain(|pull, memory| (memory.asked && !pull.is_gitea()) || needs.contains_key(pull));
        for (pull, memory) in &self.pulls {
            if memory.asked {
                needs.entry(pull.clone()).or_default();
            }
        }
        let mut next: Option<i64> = None;
        let mut now_due = Vec::new();
        for (pull, need) in &needs {
            match self.due_at(pull, need, now) {
                Some(at) if at <= now => now_due.push(pull.clone()),
                Some(at) => sooner(&mut next, at),
                None => {}
            }
        }
        if now_due.is_empty() {
            return next.map_or(Due::Never, Due::At);
        }
        // Together with their neighbours in the answer and in the log.
        now_due.sort_by(|a, b| {
            (&a.host, &a.repository, a.number).cmp(&(&b.host, &b.repository, b.number))
        });
        Due::Now(now_due.into_iter().map(|pull| self.work(pull)).collect())
    }

    fn work(&mut self, pull: PullRef) -> Work {
        let watches: Vec<Target> = self
            .targets
            .iter()
            .filter(|target| target.pull == pull)
            .cloned()
            .collect();
        let links = self
            .chats
            .iter()
            .flat_map(|chat| {
                chat.links
                    .iter()
                    .filter(|linked| linked.pull == pull)
                    .map(|linked| (chat.id.clone(), linked.link.clone()))
            })
            .collect();
        let branches = self
            .chats
            .iter()
            .filter_map(|chat| {
                let (branch, reference) = chat.branch.as_ref()?;
                (*branch == pull).then(|| (chat.id.clone(), reference.clone()))
            })
            .collect();
        let sleepers = self
            .chats
            .iter()
            .filter_map(|chat| {
                let since = chat.asleep_since?;
                let link = chat.links.iter().find(|linked| linked.pull == pull);
                let known = match (link, &chat.branch) {
                    (Some(linked), _) => &linked.link.snapshot,
                    (None, Some((branch, reference))) if *branch == pull => &reference.snapshot,
                    _ => return None,
                };
                Some(Sleeper {
                    thread_id: chat.id.clone(),
                    since,
                    known: known.clone(),
                })
            })
            .collect();
        let memory = self.pulls.entry(pull.clone()).or_default();
        let covered = memory
            .seen
            .as_ref()
            .is_some_and(|(_, keys)| watches.iter().all(|target| keys.contains(&target.key())));
        Work {
            pull,
            asked: std::mem::take(&mut memory.asked),
            links,
            branches,
            watches,
            sleepers,
            seen: memory.seen.take().filter(|_| covered),
            failures: memory.failures,
        }
    }

    /// Takes in what a pass that started at `started` found.
    pub(super) fn merge(&mut self, started: i64, now: i64, outcomes: Vec<Outcome>) {
        for outcome in outcomes {
            let memory = self.pulls.entry(outcome.pull.clone()).or_default();
            memory.seen = outcome.seen;
            memory.failures = outcome.failures;
            memory.tried_at = Some(started);
            match outcome.answer {
                Answer::Read => {
                    memory.read_at = Some(started);
                    memory.missing = false;
                    memory.backoff = None;
                }
                Answer::Missing => {
                    memory.read_at = Some(started);
                    memory.missing = true;
                    memory.backoff = None;
                }
                Answer::Failed => {
                    memory.asked |= outcome.asked;
                    memory.backoff = Some(Backoff::after(memory.backoff, now));
                }
                Answer::Paused(until) => {
                    memory.asked |= outcome.asked;
                    let paused = self.paused.entry(outcome.pull.host).or_insert(until);
                    *paused = (*paused).max(until);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::pulls::links::Linked;
    use serde_json::json;

    const FORGE: &str = "https://forge.example/Team";

    fn linked(id: &str, host: &str, number: u64) -> Chat {
        let pull = PullRef::new(host, "o/r", number);
        let link = serde_json::from_value(json!({
            "host": host, "repository": "o/r", "number": number, "url": pull.url(),
            "source": "manual", "linkedAt": "2026-01-01T00:00:00Z", "snapshot": null, "stack": null,
        }))
        .unwrap();
        Chat {
            id: ThreadId::new(id).unwrap(),
            is_subagent: false,
            asleep_since: None,
            moving: None,
            links: vec![Linked {
                pull,
                link,
                idle: false,
            }],
            branch: None,
        }
    }

    #[test]
    fn gitea_only_wakes_for_the_open_chat_and_drops_queued_and_scheduled_work() {
        let live = Live::default();
        let mut tracker = Tracker::new(0);
        let first = linked("thread:1", FORGE, 1);
        let second = linked("thread:2", FORGE, 2);
        let id = first.id.clone();
        let pull = first.links[0].pull.clone();
        let other_id = second.id.clone();
        assert!(tracker.replace(vec![first, second], 0).is_empty());
        let none = HashSet::new();
        assert!(matches!(tracker.due(0, true, &none, &live), Due::Never));
        let view = live.view(&id);
        let due = tracker.due(0, true, &none, &live);
        assert!(matches!(&due, Due::Now(work) if work.len() == 1 && work[0].pull == pull));
        let other = live.view(&other_id);
        drop(view);
        assert!(
            matches!(&due, Due::Now(work) if !work[0].wanted(&live, |pull| none.contains(pull)))
        );
        drop(other);
        // A late failure from a read that already started must not leave a retry.
        tracker.merge(
            0,
            0,
            vec![Outcome {
                pull: pull.clone(),
                asked: true,
                answer: Answer::Failed,
                seen: None,
                failures: 0,
            }],
        );
        tracker.ask(&pull, 1);
        assert!(matches!(tracker.due(1, true, &none, &live), Due::Never));
        let view = live.view(&id);
        assert!(matches!(tracker.due(2, false, &none, &live), Due::Now(_)));
        tracker.merge(
            2,
            2,
            vec![Outcome {
                pull,
                asked: false,
                answer: Answer::Read,
                seen: None,
                failures: 0,
            }],
        );
        assert!(matches!(tracker.due(3, true, &none, &live), Due::At(FRESH)));
        drop(view);
        assert!(matches!(tracker.due(3, true, &none, &live), Due::Never));
    }

    #[test]
    fn opening_a_recently_closed_gitea_pull_request_checks_it_once() {
        let live = Live::default();
        let mut tracker = Tracker::new(0);
        let mut chat = linked("thread:1", FORGE, 1);
        let pull = chat.links[0].pull.clone();
        let id = chat.id.clone();
        chat.links[0].link.snapshot = Some(
            serde_json::from_value(json!({
                "state": "closed", "title": "Fix", "headBranch": "topic", "baseBranch": "main",
                "isDraft": false, "updatedAt": null, "syncedAt": "1970-01-01T00:00:00Z",
                "closedAt": "1970-01-01T00:00:00Z",
            }))
            .unwrap(),
        );
        assert!(tracker.replace(vec![chat], 0).is_empty());
        let none = HashSet::new();
        tracker.look(1);
        assert!(matches!(tracker.due(1, true, &none, &live), Due::Never));
        let _view = live.view(&id);
        assert!(matches!(tracker.due(2, true, &none, &live), Due::Now(_)));
        tracker.merge(
            2,
            2,
            vec![Outcome {
                pull,
                asked: true,
                answer: Answer::Read,
                seen: None,
                failures: 0,
            }],
        );
        assert!(matches!(tracker.due(3, true, &none, &live), Due::Never));
    }

    #[test]
    fn gitea_watches_snoozes_and_followers_survive_a_closed_chat_and_github_is_unchanged() {
        let live = Live::default();
        let mut tracker = Tracker::new(0);
        let mut watched = linked("thread:1", FORGE, 1);
        watched.links[0].link.watch = Some(
            serde_json::from_value(json!({
                "startedAt": "2026-01-01T00:00:00Z", "headSha": null, "failedChecks": [],
                "passed": false, "remarksThrough": "2026-01-01T00:00:00Z", "remarkIds": [],
                "conflicting": false, "wakes": 0, "checksPending": true,
            }))
            .unwrap(),
        );
        let mut sleeper = linked("thread:2", FORGE, 2);
        sleeper.asleep_since = Some(0);
        let github = linked("thread:3", "github.com", 3);
        let other = linked("thread:4", FORGE, 4);
        let followed = HashSet::from([PullRef::new(FORGE, "o/r", 5)]);
        assert!(
            tracker
                .replace(vec![watched, sleeper, github, other], 0)
                .is_empty()
        );
        assert!(tracker.checks_running());
        let due = tracker.due(0, false, &followed, &live);
        assert!(matches!(&due, Due::Now(work) if
            work.iter().map(|item| item.pull.number).collect::<HashSet<_>>() == HashSet::from([1, 2, 3, 5])
             && work.iter().all(|item| item.wanted(&live, |pull| followed.contains(pull)))
        ));
        assert!(tracker.replace(Vec::new(), 0).is_empty());
        assert!(matches!(
            tracker.due(1, false, &HashSet::new(), &live),
            Due::Never
        ));
    }
}
