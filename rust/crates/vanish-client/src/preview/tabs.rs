//! The browser tabs of one chat, kept in step with the server: its list once, then its events. No
//! connection here; whoever holds one says when to ask for the list.

use std::collections::HashSet;

use vanish_contracts::{
    PreviewEvent, PreviewEventFailed, PreviewListResult, PreviewNavStatus,
    PreviewNavStatusLoadFailed, PreviewSessionSnapshot as Session, lit,
};

/// A tab an agent, or another app, wants the user to see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reveal {
    pub tab: String,
    /// It may take the place of what the panel shows.
    pub force: bool,
}

/// A tab that is gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Closed {
    pub tab: String,
    /// The tab that opened it, while that one is still there: where to go back to.
    pub opener: Option<String>,
}

/// What a step did besides changing the tabs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Happened {
    pub revealed: Vec<Reveal>,
    pub closed: Vec<Closed>,
}

/// How far a server was when the app looked: what it shows after that is new.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    epoch: String,
    revision: u64,
}

impl Mark {
    fn is_before(&self, epoch: &str, tab: &Session) -> bool {
        // Another run of the server began after it.
        let shown = |revealed| self.epoch != epoch || revealed > self.revision;
        tab.revealed.is_some_and(shown)
    }
}

impl From<&PreviewListResult> for Mark {
    fn from(list: &PreviewListResult) -> Self {
        Self {
            epoch: list.server_epoch.clone(),
            revision: list.revision,
        }
    }
}

/// What an event of the server led to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// It was not about these tabs.
    Nothing,
    Changed(Happened),
    /// The list has to be asked for (again): the server started anew, or something was missed.
    Ask,
}

/// The tabs of one chat.
#[derive(Debug, Default)]
pub struct Tabs {
    thread: String,
    /// The run of the server these are of; none before the first list.
    epoch: Option<String>,
    revision: u64,
    sessions: Vec<Session>,
    /// Tabs this app closes: gone from sight before the server says so.
    closing: HashSet<String>,
    /// The first list came.
    listed: bool,
    /// The newest event heard while no list was there.
    early: Option<(String, u64)>,
}

impl Tabs {
    #[must_use]
    pub fn new(thread: impl Into<String>) -> Self {
        Self {
            thread: thread.into(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn is_listed(&self) -> bool {
        self.listed
    }

    /// They are as the server has them, not as they were before the connection was lost or while
    /// nobody listened.
    #[must_use]
    pub fn is_current(&self) -> bool {
        self.epoch.is_some()
    }

    /// How far they are; none while they are not current.
    #[must_use]
    pub fn mark(&self) -> Option<Mark> {
        let epoch = self.epoch.clone()?;
        Some(Mark {
            epoch,
            revision: self.revision,
        })
    }

    /// The tabs in the order they were opened, without those being closed.
    pub fn all(&self) -> impl Iterator<Item = &Session> {
        let shown = |tab: &&Session| !self.closing.contains(&tab.tab_id);
        self.sessions.iter().filter(shown)
    }

    /// The connection was lost, or nobody listened: a new list tells what happened meanwhile.
    pub fn disconnected(&mut self) {
        self.epoch = None;
        self.early = None;
    }

    /// Takes the answer to `preview.list`. Of the first one only what was to be shown after `since`
    /// is news: the rest was there before the app was.
    pub fn list(&mut self, list: PreviewListResult, since: Option<&Mark>) -> Step {
        let overtaken = self.early.take().is_some_and(|(epoch, revision)| {
            epoch != list.server_epoch || revision > list.revision
        });
        if overtaken
            || (self.epoch.as_ref() == Some(&list.server_epoch) && list.revision < self.revision)
        {
            return Step::Ask;
        }
        self.epoch = Some(list.server_epoch.clone());
        self.revision = list.revision;
        let here = |tab: &Session| tab.thread_id == self.thread;
        let sessions = list.sessions.into_iter().filter(here).collect();
        let first = !std::mem::replace(&mut self.listed, true);
        let mut happened = self.replace(sessions);
        if first {
            let is_new =
                |tab: &Session| since.is_some_and(|since| since.is_before(&list.server_epoch, tab));
            happened.revealed.retain(|reveal| {
                let mut tabs = self.sessions.iter();
                tabs.any(|tab| tab.tab_id == reveal.tab && is_new(tab))
            });
        }
        self.closing
            .retain(|tab| self.sessions.iter().any(|held| held.tab_id == *tab));
        Step::Changed(happened)
    }

    /// Takes an event of `subscribePreviewEvents`, which tells of every chat.
    pub fn event(&mut self, event: PreviewEvent) -> Step {
        let (epoch, revision) = stamp(&event);
        let Some(held) = &self.epoch else {
            self.early = Some((epoch.to_owned(), revision));
            return Step::Nothing;
        };
        if held != epoch {
            self.disconnected();
            return Step::Ask;
        }
        if revision < self.revision {
            return Step::Nothing;
        }
        // Every event has the next number: one was missed.
        if revision > self.revision + 1 {
            return Step::Ask;
        }
        self.revision = revision;
        let mut sessions = self.sessions.clone();
        let place =
            |sessions: &[Session], tab: &str| sessions.iter().position(|held| held.tab_id == tab);
        let snapshot = match event {
            PreviewEvent::Opened(event) => event.snapshot,
            PreviewEvent::Navigated(event) => event.snapshot,
            PreviewEvent::Resized(event) => event.snapshot,
            PreviewEvent::Failed(event) if event.thread_id == self.thread => {
                let Some(at) = place(&sessions, &event.tab_id) else {
                    return Step::Nothing;
                };
                fail(&mut sessions[at], *event);
                return Step::Changed(self.replace(sessions));
            }
            PreviewEvent::Closed(event) if event.thread_id == self.thread => {
                let Some(at) = place(&sessions, &event.tab_id) else {
                    return Step::Nothing;
                };
                sessions.remove(at);
                let happened = self.replace(sessions);
                self.closing.remove(&event.tab_id);
                return Step::Changed(happened);
            }
            _ => return Step::Nothing,
        };
        if snapshot.thread_id != self.thread {
            return Step::Nothing;
        }
        match place(&sessions, &snapshot.tab_id) {
            Some(at) => sessions[at] = snapshot,
            None => sessions.push(snapshot),
        }
        Step::Changed(self.replace(sessions))
    }

    /// Takes a tab a command of this app answered with, which may come before its event.
    pub fn put(&mut self, tab: Session) {
        match self
            .sessions
            .iter_mut()
            .find(|held| held.tab_id == tab.tab_id)
        {
            Some(held) if held.updated_at <= tab.updated_at => *held = tab,
            Some(_) => {}
            None => self.sessions.push(tab),
        }
    }

    /// This app closes a tab: it is out of sight at once.
    pub fn begin_close(&mut self, tab: &str) {
        self.closing.insert(tab.to_owned());
    }

    /// The server did not close it: it is there again.
    pub fn cancel_close(&mut self, tab: &str) {
        self.closing.remove(tab);
    }

    fn replace(&mut self, sessions: Vec<Session>) -> Happened {
        let before = std::mem::replace(&mut self.sessions, sessions);
        let (now, closing) = (&self.sessions, &self.closing);
        let find = |all: &'_ [Session], tab: &str| all.iter().position(|held| held.tab_id == tab);
        let revealed = now
            .iter()
            .filter(|tab| tab.reveal == Some(true) && !closing.contains(&tab.tab_id))
            .filter(|tab| {
                let held = find(&before, &tab.tab_id).map(|at| &before[at]);
                match (&tab.reveal_request, held) {
                    (Some(request), Some(held)) => {
                        held.reveal_request.as_ref().map(|old| &old.id) != Some(&request.id)
                    }
                    (None, Some(_)) => false,
                    (_, None) => true,
                }
            })
            .map(|tab| Reveal {
                tab: tab.tab_id.clone(),
                force: tab
                    .reveal_request
                    .as_ref()
                    .is_some_and(|request| request.force),
            })
            .collect();
        let closed = before
            .iter()
            .filter(|held| find(now, &held.tab_id).is_none())
            .map(|held| Closed {
                tab: held.tab_id.clone(),
                opener: held
                    .opener_tab_id
                    .clone()
                    .filter(|opener| find(now, opener).is_some()),
            })
            .collect();
        Happened { revealed, closed }
    }
}

fn stamp(event: &PreviewEvent) -> (&str, u64) {
    match event {
        PreviewEvent::Opened(event) => (&event.server_epoch, event.revision),
        PreviewEvent::Navigated(event) => (&event.server_epoch, event.revision),
        PreviewEvent::Resized(event) => (&event.server_epoch, event.revision),
        PreviewEvent::Failed(event) => (&event.server_epoch, event.revision),
        PreviewEvent::Closed(event) => (&event.server_epoch, event.revision),
    }
}

fn fail(tab: &mut Session, event: PreviewEventFailed) {
    tab.nav_status = PreviewNavStatus::LoadFailed(PreviewNavStatusLoadFailed {
        tag: lit::LoadFailed2,
        url: event.url,
        title: event.title,
        code: event.code,
        description: event.description,
        download: event.download,
    });
    tab.can_go_back = event.can_go_back.unwrap_or(tab.can_go_back);
    tab.can_go_forward = event.can_go_forward.unwrap_or(tab.can_go_forward);
    tab.updated_at = event.created_at;
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn tab(id: &str, more: Value) -> Value {
        let mut tab = json!({
            "threadId": "a", "tabId": id, "navStatus": { "_tag": "Idle" },
            "canGoBack": false, "canGoForward": false, "runtime": "server",
            "updatedAt": "2026-01-01T00:00:00.000Z",
        });
        for (key, value) in more.as_object().unwrap() {
            tab[key] = value.clone();
        }
        tab
    }

    fn list(revision: u64, tabs: &[Value]) -> PreviewListResult {
        let list = json!({ "sessions": tabs, "serverEpoch": "e1", "revision": revision });
        serde_json::from_value(list).unwrap()
    }

    fn event(kind: &str, revision: u64, epoch: &str, more: Value) -> PreviewEvent {
        let mut event = json!({
            "type": kind, "threadId": "a", "tabId": "tab1", "revision": revision,
            "serverEpoch": epoch, "createdAt": "2026-01-02T00:00:00.000Z",
        });
        for (key, value) in more.as_object().unwrap() {
            event[key] = value.clone();
        }
        serde_json::from_value(event).unwrap()
    }

    fn opened(revision: u64, tab: &Value) -> PreviewEvent {
        event(
            "opened",
            revision,
            "e1",
            json!({ "tabId": tab["tabId"], "snapshot": tab }),
        )
    }

    fn ids(tabs: &Tabs) -> Vec<&str> {
        tabs.all().map(|tab| tab.tab_id.as_str()).collect()
    }

    fn happened(step: Step) -> Happened {
        match step {
            Step::Changed(happened) => happened,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn only_what_comes_after_the_first_list_is_shown_by_itself() {
        let shown = json!({ "reveal": true });
        let mut tabs = Tabs::new("a");
        let first = happened(tabs.list(list(1, &[tab("tab1", shown.clone())]), None));
        assert_eq!(first, Happened::default());

        let next = happened(tabs.event(opened(2, &tab("tab2", shown.clone()))));
        let reveal = |tab: &str, force| Reveal {
            tab: tab.to_owned(),
            force,
        };
        assert_eq!(next.revealed, [reveal("tab2", false)]);
        let quiet = json!({ "reveal": false });
        assert!(
            happened(tabs.event(opened(3, &tab("tab3", quiet))))
                .revealed
                .is_empty()
        );

        // Asked for again, once each time.
        let asked = tab(
            "tab1",
            json!({ "reveal": true, "revealRequest": { "id": "r", "force": true } }),
        );
        let navigated = |revision| event("navigated", revision, "e1", json!({ "snapshot": asked }));
        assert_eq!(
            happened(tabs.event(navigated(4))).revealed,
            [reveal("tab1", true)]
        );
        assert!(happened(tabs.event(navigated(5))).revealed.is_empty());
        assert_eq!(ids(&tabs), ["tab1", "tab2", "tab3"]);

        // A tab opened while the connection was gone is new as well.
        tabs.disconnected();
        assert_eq!(
            tabs.event(opened(9, &tab("tab4", shown.clone()))),
            Step::Nothing
        );
        assert_eq!(tabs.list(list(8, &[]), None), Step::Ask);
        let after = happened(tabs.list(list(9, &[asked.clone(), tab("tab4", shown)]), None));
        assert_eq!(after.revealed, [reveal("tab4", false)]);
        assert_eq!(after.closed.len(), 2);
    }

    #[test]
    fn a_chat_seen_for_the_first_time_shows_what_came_after_the_mark() {
        let mark = Mark::from(&list(4, &[]));
        let tabs = [
            tab("tab1", json!({ "reveal": true, "revealed": 4 })),
            tab("tab2", json!({ "reveal": true, "revealed": 5 })),
            tab("tab3", json!({ "reveal": false })),
        ];
        let revealed = |epoch: &str, since: Option<&Mark>| {
            let mut answer = list(9, &tabs);
            answer.server_epoch = epoch.to_owned();
            let news = happened(Tabs::new("a").list(answer, since));
            let names = news.revealed.into_iter().map(|reveal| reveal.tab);
            names.collect::<Vec<_>>()
        };
        assert_eq!(revealed("e1", Some(&mark)), ["tab2"]);
        assert_eq!(revealed("e2", Some(&mark)), ["tab1", "tab2"]);
        assert!(revealed("e1", None).is_empty());
    }

    #[test]
    fn a_closed_popup_names_the_tab_it_came_from() {
        let mut tabs = Tabs::new("a");
        let popup = tab("tab2", json!({ "openerTabId": "tab1" }));
        happened(tabs.list(list(1, &[tab("tab1", json!({})), popup]), None));
        tabs.begin_close("tab2");
        assert_eq!(ids(&tabs), ["tab1"]);
        tabs.cancel_close("tab2");
        assert_eq!(ids(&tabs), ["tab1", "tab2"]);
        tabs.begin_close("tab2");
        let gone = happened(tabs.event(event("closed", 2, "e1", json!({ "tabId": "tab2" }))));
        let opener = Some("tab1".to_owned());
        assert_eq!(
            gone.closed,
            [Closed {
                tab: "tab2".to_owned(),
                opener
            }]
        );
        let gone = happened(tabs.event(event("closed", 3, "e1", json!({}))));
        assert_eq!(gone.closed[0].opener, None);
    }

    #[test]
    fn a_failure_keeps_the_tab_and_other_chats_and_servers_change_nothing() {
        let mut tabs = Tabs::new("a");
        happened(tabs.list(list(5, &[tab("tab1", json!({ "canGoBack": true }))]), None));
        let failed = json!({
            "url": "http://localhost:1/", "title": "", "code": -102,
            "description": "ERR_CONNECTION_REFUSED",
        });
        happened(tabs.event(event("failed", 6, "e1", failed.clone())));
        let held = tabs.all().next().unwrap();
        assert!(
            matches!(&held.nav_status, PreviewNavStatus::LoadFailed(failed) if failed.code == -102)
        );
        assert!(held.can_go_back);

        let mut other = failed;
        other["threadId"] = "b".into();
        assert_eq!(tabs.event(event("failed", 7, "e1", other)), Step::Nothing);
        assert_eq!(
            tabs.event(event("closed", 1, "e1", json!({}))),
            Step::Nothing,
            "it is old"
        );
        assert_eq!(tabs.event(event("closed", 1, "e2", json!({}))), Step::Ask);
        assert_eq!(ids(&tabs), ["tab1"], "until the new list is there");
    }
}
