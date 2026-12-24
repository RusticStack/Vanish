//! Who may use a tab: its agent, or the one viewer who took it. A new owner is known at once, but
//! work that already runs ends before the new owner's begins.

use std::sync::{Mutex, MutexGuard, PoisonError};

use tokio::task::JoinHandle;
use tokio::time::Instant;
use vanish_contracts::PreviewAutomationControlReason as Reason;

pub(crate) type ViewerId = u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("{message}")]
    Interrupted {
        message: &'static str,
        reason: Reason,
    },
    #[error("This browser request expired before it could start.")]
    Expired,
}

fn interrupted(message: &'static str) -> Refusal {
    Refusal::Interrupted {
        message,
        reason: Reason::Interrupted,
    }
}

const CLOSED: Refusal = Refusal::Interrupted {
    message: "This browser tab is closed.",
    reason: Reason::Closed,
};
const OTHER_AGENT: Refusal = Refusal::Interrupted {
    message: "This tab belongs to another agent.",
    reason: Reason::AgentMismatch,
};
const HUMAN: Refusal = Refusal::Interrupted {
    message: "A human controls this tab.",
    reason: Reason::HumanControl,
};

#[derive(Debug, Clone, Copy, Default)]
struct Owner {
    viewer: Option<ViewerId>,
    /// Grows with every change of the owner: references of an older one are void.
    generation: u64,
    closed: bool,
}

pub(crate) struct Control {
    /// The agent that opened the tab; without one any agent may use it.
    agent: Option<String>,
    owner: Mutex<Owner>,
    /// Fair: whoever asks first acts first.
    queue: tokio::sync::Mutex<()>,
    /// What the next action waits for, such as the navigation a click started.
    pending: Mutex<Vec<JoinHandle<()>>>,
    /// What only a change of the owner waits for: a viewer's input goes on while a page loads.
    handoff: Mutex<Vec<JoinHandle<()>>>,
}

/// The right to act now. The next one acts after it is dropped.
pub(crate) struct Turn<'a> {
    _queue: tokio::sync::MutexGuard<'a, ()>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

async fn settle(works: &Mutex<Vec<JoinHandle<()>>>) {
    loop {
        let waiting = std::mem::take(&mut *lock(works));
        if waiting.is_empty() {
            return;
        }
        for work in waiting {
            // A work that panicked has ended too.
            let _ = work.await;
        }
    }
}

impl Control {
    pub(crate) fn new(agent: Option<String>) -> Self {
        Self {
            agent,
            owner: Mutex::default(),
            queue: tokio::sync::Mutex::new(()),
            pending: Mutex::default(),
            handoff: Mutex::default(),
        }
    }

    pub(crate) fn agent_id(&self) -> Option<&str> {
        self.agent.as_deref()
    }

    pub(crate) fn controller(&self) -> Option<ViewerId> {
        lock(&self.owner).viewer
    }

    pub(crate) fn generation(&self) -> u64 {
        lock(&self.owner).generation
    }

    pub(crate) fn is_closed(&self) -> bool {
        lock(&self.owner).closed
    }

    /// The next action waits for this work, which goes on by itself.
    pub(crate) fn track(&self, work: impl Future<Output = ()> + Send + 'static) {
        lock(&self.pending).push(tokio::spawn(work));
    }

    /// Only a change of the owner waits for this work.
    pub(crate) fn track_until_handoff(&self, work: impl Future<Output = ()> + Send + 'static) {
        let mut works = lock(&self.handoff);
        works.retain(|work| !work.is_finished());
        works.push(tokio::spawn(work));
    }

    pub(crate) fn agent_may_act(&self, agent: &str) -> bool {
        self.agent.as_deref().is_none_or(|owner| owner == agent)
    }

    pub(crate) fn agent_can_act_now(&self, agent: &str) -> bool {
        self.agent_may_act(agent) && self.controller().is_none()
    }

    async fn enter(&self) -> Turn<'_> {
        let queue = self.queue.lock().await;
        settle(&self.pending).await;
        Turn { _queue: queue }
    }

    async fn act(
        &self,
        viewer: Option<ViewerId>,
        deadline: Option<Instant>,
    ) -> Result<Turn<'_>, Refusal> {
        let before = *lock(&self.owner);
        let turn = self.enter().await;
        let now = *lock(&self.owner);
        if now.closed {
            return Err(CLOSED);
        }
        if now.generation != before.generation || now.viewer != viewer {
            return Err(interrupted(
                "Browser control changed. Refresh the snapshot before trying again.",
            ));
        }
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            return Err(Refusal::Expired);
        }
        Ok(turn)
    }

    /// Waits for the agent's turn.
    pub(crate) async fn agent(
        &self,
        agent: &str,
        deadline: Option<Instant>,
    ) -> Result<Turn<'_>, Refusal> {
        if !self.agent_may_act(agent) {
            return Err(OTHER_AGENT);
        }
        let owner = *lock(&self.owner);
        if owner.closed {
            return Err(CLOSED);
        }
        if owner.viewer.is_some() {
            return Err(HUMAN);
        }
        self.act(None, deadline).await
    }

    /// Waits for the turn of the viewer who controls the tab.
    pub(crate) async fn human(&self, viewer: ViewerId) -> Result<Turn<'_>, Refusal> {
        let owner = *lock(&self.owner);
        if owner.closed {
            return Err(CLOSED);
        }
        if owner.viewer != Some(viewer) {
            return Err(interrupted("You do not control this browser tab."));
        }
        self.act(Some(viewer), None).await
    }

    /// Waits for a turn of the server's own, whoever controls the tab.
    pub(crate) async fn system(&self) -> Result<Turn<'_>, Refusal> {
        let turn = self.enter().await;
        if self.is_closed() {
            return Err(CLOSED);
        }
        Ok(turn)
    }

    /// Makes a viewer the owner at once. [`human`](Self::human) then waits for what still runs.
    /// Answers whether the owner changed.
    pub(crate) fn take(&self, viewer: ViewerId) -> Result<bool, Refusal> {
        let mut owner = lock(&self.owner);
        if owner.closed {
            return Err(CLOSED);
        }
        match owner.viewer {
            Some(other) if other != viewer => Err(interrupted(
                "Another viewer controls this browser tab.",
            )),
            Some(_) => Ok(false),
            None => {
                owner.viewer = Some(viewer);
                owner.generation += 1;
                Ok(true)
            }
        }
    }

    /// Gives a tab back at once. The returned turn begins when all the viewer's work has ended;
    /// what the viewer still holds down is let go in it.
    pub(crate) async fn release(
        &self,
        viewer: ViewerId,
        changed: impl FnOnce(),
    ) -> Result<Turn<'_>, Refusal> {
        {
            let mut owner = lock(&self.owner);
            if owner.closed {
                return Err(CLOSED);
            }
            if owner.viewer != Some(viewer) {
                return Err(interrupted(
                    "Only the controlling viewer can release this browser tab.",
                ));
            }
            owner.viewer = None;
            owner.generation += 1;
        }
        changed();
        let turn = self.enter().await;
        settle(&self.handoff).await;
        Ok(turn)
    }

    /// Refuses everything from now on, and waits for what still runs.
    pub(crate) async fn close(&self) {
        {
            let mut owner = lock(&self.owner);
            if !owner.closed {
                owner.closed = true;
                owner.viewer = None;
                owner.generation += 1;
            }
        }
        drop(self.enter().await);
    }

    /// Like [`close`](Self::close) without waiting.
    pub(crate) fn shut(&self) {
        let mut owner = lock(&self.owner);
        owner.closed = true;
        owner.viewer = None;
        owner.generation += 1;
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        for works in [&self.pending, &self.handoff] {
            for work in lock(works).drain(..) {
                work.abort();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use super::*;

    fn reason(refused: Result<Turn<'_>, Refusal>) -> Option<Reason> {
        match refused {
            Err(Refusal::Interrupted { reason, .. }) => Some(reason),
            _ => None,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_viewer_owns_at_once_and_acts_after_the_agent() {
        let control = Arc::new(Control::new(Some("one".to_owned())));
        assert_eq!(
            reason(control.agent("two", None).await),
            Some(Reason::AgentMismatch)
        );
        let running = control.agent("one", None).await.unwrap();
        // An agent that waits for its turn is sent away when a viewer comes.
        let waiting = tokio::spawn({
            let control = Arc::clone(&control);
            async move { reason(control.agent("one", None).await) }
        });
        tokio::time::sleep(Duration::from_millis(1)).await;
        assert_eq!(control.take(7), Ok(true));
        assert_eq!(control.take(7), Ok(false));
        assert!(control.take(8).is_err());
        assert_eq!(control.generation(), 1);
        assert_eq!(
            reason(control.agent("one", None).await),
            Some(Reason::HumanControl)
        );
        let early = tokio::time::timeout(Duration::from_secs(1), control.human(7)).await;
        assert!(early.is_err(), "the agent's work has not ended");
        drop(running);
        assert_eq!(waiting.await.unwrap(), Some(Reason::Interrupted));
        drop(control.human(7).await.unwrap());
        assert!(control.human(8).await.is_err());
        drop(control.release(7, || {}).await.unwrap());
        assert!(control.agent_can_act_now("one"));
        control.close().await;
        assert_eq!(reason(control.agent("one", None).await), Some(Reason::Closed));
    }

    #[tokio::test(start_paused = true)]
    async fn a_navigation_holds_the_next_action_or_only_the_handoff() {
        let control = Control::new(None);
        let started = Instant::now();
        let turn = control.agent("one", None).await.unwrap();
        control.track(tokio::time::sleep(Duration::from_secs(2)));
        drop(turn);
        drop(control.agent("one", None).await.unwrap());
        assert_eq!(started.elapsed(), Duration::from_secs(2));

        control.take(1).unwrap();
        let turn = control.human(1).await.unwrap();
        control.track_until_handoff(tokio::time::sleep(Duration::from_secs(3)));
        drop(turn);
        drop(control.human(1).await.unwrap());
        assert_eq!(started.elapsed(), Duration::from_secs(2));
        drop(control.release(1, || {}).await.unwrap());
        assert_eq!(started.elapsed(), Duration::from_secs(5));

        let late = control
            .agent("one", Some(Instant::now() - Duration::from_secs(1)))
            .await;
        assert!(matches!(late, Err(Refusal::Expired)));
    }
}
