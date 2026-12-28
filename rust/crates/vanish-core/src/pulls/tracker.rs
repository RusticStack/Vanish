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
        self.targets
            .iter()
            .any(|target| target.watch.checks_pending == Some(true))
    }

    fn needs(
        &self,
        now: i64,
        looking: bool,
        followed: &HashSet<PullRef>,
        live: &crate::streams::Live,
    ) -> HashMap<PullRef, Need> {
        let mut needs: HashMap<PullRef, Need> = HashMap::new();
        let mut linked = |pull: &PullRef, every: Option<i64>, chat: &Chat| {
            if pull.is_gitea() && chat.asleep_since.is_none() && live.viewers(&chat.id) == 0 {
                return;
            }
            if let Some(every) = every {
                // Nobody sees the badge now; a look makes up for it.
                let every = if looking { every } else { every.max(SLOW) };
                sooner(&mut needs.entry(pull.clone()).or_default().linked, every);
            }
        };
        for chat in &self.chats {
            for link in chat.links.iter().filter(|link| !link.idle) {
                linked(
                    &link.pull,
                    due::linked(link.link.snapshot.as_ref(), now),
                    chat,
                );
            }
            if let Some((pull, reference)) = &chat.branch {
                linked(pull, due::linked(reference.snapshot.as_ref(), now), chat);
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
        // A watch reads on while the badge backs off: what fails for good ends it.
        for every in need
            .watched
            .into_iter()
            .chain(need.followed.then_some(FRESH))
        {
            let next = memory
                .tried_at
                .map_or(now, |tried_at| due::next(self.base, tried_at, every));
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
        live: &crate::streams::Live,
    ) -> Due {
        self.paused.retain(|_, until| *until > now);
        let mut needs = self.needs(now, looking, followed, live);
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
