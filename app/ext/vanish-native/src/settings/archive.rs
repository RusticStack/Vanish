//! Archived threads. A client does not hold them: they are asked for while a page shows them.

use std::cell::RefCell;
use std::collections::BTreeMap;

use nsh_core::prelude::*;
use vanish_client::contracts::{OrchestrationV2GetArchivedShellSnapshotInput, methods};
use vanish_client::settings::archive::{self, Archived, Place, Row};
use vanish_client::{Changes, ChatKey, Client, Phase, ServerKey, ServerSnapshot, ThreadCommand};

use super::SettingsScope;
use super::projects::{self, ChosenMark};
use crate::live::{self, Listening};

/// A line of the page: a project, or a thread below it.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ArchivedRow {
    /// Names the line.
    pub key: String,
    /// Its server.
    pub server: String,
    /// The thread; none for the heading of a project.
    pub thread: Option<String>,
    /// The title of the thread or the project.
    pub title: String,
    /// The server's name, when several are in view.
    pub place: Option<String>,
    /// The icon somebody chose for the project.
    pub mark: Option<ChosenMark>,
    /// The address of the project's picture.
    pub picture: Option<String>,
    /// Epoch milliseconds.
    pub archived_at: f64,
    /// Epoch milliseconds.
    pub created_at: f64,
    /// The last one of its project.
    pub last: bool,
}

/// What the page shows.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ArchiveView {
    /// Projects, each followed by its threads.
    pub rows: Vec<ArchivedRow>,
    /// How many threads there are without the search.
    pub total: u32,
    /// A server has not answered yet.
    pub loading: bool,
    /// Servers whose list did not come, and why.
    pub problems: Vec<String>,
}

struct Watcher {
    id: u64,
    scope: SettingsScope,
    query: String,
    held: ArchiveView,
    listener: Callback<ArchiveView>,
}

/// What is known of one server.
#[derive(Default)]
struct Held {
    archived: Option<Archived>,
    problem: Option<String>,
    asking: bool,
    /// Something changed while it was asked.
    stale: bool,
}

#[derive(Default)]
struct State {
    servers: BTreeMap<ServerKey, Held>,
    watchers: Vec<Watcher>,
    last_id: u64,
    hears: Option<Listening>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn with<T>(work: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|state| work(&mut state.borrow_mut()))
}

fn in_view(scope: &SettingsScope, server: &ServerKey) -> bool {
    scope
        .server
        .as_deref()
        .is_none_or(|wanted| wanted == server.as_str())
}

/// Asks a server for its archived threads.
fn ask(client: &Client, server: &ServerKey) {
    let connected = client
        .server(server)
        .is_some_and(|known| known.connection.phase == Phase::Connected);
    let wanted = with(|state| {
        let wanted = state
            .watchers
            .iter()
            .any(|watcher| in_view(&watcher.scope, server));
        if !connected || !wanted {
            return false;
        }
        let held = state.servers.entry(server.clone()).or_default();
        held.stale = held.asking;
        !std::mem::replace(&mut held.asking, true)
    });
    if !wanted {
        return;
    }
    let input = OrchestrationV2GetArchivedShellSnapshotInput::default();
    let answer = client.call::<methods::GetArchivedShellSnapshot>(server.clone(), &input);
    let server = server.clone();
    live::keep_running(async move {
        let answer = answer.await.map(Archived::read);
        let stale = with(|state| {
            let Some(held) = state.servers.get_mut(&server) else {
                return false;
            };
            held.asking = false;
            match answer {
                Ok(archived) => {
                    held.archived = Some(archived);
                    held.problem = None;
                }
                Err(error) => held.problem = Some(error.to_string()),
            }
            std::mem::take(&mut held.stale)
        });
        let Some(client) = live::client() else {
            return;
        };
        if stale {
            ask(&client, &server);
        }
        post(&client);
    });
}

fn view(state: &State, client: &Client, scope: &SettingsScope, query: &str) -> ArchiveView {
    let servers: Vec<_> = client
        .servers()
        .into_iter()
        .filter(|server| in_view(scope, &server.key))
        .collect();
    let several = servers.len() > 1;
    let mut view = ArchiveView::default();
    let mut seen = Vec::new();
    for server in &servers {
        let held = state.servers.get(&server.key);
        let archived = held.and_then(|held| held.archived.as_ref());
        if let Some(archived) = archived {
            seen.push((server, archived));
        }
        if let Some(problem) = held.and_then(|held| held.problem.as_ref()) {
            view.problems.push(format!("{}: {problem}", server.label));
        } else if archived.is_none() {
            if server.connection.phase == Phase::Connected {
                view.loading = true;
            } else {
                view.problems
                    .push(format!("{} is not connected.", server.label));
            }
        }
    }
    let live: Vec<_> = seen
        .iter()
        .map(|(server, _)| {
            let tags = archive::hidden_tags(server.config.as_deref());
            let is_hidden = move |thread: &str| has_tag(server, thread, &tags);
            (move |thread: &str| is_live(server, thread), is_hidden)
        })
        .collect();
    let places: Vec<_> = seen
        .iter()
        .zip(&live)
        .map(|((server, archived), (is_live, is_hidden))| Place {
            server: server.key.as_str(),
            label: several.then_some(server.label.as_str()),
            config: server.config.as_deref(),
            archived,
            is_live,
            is_hidden,
        })
        .collect();
    let (rows, total) = archive::rows(&places, scope.project.as_deref(), query);
    view.rows = rows.into_iter().map(ArchivedRow::from).collect();
    view.total = u32::try_from(total).unwrap_or(u32::MAX);
    view
}

fn is_live(server: &ServerSnapshot, thread: &str) -> bool {
    let row = server.chats.threads.get(thread);
    row.is_some_and(|row| row.archived_at.is_none())
}

fn has_tag(server: &ServerSnapshot, thread: &str, tags: &std::collections::HashSet<&str>) -> bool {
    let row = server.chats.threads.get(thread);
    row.and_then(|row| row.tags.as_ref())
        .is_some_and(|own| own.0.iter().any(|tag| tags.contains(tag.trim())))
}

#[allow(clippy::cast_precision_loss)]
impl From<Row> for ArchivedRow {
    fn from(row: Row) -> Self {
        match row {
            Row::Project {
                server,
                id,
                title,
                place,
                folder,
                icon,
                favicon,
            } => Self {
                key: format!("{server}/project/{id}"),
                picture: if icon.is_none() {
                    projects::picture(&ServerKey::new(&server), &folder, favicon, || {
                        if let Some(client) = live::client() {
                            post(&client);
                        }
                    })
                } else {
                    None
                },
                server,
                title,
                place,
                mark: icon.as_ref().map(ChosenMark::from),
                ..Self::default()
            },
            Row::Thread {
                server,
                id,
                title,
                archived_at,
                created_at,
                last,
            } => Self {
                key: format!("{server}/{id}"),
                server,
                thread: Some(id),
                title,
                archived_at: archived_at as f64,
                created_at: created_at as f64,
                last,
                ..Self::default()
            },
        }
    }
}

/// Tells each page what differs from what it heard last.
fn post(client: &Client) {
    with(|state| {
        let views: Vec<_> = state
            .watchers
            .iter()
            .map(|watcher| view(state, client, &watcher.scope, &watcher.query))
            .collect();
        for (watcher, now) in state.watchers.iter_mut().zip(views) {
            if watcher.held != now {
                watcher.held = now.clone();
                live::tell(&watcher.listener, now);
            }
        }
    });
}

fn take(client: &Client, changes: &Changes) {
    let mut touched = changes.server_list;
    for (key, what) in &changes.servers {
        // What left the list of live threads may be in the archive now.
        if what.connection || what.chats_reset || !what.chats_removed.is_empty() {
            ask(client, key);
            touched = true;
        }
        touched |= what.config
            || with(|state| {
                let held = state.servers.get(key);
                let archived = held.and_then(|held| held.archived.as_ref());
                archived
                    .is_some_and(|archived| what.chats.iter().any(|thread| archived.has(thread)))
            });
    }
    if changes.server_list {
        with(|state| state.servers.retain(|key, _| client.server(key).is_some()));
        for server in client.servers() {
            if with(|state| !state.servers.contains_key(&server.key)) {
                ask(client, &server.key);
            }
        }
    }
    if touched {
        post(client);
    }
}

async fn send(server: String, thread: String, command: ThreadCommand) -> Result<(), String> {
    let server = ServerKey::new(server);
    let chat = ChatKey::new(server.clone(), thread.as_str());
    live::command(|client| client.thread_command(chat, command)).await?;
    with(|state| {
        let held = state.servers.get_mut(&server);
        if let Some(archived) = held.and_then(|held| held.archived.as_mut()) {
            archived.forget(&thread);
        }
    });
    if let Some(client) = live::client() {
        post(&client);
    }
    Ok(())
}

/// Archived threads.
#[module]
pub struct Archive;

#[module]
impl Archive {
    /// Hears the archived threads in scope that a search finds, now and whenever they change.
    pub fn on_change(
        scope: SettingsScope,
        query: String,
        #[args(view)] listener: Callback<ArchiveView>,
    ) -> Stop {
        let client = live::client();
        let id = with(|state| {
            state.last_id += 1;
            state.watchers.push(Watcher {
                id: state.last_id,
                scope: scope.clone(),
                query,
                held: ArchiveView::default(),
                listener: listener.clone(),
            });
            state.last_id
        });
        if let Some(client) = client {
            if with(|state| state.hears.is_none()) {
                let hears = live::listen(take);
                with(|state| state.hears = Some(hears));
            }
            for server in client.servers() {
                let known = with(|state| {
                    let held = state.servers.get(&server.key);
                    held.is_some_and(|held| held.archived.is_some())
                });
                if !known {
                    ask(&client, &server.key);
                }
            }
            with(|state| {
                let Some(at) = state.watchers.iter().position(|watcher| watcher.id == id) else {
                    return;
                };
                let watcher = &state.watchers[at];
                let now = view(state, &client, &watcher.scope, &watcher.query);
                state.watchers[at].held = now.clone();
                live::tell(&listener, now);
            });
        }
        Stop::new(move || {
            let ended = with(|state| {
                state.watchers.retain(|watcher| watcher.id != id);
                // A search changes the listener, so what is loaded stays a moment.
                state.watchers.is_empty()
            });
            if ended {
                live::keep_running(async {
                    // The listener's end cannot stop the client's own listening in its call.
                    let ended = with(|state| {
                        if !state.watchers.is_empty() {
                            return None;
                        }
                        state.servers.clear();
                        state.hears.take()
                    });
                    drop(ended);
                });
            }
        })
    }

    /// Asks again the servers whose list did not come.
    pub fn retry() {
        let Some(client) = live::client() else {
            return;
        };
        let failed: Vec<ServerKey> = with(|state| {
            let servers = state.servers.iter();
            servers
                .filter(|(_, held)| held.problem.is_some())
                .map(|(key, _)| key.clone())
                .collect()
        });
        for server in &failed {
            ask(&client, server);
        }
    }

    /// Brings a thread back.
    pub async fn unarchive(server: String, thread: String) -> Result<(), String> {
        send(server, thread, ThreadCommand::Unarchive).await
    }

    /// Deletes a thread and its history.
    pub async fn remove(server: String, thread: String) -> Result<(), String> {
        let command = ThreadCommand::Delete {
            only_if_unused: false,
        };
        send(server, thread, command).await
    }
}
