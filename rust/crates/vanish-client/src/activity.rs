//! Tells every server whether somebody looks. Only for a window that is looked at does a server
//! fetch from Git's remotes, pull the default branch and follow pull requests closely. While a
//! window on a computer is in front and used, the phone stays quiet. Servers also hear which waiting
//! messages are edited here: they do not send them meanwhile.

use std::collections::{BTreeMap, BTreeSet};
use std::future::pending;
use std::rc::Rc;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::watch;
use tokio::time::Instant;
use vanish_contracts::{
    BackgroundBooleanState as Known, BackgroundScope, BackgroundScopeDiagnostics,
    BackgroundScopeVcsStatus, ClientActivityLeaseAppState as AppState, ClientActivityReportInput,
    ClientKind, EditedMessage, Method, Rpc, RunId, ThreadId, lit, methods,
};

use crate::core::{Core, Session};
use crate::{ChatKey, Id, ServerKey, time};

/// How often a visible window says so again.
const AGAIN: Duration = Duration::from_secs(45);
/// How long the server believes it, so that one report may get lost. A window that was left or not
/// used for this long is no longer looked at.
const BELIEVED: Duration = Duration::from_secs(120);
/// What changes together makes one report.
const SETTLE: Duration = Duration::from_millis(250);
/// A server that does not answer must not hold up the next report.
const PATIENCE: Duration = Duration::from_secs(15);

/// Who looks, and at what.
pub(crate) struct Looking {
    focused: bool,
    /// When another app got the keyboard.
    left: Option<Instant>,
    /// When the user last did something in a window.
    used: Instant,
    /// The folders whose Git status is followed as far as the remote, with the number of feeds.
    folders: BTreeMap<(ServerKey, String), usize>,
    gauges: BTreeMap<ServerKey, usize>,
    /// The waiting messages that are edited: the chat and the run.
    edits: BTreeSet<(ChatKey, Id)>,
}

impl Default for Looking {
    fn default() -> Self {
        Self {
            focused: true,
            left: None,
            used: Instant::now(),
            folders: BTreeMap::new(),
            gauges: BTreeMap::new(),
            edits: BTreeSet::new(),
        }
    }
}

#[derive(Debug, Default, PartialEq)]
struct Report {
    visible: bool,
    focused: bool,
    recently: bool,
    in_use: bool,
    folders: Vec<String>,
    gauge: bool,
    edits: Vec<EditedMessage>,
}

impl Looking {
    fn is_in_use(&self) -> bool {
        self.focused && self.used.elapsed() < BELIEVED
    }

    /// Whether servers took the user for gone.
    fn note_use(&mut self) -> bool {
        let was_in_use = self.is_in_use();
        self.used = Instant::now();
        self.focused && !was_in_use
    }

    fn report(&self, key: &ServerKey, visible: bool) -> Report {
        let edits = (self.edits.iter())
            .filter(|(chat, _)| chat.server == *key)
            .filter_map(|(chat, run)| {
                Some(EditedMessage {
                    thread_id: ThreadId::new(&*chat.thread).ok()?,
                    run_id: RunId::new(&**run).ok()?,
                })
            })
            .collect();
        if !visible {
            return Report {
                edits,
                ..Report::default()
            };
        }
        Report {
            edits,
            visible,
            focused: self.focused,
            recently: self.focused || self.left.is_some_and(|left| left.elapsed() < BELIEVED),
            in_use: self.is_in_use(),
            gauge: self.gauges.contains_key(key),
            folders: self
                .folders
                .keys()
                .filter(|(server, _)| server == key)
                .map(|(_, folder)| folder.clone())
                .collect(),
        }
    }

    fn gauge(&mut self, server: ServerKey, opened: bool) -> bool {
        if opened {
            let count = self.gauges.entry(server).or_default();
            *count += 1;
            *count == 1
        } else if let Some(count) = self.gauges.get_mut(&server) {
            *count -= 1;
            *count == 0 && self.gauges.remove(&server).is_some()
        } else {
            false
        }
    }
}

pub(crate) fn gauge(core: &Core, key: ServerKey, opened: bool) {
    core.looking
        .send_if_modified(|looking| looking.gauge(key, opened));
}

fn is_phone(core: &Core) -> bool {
    core.settings.creation_source == "mobile"
}

pub(crate) fn set_focused(core: &Core, focused: bool) {
    core.looking.send_if_modified(|looking| {
        if looking.focused && !focused {
            looking.left = Some(Instant::now());
        }
        // Whoever comes, or goes on to another program, is there. A window that nobody used for a
        // while loses the keyboard when the computer locks itself.
        if focused || looking.is_in_use() {
            looking.used = Instant::now();
        }
        std::mem::replace(&mut looking.focused, focused) != focused
    });
}

/// Servers hear of it at once only when they took the user for gone.
pub(crate) fn note_use(core: &Core) {
    if is_phone(core) {
        return;
    }
    core.looking.send_if_modified(Looking::note_use);
}

pub(crate) fn set_editing(core: &Core, chat: ChatKey, run: Id, editing: bool) {
    core.looking.send_if_modified(|looking| {
        let edit = (chat, run);
        if editing {
            looking.edits.insert(edit)
        } else {
            looking.edits.remove(&edit)
        }
    });
}

/// Held by a feed for as long as it follows the Git status of a folder.
pub(crate) struct Watched {
    looking: watch::Sender<Looking>,
    folder: (ServerKey, String),
}

impl Watched {
    /// None for every other feed, and for one that does not ask about the remote.
    pub fn by<M: Rpc>(core: &Core, key: &ServerKey, input: &Value) -> Option<Self> {
        if M::METHOD != Method::SubscribeVcsStatus || input["includeRemote"] == false {
            return None;
        }
        let folder = (key.clone(), input["cwd"].as_str()?.to_owned());
        let looking = core.looking.clone();
        looking.send_if_modified(|looking| {
            let feeds = looking.folders.entry(folder.clone()).or_default();
            *feeds += 1;
            *feeds == 1
        });
        Some(Self { looking, folder })
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        self.looking.send_if_modified(|looking| {
            let Some(feeds) = looking.folders.get_mut(&self.folder) else {
                return false;
            };
            *feeds -= 1;
            let last = *feeds == 0;
            if last {
                looking.folders.remove(&self.folder);
            }
            last
        });
    }
}

/// Reports what changed, and while the window can be seen the same again before the server stops
/// believing it. A hidden window reports that once and then has no timer.
pub(crate) async fn run(core: Rc<Core>, key: ServerKey) {
    let Some(mut sessions) = core.with(|state| Some(state.servers.get(&key)?.session.subscribe()))
    else {
        return;
    };
    let mut mode = core.mode.subscribe();
    let mut looking = core.looking.subscribe();
    let mut said: Option<(u64, Report, Instant)> = None;
    loop {
        let (visible, quiet) = {
            let mode = mode.borrow_and_update();
            (mode.is_foreground(), !mode.lists_live())
        };
        let report = looking.borrow_and_update().report(&key, visible);
        let session = sessions.borrow_and_update().clone();
        // The server forgets a window with its connection, so a phone's quiet one says nothing.
        match session.filter(|_| !quiet) {
            None => said = None,
            Some(session) => {
                let old = said.as_ref().is_some_and(|(generation, last, at)| {
                    *generation == session.generation
                        && *last == report
                        && !(visible && at.elapsed() >= AGAIN)
                });
                if !old {
                    let now = Instant::now();
                    tell(&core, &session, &report).await;
                    said = Some((session.generation, report, now));
                }
            }
        }
        let again = async {
            match &said {
                Some((_, _, at)) if visible => tokio::time::sleep_until(*at + AGAIN).await,
                _ => pending().await,
            }
        };
        let over = tokio::select! {
            changed = sessions.changed() => changed.is_err(),
            changed = mode.changed() => changed.is_err(),
            changed = looking.changed() => changed.is_err(),
            () = again => false,
        };
        if over {
            return;
        }
        tokio::time::sleep(SETTLE).await;
    }
}

async fn tell(core: &Core, session: &Session, report: &Report) {
    let known = |answer: Option<bool>| match answer {
        Some(true) => Known::True,
        Some(false) => Known::False,
        None => Known::Unknown,
    };
    let is_phone = is_phone(core);
    let idle = core.looking.borrow().used.elapsed();
    let input = ClientActivityReportInput {
        environment_id: None,
        // One window is enough to tell: the server keeps the reports of each connection apart.
        client_id: "vanish".to_owned(),
        client_kind: if is_phone {
            ClientKind::Mobile
        } else {
            ClientKind::DesktopRenderer
        },
        visible: report.visible,
        focused: report.focused,
        recently_interacted: report.recently,
        idle_ms: (!is_phone).then_some(idle.as_secs_f64() * 1000.0),
        app_state: Some(match (report.visible, report.focused) {
            (true, true) => AppState::Active,
            (true, false) => AppState::Inactive,
            (false, _) => AppState::Background,
        }),
        low_power_mode: Some(known((core.settings.saves_power)())),
        scopes: report
            .folders
            .iter()
            .map(|folder| {
                BackgroundScope::VcsStatus(BackgroundScopeVcsStatus {
                    r#type: lit::VcsStatus,
                    cwd: folder.clone(),
                })
            })
            .chain(report.gauge.then_some(BackgroundScope::Diagnostics(
                BackgroundScopeDiagnostics {
                    r#type: lit::Diagnostics,
                },
            )))
            .collect(),
        ttl_ms: Some(BELIEVED.as_secs_f64() * 1000.0),
        observed_at: time::now(),
        edited_messages: report.edits.clone(),
    };
    let method = methods::ServerReportClientActivity::METHOD.name();
    let answer = tokio::time::timeout(PATIENCE, session.client.call(method, &input)).await;
    // A lost report costs little: the next one comes with the next connection or in a moment.
    drop(answer);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_client_keeps_the_last_mode_and_releases_only_the_last_editor() {
        use crate::{Client, Mode, Options};
        use std::sync::mpsc;

        let client = Client::start(Options::default()).unwrap();
        let jobs = client.jobs();
        let limit = Duration::from_secs(30);
        let (entered, paused) = mpsc::channel();
        let (resume, waiting) = mpsc::channel();
        assert!(
            jobs.try_send(Box::new(move |_| {
                entered.send(()).unwrap();
                waiting.recv_timeout(limit).unwrap();
            }))
            .is_ok()
        );
        paused.recv_timeout(limit).unwrap();
        let key = ServerKey::new("desk");
        let chat = ChatKey::new(key.clone(), "chat");
        let edit = |run: &str, editing| client.set_editing(chat.clone(), run.into(), editing);
        assert!(edit("run", true));
        assert!(edit("run", true));
        let capture = |permit: tokio::sync::mpsc::OwnedPermit<crate::client::Job>| {
            let key = key.clone();
            let (send, received) = mpsc::channel();
            permit.send(Box::new(move |core| {
                let report = core.looking.borrow().report(&key, true);
                send.send((report.edits.len(), core.mode.borrow().clone()))
                    .unwrap();
            }));
            received
        };
        let one = jobs.clone().try_reserve_owned().unwrap();
        let none = jobs.clone().try_reserve_owned().unwrap();
        let mut held = Vec::new();
        while let Ok(permit) = jobs.clone().try_reserve_owned() {
            held.push(permit);
        }
        client.set_mode(Mode::Minimized);
        client.set_mode(Mode::Background(crate::Quiet::default()));
        assert!(!edit("other", true));
        assert!(edit("run", false));
        let first = capture(one);
        assert!(edit("run", false));
        let last = capture(none);
        resume.send(()).unwrap();
        let first = first.recv_timeout(limit).unwrap();
        let last = last.recv_timeout(limit).unwrap();
        drop(held);
        assert!(client.take_changes().busy);
        assert_eq!(
            (first.0, last.0, last.1),
            (1, 0, Mode::Background(crate::Quiet::default()))
        );
    }

    #[test]
    fn only_a_visible_gauge_asks_its_server_for_readings() {
        let mut looking = Looking::default();
        let keys = (0..8)
            .map(|id| ServerKey::new(id.to_string()))
            .collect::<Vec<_>>();
        let active = |looking: &Looking, visible| {
            keys.iter()
                .filter(|key| looking.report(key, visible).gauge)
                .count()
        };
        assert_eq!(active(&looking, true), 0);
        assert!(looking.gauge(keys[3].clone(), true));
        assert!(!looking.gauge(keys[3].clone(), true));
        assert_eq!(active(&looking, true), 1);
        looking.focused = false;
        assert_eq!(active(&looking, true), 1);
        assert_eq!(active(&looking, false), 0);
        assert!(!looking.gauge(keys[3].clone(), false));
        assert!(looking.report(&keys[3], true).gauge);
        assert!(looking.gauge(keys[3].clone(), false));
        assert_eq!(active(&looking, true), 0);
    }

    #[test]
    fn a_window_left_in_front_is_in_use_again_with_the_first_key() {
        let mut looking = Looking::default();
        assert!(!looking.note_use(), "servers know already");
        looking.used = Instant::now().checked_sub(BELIEVED).unwrap();
        assert!(!looking.is_in_use());
        assert!(looking.note_use() && looking.is_in_use());
        looking.focused = false;
        assert!(!looking.note_use() && !looking.is_in_use());
    }
}
