//! One terminal as a view uses it: a shell at a server, or an invented one.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use tokio::sync::Notify;
use vanish_client::contracts::{TerminalClearInput, methods};
use vanish_client::terminal::{
    Screen, Size, Terminal, TerminalSpec, TerminalState, TerminalStatus, Theme,
};
use vanish_client::{Client, ServerKey};

use super::{RESTARTING, sample};
use crate::live;

/// How many screens stay after their view is gone, so that switching chats shows them at once.
const KEPT: usize = 12;

/// Which terminal: every chat has its own ids.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Key {
    pub server: String,
    pub thread: String,
    pub terminal: String,
}

impl Key {
    pub fn new(server: &str, thread: &str, terminal: &str) -> Self {
        Self {
            server: server.to_owned(),
            thread: thread.to_owned(),
            terminal: terminal.to_owned(),
        }
    }
}

pub enum Shell {
    Live(Terminal),
    Invented(Rc<sample::Sample>),
}

thread_local! {
    /// Screens that no view shows, the last one shown at the end.
    static HIDDEN: RefCell<Vec<(Key, Rc<Shell>)>> = const { RefCell::new(Vec::new()) };
}

/// The terminal for a view that opens, with its screen when that is still held.
pub fn take(key: &Key, project: Option<&str>) -> Rc<Shell> {
    let held = HIDDEN.with_borrow_mut(|hidden| {
        let at = hidden.iter().position(|(held, _)| held == key)?;
        Some(hidden.remove(at).1)
    });
    held.unwrap_or_else(|| {
        Rc::new(match live::client() {
            Some(client) => Shell::Live(
                client.terminal(ServerKey::new(&key.server), spec(&client, key, project)),
            ),
            None => Shell::Invented(sample::open(key)),
        })
    })
}

/// Takes the terminal of a view that closes.
pub fn put(key: Key, shell: Rc<Shell>) {
    shell.hide();
    HIDDEN.with_borrow_mut(|hidden| {
        hidden.push((key, shell));
        if hidden.len() > KEPT {
            hidden.remove(0);
        }
    });
}

/// Lets go of a screen whose terminal is closed.
pub fn forget(key: &Key) {
    HIDDEN.with_borrow_mut(|hidden| hidden.retain(|(held, _)| held != key));
}

/// Where a terminal of a chat starts: in the worktree of its thread, else in its project.
pub fn spec(client: &Client, key: &Key, project: Option<&str>) -> TerminalSpec {
    let server = client.server(&ServerKey::new(&key.server));
    let chats = server.as_ref().map(|server| &server.chats);
    let thread = chats.and_then(|chats| chats.threads.get(key.thread.as_str()));
    let project = thread
        .map(|thread| thread.project_id.as_str())
        .or(project)
        .and_then(|id| chats?.projects.get(id));
    let root = project.map(|project| project.workspace_root.clone());
    let worktree = thread.and_then(|thread| thread.worktree_path.clone());
    let mut env = indexmap::IndexMap::new();
    if let Some(root) = &root {
        env.insert("VANISH_PROJECT_ROOT".to_owned(), root.clone());
    }
    if let Some(worktree) = &worktree {
        env.insert("VANISH_WORKTREE_PATH".to_owned(), worktree.clone());
    }
    TerminalSpec {
        thread: key.thread.as_str().into(),
        terminal: key.terminal.clone(),
        cwd: worktree.clone().or(root),
        worktree_path: worktree,
        env,
        stop_on_settle: false,
    }
}

impl Shell {
    /// Follows the output and starts a shell when none runs. `wake` hears when to read again.
    pub fn show(&self, size: Size, cell: (u16, u16), theme: Theme, wake: Arc<Notify>) {
        match self {
            Self::Live(terminal) => terminal.show(size, cell, theme, move || wake.notify_one()),
            Self::Invented(sample) => sample.show(size, wake),
        }
    }

    pub fn hide(&self) {
        match self {
            Self::Live(terminal) => terminal.hide(),
            Self::Invented(sample) => sample.hide(),
        }
    }

    pub fn resize(&self, size: Size) {
        match self {
            Self::Live(terminal) => terminal.resize(size),
            Self::Invented(sample) => sample.read(|screen| screen.resize(size)),
        }
    }

    /// Reads or changes the screen. Be brief: output waits meanwhile.
    pub fn read<R>(&self, read: impl FnOnce(&mut Screen) -> R) -> R {
        match self {
            Self::Live(terminal) => terminal.read(read),
            Self::Invented(sample) => sample.read(read),
        }
    }

    pub fn state(&self) -> TerminalState {
        match self {
            Self::Live(terminal) => terminal.state(),
            Self::Invented(sample) => sample.state(),
        }
    }

    /// Sends text to the program.
    pub fn write(&self, text: String) {
        match self {
            Self::Live(terminal) => terminal.write(text),
            Self::Invented(sample) => sample.write(&text),
        }
    }

    /// Sends what the mouse did. The old reports have one byte per character.
    pub fn report(&self, report: String, bytes: bool) {
        match self {
            Self::Live(terminal) if bytes => terminal.write_bytes(report),
            Self::Live(terminal) => terminal.write(report),
            Self::Invented(_) => {}
        }
    }

    /// Empties the screen and the history, and has the shell write its prompt again.
    pub async fn clear(&self, key: &Key) -> Result<(), String> {
        match self {
            Self::Live(terminal) => {
                let input = TerminalClearInput {
                    thread_id: key.thread.clone(),
                    terminal_id: key.terminal.clone(),
                };
                let at = ServerKey::new(&key.server);
                live::command(|client| client.call::<methods::TerminalClear>(at, &input)).await?;
                if terminal.state().status == TerminalStatus::Running {
                    terminal.write("\x0c".to_owned());
                }
            }
            Self::Invented(sample) => sample.write("\x0c"),
        }
        Ok(())
    }

    /// Ends the shell, if one runs, so that the next [`Shell::show`] starts another.
    pub async fn end(&self, key: &Key) -> Result<(), String> {
        match self {
            Self::Live(terminal) => {
                let runs = matches!(
                    terminal.state().status,
                    TerminalStatus::Starting | TerminalStatus::Running
                );
                if !runs {
                    return Ok(());
                }
                RESTARTING.with_borrow_mut(|all| all.insert(key.clone()));
                let ended = super::end(key, false).await;
                if ended.is_err() {
                    RESTARTING.with_borrow_mut(|all| all.remove(key));
                }
                ended
            }
            Self::Invented(sample) => {
                sample.restart();
                Ok(())
            }
        }
    }
}
