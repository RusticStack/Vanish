//! How often a pull request is read: the intervals lie on one grid, so that everything due at about
//! the same time shares its requests.

use vanish_contracts::{
    DateTimeUtc, PullRequestState, ThreadPullRequestSnapshot, ThreadPullRequestWatch,
};

const MINUTE: i64 = 60_000;
/// A watched pull request whose checks run, or whose answer a push took back.
const CHECKS: i64 = MINUTE / 2;
const WATCHED: i64 = 2 * MINUTE;
/// An open one that changed in the last half hour, one that was never read, one that a workflow
/// waits for.
pub(super) const FRESH: i64 = MINUTE;
const QUIET: i64 = 5 * MINUTE;
/// Open without a change for a day. Also how old a reading must be for a look to renew it.
pub(super) const SLOW: i64 = 15 * MINUTE;

const QUIET_AFTER: i64 = 30 * MINUTE;
const SLOW_AFTER: i64 = 24 * 60 * MINUTE;
/// One closed this long ago is rarely opened again.
const CLOSED_FINAL_AFTER: i64 = 24 * 60 * MINUTE;

/// What a failed read waits before the next, doubled by every further failure.
const FIRST_BACKOFF: i64 = MINUTE;

pub(super) fn millis(at: Option<&str>) -> Option<i64> {
    DateTimeUtc::parse(at?).map(DateTimeUtc::epoch_millis)
}

/// How often a linked pull request is read; one that is merged or closed is not.
pub(super) fn linked(snapshot: Option<&ThreadPullRequestSnapshot>, now: i64) -> Option<i64> {
    let Some(snapshot) = snapshot else {
        return Some(FRESH);
    };
    let ago = |at: Option<&str>| millis(at).map(|at| now - at);
    match snapshot.state {
        PullRequestState::Merged | PullRequestState::Closed => None,
        _ => Some(match ago(snapshot.updated_at.as_deref()) {
            Some(ago) if ago >= SLOW_AFTER => SLOW,
            Some(ago) if ago >= QUIET_AFTER => QUIET,
            _ => FRESH,
        }),
    }
}

/// Whether a look reads one that is not open again: it may be open again, or lacks the time of
/// its merge, without which it cannot settle a chat.
pub(super) fn may_reopen(snapshot: &ThreadPullRequestSnapshot, now: i64) -> bool {
    let time = |at: &Option<Option<String>>| millis(at.as_ref().and_then(Option::as_deref));
    match snapshot.state {
        PullRequestState::Merged => time(&snapshot.merged_at).is_none(),
        PullRequestState::Closed => {
            time(&snapshot.closed_at).is_none_or(|at| now - at < CLOSED_FINAL_AFTER)
        }
        _ => false,
    }
}

pub(super) fn watched(watch: &ThreadPullRequestWatch) -> i64 {
    if watch.checks_pending == Some(false) {
        WATCHED
    } else {
        CHECKS
    }
}

/// The next point of the grid that starts at `base` after a read at `read_at`. One less than half
/// an interval away is left out.
pub(super) fn next(base: i64, read_at: i64, every: i64) -> i64 {
    let next = base + ((read_at - base).div_euclid(every) + 1) * every;
    if next - read_at < every / 2 {
        next + every
    } else {
        next
    }
}

/// The wait after a failed read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Backoff {
    pub until: i64,
    wait: i64,
}

impl Backoff {
    pub(super) fn repeated(self) -> bool {
        self.wait > FIRST_BACKOFF
    }

    pub(super) fn after(previous: Option<Self>, now: i64) -> Self {
        let wait = previous.map_or(FIRST_BACKOFF, |previous| (previous.wait * 2).min(SLOW));
        Self {
            until: now + wait,
            wait,
        }
    }

    /// Someone asks: read at once, and wait longer still if that fails too.
    pub(super) fn asked(self, now: i64) -> Self {
        Self {
            until: now.min(self.until),
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_share_the_points_of_one_grid() {
        // Read a little after its point: the next one is a whole interval on.
        assert_eq!(next(0, 1_500, FRESH), FRESH);
        assert_eq!(next(0, FRESH + 1_500, FRESH), 2 * FRESH);
        // Asked for in between: the next point is left out when it is close.
        assert_eq!(next(0, FRESH + 40_000, FRESH), 3 * FRESH);
        assert_eq!(next(7_000, 7_000 + 20_000, QUIET), 7_000 + QUIET);
        assert_eq!(next(0, 9 * MINUTE, SLOW), 2 * SLOW);
    }

    #[test]
    fn a_failing_read_waits_twice_as_long_each_time() {
        let mut backoff = None;
        let mut waits = Vec::new();
        for _ in 0..6 {
            let next = Backoff::after(backoff, 0);
            waits.push(next.until / MINUTE);
            backoff = Some(next);
        }
        assert_eq!(waits, [1, 2, 4, 8, 15, 15]);
    }
}
