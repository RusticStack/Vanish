//! Which tabs exist, as every client sees them: the list per chat and its changes in order.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use tokio::sync::broadcast;
use vanish_contracts::{
    PreviewAdjustInputClear, PreviewAppearancePreference, PreviewEvent, PreviewEventClosed,
    PreviewEventFailed, PreviewEventNavigated, PreviewEventOpened, PreviewEventResized,
    PreviewEventResizedRequest, PreviewListResult, PreviewNavStatus, PreviewNavStatusIdle,
    PreviewNavStatusLoading, PreviewRuntime, PreviewSessionLookupError, PreviewSessionSnapshot,
    PreviewSessionSnapshotRevealRequest, PreviewViewportSetting, lit,
};
use vanish_preview_wire::viewport;

use crate::time::iso_now;

/// A client that falls behind this many changes reads the list again.
const EVENTS: usize = 1024;

/// What a new tab starts with.
#[derive(Debug, Clone, Default)]
pub struct Opening {
    pub thread_id: String,
    /// Normalized already.
    pub url: Option<String>,
    pub viewport: Option<PreviewViewportSetting>,
    pub profile_id: Option<String>,
    pub color_scheme: Option<PreviewAppearancePreference>,
    pub zoom_factor: Option<f64>,
    /// The agent the tab belongs to.
    pub automation_owner: Option<String>,
    pub reveal: Option<bool>,
    pub opener_tab_id: Option<String>,
}

/// What changes in a tab's settings.
#[derive(Debug, Clone, Copy, Default)]
pub struct Adjustment {
    pub color_scheme: Option<PreviewAppearancePreference>,
    pub zoom_factor: Option<f64>,
    pub hard_reload: bool,
    pub clear: Option<PreviewAdjustInputClear>,
}

struct State {
    sessions: Vec<PreviewSessionSnapshot>,
    revision: u64,
}

pub struct Manager {
    epoch: String,
    next: AtomicU64,
    state: Mutex<State>,
    events: broadcast::Sender<PreviewEvent>,
}

impl Default for Manager {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) fn base36(mut number: u64) -> String {
    let mut digits = Vec::new();
    loop {
        let digit = u32::try_from(number % 36).unwrap_or(0);
        digits.push(char::from_digit(digit, 36).unwrap_or('0'));
        number /= 36;
        if number == 0 {
            return digits.iter().rev().collect();
        }
    }
}

type Missing = PreviewSessionLookupError;

impl Manager {
    #[must_use]
    pub fn new() -> Self {
        Self {
            epoch: uuid::Uuid::new_v4().to_string(),
            next: AtomicU64::new(1),
            state: Mutex::new(State {
                sessions: Vec::new(),
                revision: 0,
            }),
            events: broadcast::channel(EVENTS).0,
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes from now on.
    #[must_use]
    pub fn events(&self) -> broadcast::Receiver<PreviewEvent> {
        self.events.subscribe()
    }

    /// Adds a tab. `before` runs before anyone hears of it, so that they find what belongs to it.
    pub fn open(
        &self,
        opening: Opening,
        before: impl FnOnce(&PreviewSessionSnapshot),
    ) -> PreviewSessionSnapshot {
        let number = self.next.fetch_add(1, Ordering::Relaxed);
        // The epoch in the name: a surface a client kept must not show another tab after a restart.
        let tab_id = format!("tab_{}_{}", base36(number), self.epoch);
        let mut snapshot = PreviewSessionSnapshot {
            thread_id: opening.thread_id,
            tab_id,
            nav_status: match opening.url {
                Some(url) => PreviewNavStatus::Loading(PreviewNavStatusLoading {
                    tag: lit::Loading,
                    url,
                    title: String::new(),
                }),
                None => PreviewNavStatus::Idle(PreviewNavStatusIdle { tag: lit::Idle }),
            },
            can_go_back: false,
            can_go_forward: false,
            viewport: Some(opening.viewport.unwrap_or_else(viewport::fill)),
            color_scheme: opening.color_scheme,
            zoom_factor: opening.zoom_factor,
            profile_id: opening.profile_id,
            runtime: Some(PreviewRuntime::Server),
            headless: None,
            automation_owner: opening.automation_owner,
            reveal: opening.reveal,
            reveal_request: None,
            revealed: None,
            opener_tab_id: opening.opener_tab_id,
            updated_at: iso_now(),
        };
        let mut state = self.state();
        state.revision += 1;
        snapshot.revealed = (snapshot.reveal == Some(true)).then_some(state.revision);
        state.sessions.push(snapshot.clone());
        before(&snapshot);
        self.publish(PreviewEvent::Opened(Box::new(PreviewEventOpened {
            thread_id: snapshot.thread_id.clone(),
            tab_id: snapshot.tab_id.clone(),
            created_at: snapshot.updated_at.clone(),
            server_epoch: self.epoch.clone(),
            revision: state.revision,
            r#type: lit::Opened,
            snapshot: snapshot.clone(),
        })));
        snapshot
    }

    /// Called under the lock, so that changes are told in their order.
    fn publish(&self, event: PreviewEvent) {
        // An error means only that nobody listens.
        let _ = self.events.send(event);
    }

    /// Changes one tab and tells it with `event`. Both hear the number of the change.
    fn change(
        &self,
        thread: &str,
        tab: &str,
        change: impl FnOnce(&mut PreviewSessionSnapshot, u64),
        event: impl FnOnce(&PreviewSessionSnapshot, String, u64) -> PreviewEvent,
    ) -> Result<PreviewSessionSnapshot, Missing> {
        let mut state = self.state();
        let state = &mut *state;
        let session = state
            .sessions
            .iter_mut()
            .find(|session| session.thread_id == thread && session.tab_id == tab)
            .ok_or_else(|| missing(thread, tab))?;
        state.revision += 1;
        change(session, state.revision);
        self.publish(event(session, self.epoch.clone(), state.revision));
        Ok(session.clone())
    }

    fn resized(
        &self,
        thread: &str,
        tab: &str,
        request: Option<PreviewEventResizedRequest>,
        change: impl FnOnce(&mut PreviewSessionSnapshot),
    ) -> Result<PreviewSessionSnapshot, Missing> {
        self.change(
            thread,
            tab,
            |session, _| {
                session.updated_at = iso_now();
                change(session);
            },
            |session, server_epoch, revision| {
                PreviewEvent::Resized(Box::new(PreviewEventResized {
                    thread_id: session.thread_id.clone(),
                    tab_id: session.tab_id.clone(),
                    created_at: iso_now(),
                    server_epoch,
                    revision,
                    r#type: lit::Resized,
                    snapshot: session.clone(),
                    request,
                }))
            },
        )
    }

    /// Where the page of a tab is now.
    ///
    /// # Errors
    /// Without such a tab; so do all the others.
    pub fn report(
        &self,
        thread: &str,
        tab: &str,
        status: PreviewNavStatus,
        back: bool,
        forward: bool,
    ) -> Result<(), Missing> {
        self.change(
            thread,
            tab,
            |session, _| {
                session.nav_status = status;
                session.can_go_back = back;
                session.can_go_forward = forward;
                session.updated_at = iso_now();
            },
            |session, server_epoch, revision| {
                let thread_id = session.thread_id.clone();
                let tab_id = session.tab_id.clone();
                let created_at = session.updated_at.clone();
                match &session.nav_status {
                    PreviewNavStatus::LoadFailed(failed) => {
                        PreviewEvent::Failed(Box::new(PreviewEventFailed {
                            thread_id,
                            tab_id,
                            created_at,
                            server_epoch,
                            revision,
                            r#type: lit::Failed2,
                            url: failed.url.clone(),
                            title: failed.title.clone(),
                            code: failed.code,
                            description: failed.description.clone(),
                            download: failed.download.clone(),
                            can_go_back: Some(back),
                            can_go_forward: Some(forward),
                        }))
                    }
                    _ => PreviewEvent::Navigated(Box::new(PreviewEventNavigated {
                        thread_id,
                        tab_id,
                        created_at,
                        server_epoch,
                        revision,
                        r#type: lit::Navigated,
                        snapshot: session.clone(),
                    })),
                }
            },
        )
        .map(drop)
    }

    /// Records that the tab has its page. It keeps it until it closes.
    pub fn mark_headless(&self, thread: &str, tab: &str) -> Result<(), Missing> {
        if self.get(thread, tab)?.headless == Some(true) {
            return Ok(());
        }
        self.resized(thread, tab, None, |session| session.headless = Some(true))
            .map(drop)
    }

    /// Asks the clients that show the chat to show this tab, one that was closed there too.
    pub fn reveal(&self, thread: &str, tab: &str, force: bool) -> Result<(), Missing> {
        self.change(
            thread,
            tab,
            |session, revision| {
                session.reveal = Some(true);
                session.revealed = Some(revision);
                session.reveal_request = Some(PreviewSessionSnapshotRevealRequest {
                    id: uuid::Uuid::new_v4().to_string(),
                    force,
                });
                session.updated_at = iso_now();
            },
            |session, server_epoch, revision| {
                PreviewEvent::Navigated(Box::new(PreviewEventNavigated {
                    thread_id: session.thread_id.clone(),
                    tab_id: session.tab_id.clone(),
                    created_at: session.updated_at.clone(),
                    server_epoch,
                    revision,
                    r#type: lit::Navigated,
                    snapshot: session.clone(),
                }))
            },
        )
        .map(drop)
    }

    pub fn resize(
        &self,
        thread: &str,
        tab: &str,
        setting: PreviewViewportSetting,
    ) -> Result<PreviewSessionSnapshot, Missing> {
        self.resized(thread, tab, None, |session| {
            session.viewport = Some(setting);
        })
    }

    pub fn adjust(
        &self,
        thread: &str,
        tab: &str,
        adjustment: Adjustment,
    ) -> Result<PreviewSessionSnapshot, Missing> {
        let asked = adjustment.hard_reload || adjustment.clear.is_some();
        let request = asked.then(|| PreviewEventResizedRequest {
            hard_reload: adjustment.hard_reload.then_some(true),
            clear: adjustment.clear,
        });
        self.resized(thread, tab, request, |session| {
            if adjustment.color_scheme.is_some() {
                session.color_scheme = adjustment.color_scheme;
            }
            if adjustment.zoom_factor.is_some() {
                session.zoom_factor = adjustment.zoom_factor;
            }
        })
    }

    pub fn get(&self, thread: &str, tab: &str) -> Result<PreviewSessionSnapshot, Missing> {
        self.state()
            .sessions
            .iter()
            .find(|session| session.thread_id == thread && session.tab_id == tab)
            .cloned()
            .ok_or_else(|| missing(thread, tab))
    }

    /// Takes a tab out of the list; false when it was gone already.
    pub fn remove(&self, thread: &str, tab: &str) -> bool {
        let mut state = self.state();
        let before = state.sessions.len();
        state
            .sessions
            .retain(|session| session.thread_id != thread || session.tab_id != tab);
        if state.sessions.len() == before {
            return false;
        }
        state.revision += 1;
        self.publish(PreviewEvent::Closed(PreviewEventClosed {
            thread_id: thread.to_owned(),
            tab_id: tab.to_owned(),
            created_at: iso_now(),
            server_epoch: self.epoch.clone(),
            revision: state.revision,
            r#type: lit::Closed,
        }));
        true
    }

    /// The tabs of a chat, the one that changed last at the end.
    #[must_use]
    pub fn list(&self, thread: &str) -> PreviewListResult {
        let state = self.state();
        let mut sessions: Vec<_> = state
            .sessions
            .iter()
            .filter(|session| session.thread_id == thread)
            .cloned()
            .collect();
        sessions.sort_by(|a, b| a.updated_at.cmp(&b.updated_at));
        PreviewListResult {
            sessions,
            server_epoch: self.epoch.clone(),
            revision: state.revision,
        }
    }
}

fn missing(thread: &str, tab: &str) -> Missing {
    Missing {
        tag: lit::PreviewSessionLookupError,
        thread_id: thread.to_owned(),
        tab_id: tab.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_are_numbered_and_told_in_order() {
        let manager = Manager::new();
        let mut events = manager.events();
        let tab = manager.open(
            Opening {
                thread_id: "thread".to_owned(),
                url: Some("http://localhost/".to_owned()),
                ..Opening::default()
            },
            |_| {},
        );
        assert!(tab.tab_id.starts_with("tab_1_"));
        manager
            .resize("thread", &tab.tab_id, viewport::freeform(500, 400))
            .unwrap();
        manager.mark_headless("thread", &tab.tab_id).unwrap();
        manager.mark_headless("thread", &tab.tab_id).unwrap();
        assert!(manager.remove("thread", &tab.tab_id));
        assert!(!manager.remove("thread", &tab.tab_id));
        assert!(
            manager
                .resize("thread", &tab.tab_id, viewport::fill())
                .is_err()
        );
        let mut told = Vec::new();
        while let Ok(event) = events.try_recv() {
            let event = serde_json::to_value(event).unwrap();
            told.push((event["type"].clone(), event["revision"].clone()));
        }
        assert_eq!(
            serde_json::to_value(told).unwrap(),
            serde_json::json!([["opened", 1], ["resized", 2], ["resized", 3], ["closed", 4]])
        );
        assert_eq!(manager.list("thread").revision, 4);
    }

    #[test]
    fn a_tab_says_when_it_was_last_to_be_shown() {
        let manager = Manager::new();
        let open = |reveal| {
            let opening = Opening {
                thread_id: "thread".to_owned(),
                reveal,
                ..Opening::default()
            };
            manager.open(opening, |_| {}).tab_id
        };
        let revealed = |tab: &str| manager.get("thread", tab).unwrap().revealed;
        let quiet = open(Some(false));
        let shown = open(Some(true));
        manager.mark_headless("thread", &shown).unwrap();
        assert_eq!((revealed(&quiet), revealed(&shown)), (None, Some(2)));
        manager.reveal("thread", &quiet, false).unwrap();
        assert_eq!((revealed(&quiet), revealed(&shown)), (Some(4), Some(2)));
    }

    #[test]
    fn numbers_in_names_are_short() {
        assert_eq!(
            [0, 35, 36, 1_295, 1_296].map(base36),
            ["0", "z", "10", "zz", "100"]
        );
    }
}
