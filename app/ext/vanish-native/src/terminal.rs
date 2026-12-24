//! The terminals of chats: the list of one chat, what is done to them, and the view of one.
//!
//! `vanish-client` keeps their screens and prints on them away from this thread; here a screen is
//! read when it is drawn. With invented data the shells are those of `sample`.

mod paint;
mod sample;
mod shapes;
mod shell;
mod touch;
mod view;

use std::cell::RefCell;
use std::collections::HashSet;

use nsh_core::prelude::*;
use vanish_client::contracts::{
    Empty, TerminalCloseInput, TerminalMetadataStreamEvent as Metadata, TerminalOpenInput,
    TerminalSessionStatus, TerminalSummary, TerminalWriteInput, methods,
};
use vanish_client::{FeedEvent, ServerKey};

use crate::live::{self, LiveFeed};
use shell::Key;
pub use view::TerminalView;

/// What the nshm exports for terminals.
pub fn register(registry: &mut Registry) {
    registry
        .module::<Terminals>()
        .class::<TerminalList>()
        .register::<TerminalView>();
}

/// One terminal of a chat, as its server lists it.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct TerminalInfo {
    /// Its id, for this chat only.
    pub id: String,
    /// What runs in it, else its name.
    pub label: String,
    /// Its shell is there.
    pub running: bool,
    /// The shell runs something.
    pub busy: bool,
    /// How the shell ended; null while it runs.
    pub exit_code: Option<f64>,
}

/// The terminals of a chat.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct TerminalListing {
    /// Another one after the server started anew.
    pub run: String,
    /// In the order they were opened.
    pub terminals: Vec<TerminalInfo>,
}

/// A command to run in a terminal.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct TerminalCommand {
    /// What runs; it can have several lines.
    pub text: String,
    /// An action of the project, which the shell does not remember where it can be told so.
    pub action: bool,
    /// Its shell ends when the chat settles.
    pub stop_on_settle: bool,
}

impl TerminalCommand {
    /// What is typed for it. Bash, zsh and fish leave a line that begins with a space out of their
    /// history. Lines end in CR, the byte Enter sends: PowerShell does not run a line on a LF.
    fn typed(&self) -> String {
        let space = if self.action { " " } else { "" };
        let lines = self.text.replace("\r\n", "\n").replace('\n', "\r");
        format!("{space}{lines}\r")
    }
}

thread_local! {
    /// Terminals whose shell is replaced: the server reports them gone for a moment.
    static RESTARTING: RefCell<HashSet<Key>> = RefCell::new(HashSet::new());
}

/// An exit code as JavaScript has it. Windows' codes are 32 bits wide, so nothing is lost.
#[allow(clippy::cast_precision_loss)]
fn number(code: Option<i64>) -> Option<f64> {
    code.map(|code| code as f64)
}

impl From<TerminalSummary> for TerminalInfo {
    fn from(summary: TerminalSummary) -> Self {
        Self {
            running: matches!(
                summary.status,
                TerminalSessionStatus::Starting | TerminalSessionStatus::Running
            ),
            id: summary.terminal_id,
            label: summary.label,
            busy: summary.has_running_subprocess,
            exit_code: number(summary.exit_code),
        }
    }
}

fn follow(
    listing: &mut Option<TerminalListing>,
    event: FeedEvent<Metadata>,
    server: &str,
    thread: &str,
) {
    let event = match event {
        FeedEvent::Value(event) => event,
        // A snapshot follows; until then the old list is better than none.
        FeedEvent::Restarted => return,
        FeedEvent::Failed(error) => {
            eprintln!("vanish: the terminals of a server are not listed: {error}");
            return;
        }
    };
    match event {
        Metadata::Snapshot(snapshot) => {
            *listing = Some(TerminalListing {
                run: snapshot.manager_id.unwrap_or_default(),
                terminals: snapshot
                    .terminals
                    .into_iter()
                    .filter(|terminal| terminal.thread_id == thread)
                    .map(TerminalInfo::from)
                    .collect(),
            });
        }
        Metadata::Upsert(event) if event.terminal.thread_id == thread => {
            let Some(listing) = listing else { return };
            RESTARTING.with_borrow_mut(|all| {
                all.remove(&Key::new(server, thread, &event.terminal.terminal_id));
            });
            let info = TerminalInfo::from(event.terminal);
            match listing.terminals.iter_mut().find(|held| held.id == info.id) {
                Some(held) => *held = info,
                None => listing.terminals.push(info),
            }
        }
        Metadata::Remove(event) if event.thread_id == thread => {
            let Some(listing) = listing else { return };
            let restarting = RESTARTING
                .with_borrow(|all| all.contains(&Key::new(server, thread, &event.terminal_id)));
            if !restarting {
                listing
                    .terminals
                    .retain(|held| held.id != event.terminal_id);
            } else if let Some(held) = listing
                .terminals
                .iter_mut()
                .find(|held| held.id == event.terminal_id)
            {
                held.running = false;
                held.busy = false;
            }
        }
        _ => {}
    }
}

/// The terminals of one chat, as they come and go.
#[class]
pub struct TerminalList(Source);

enum Source {
    Live(LiveFeed<Option<TerminalListing>>),
    Invented { server: String, thread: String },
}

#[class]
impl TerminalList {
    /// Follows the terminals of a chat.
    pub fn new(server: String, thread: String) -> Self {
        if live::client().is_none() {
            return Self(Source::Invented { server, thread });
        }
        let key = ServerKey::new(&server);
        Self(Source::Live(LiveFeed::new::<
            methods::SubscribeTerminalMetadata,
        >(
            key,
            &Empty::default(),
            move |listing, event| follow(listing, event, &server, &thread),
        )))
    }

    /// The list, or null before the server sent it.
    pub fn now(&self) -> Option<TerminalListing> {
        match &self.0 {
            Source::Live(feed) => feed.now(),
            Source::Invented { server, thread } => Some(sample::listing(server, thread)),
        }
    }

    /// Hears every later list.
    pub fn on_change(&self, #[args(listing)] listener: Callback<Option<TerminalListing>>) -> Stop {
        match &self.0 {
            Source::Live(feed) => feed.on_change(listener),
            Source::Invented { server, thread } => {
                sample::on_change(server.clone(), thread.clone(), listener)
            }
        }
    }
}

/// What is done to the terminals of a chat.
#[module]
pub struct Terminals;

#[module]
impl Terminals {
    /// Ends the shell and what runs in it, and forgets the history.
    pub async fn close(server: String, thread: String, terminal: String) -> Result<(), String> {
        let key = Key::new(&server, &thread, &terminal);
        shell::forget(&key);
        if live::client().is_none() {
            sample::close(&key);
            return Ok(());
        }
        end(&key, true).await
    }

    /// Runs a command in a shell, which is started when there is none.
    pub async fn run(
        server: String,
        thread: String,
        project: Option<String>,
        terminal: String,
        command: TerminalCommand,
    ) -> Result<(), String> {
        let key = Key::new(&server, &thread, &terminal);
        let Some(client) = live::client() else {
            sample::open(&key).write(&command.typed());
            return Ok(());
        };
        let spec = shell::spec(&client, &key, project.as_deref());
        let Some(cwd) = spec.cwd else {
            return Err("This chat has no folder to run it in.".to_owned());
        };
        let open = TerminalOpenInput {
            thread_id: thread.clone(),
            terminal_id: terminal.clone(),
            cwd,
            worktree_path: Some(spec.worktree_path),
            cols: None,
            rows: None,
            env: Some(spec.env),
            provider_instance_id: None,
            stop_on_settle: Some(command.stop_on_settle),
        };
        let at = ServerKey::new(&server);
        live::command(|client| client.call::<methods::TerminalOpen>(at.clone(), &open)).await?;
        let write = TerminalWriteInput {
            thread_id: thread,
            terminal_id: terminal,
            data: command.typed(),
            bracketed_paste: None,
            plain_write: None,
            binary: None,
            reply: None,
            expected_pid: None,
        };
        live::command(|client| client.call::<methods::TerminalWrite>(at, &write)).await?;
        Ok(())
    }
}

/// Ends a shell at its server.
async fn end(key: &Key, delete_history: bool) -> Result<(), String> {
    let input = TerminalCloseInput {
        thread_id: key.thread.clone(),
        terminal_id: Some(key.terminal.clone()),
        delete_history: Some(delete_history),
    };
    let at = ServerKey::new(&key.server);
    live::command(|client| client.call::<methods::TerminalClose>(at, &input)).await?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn event(json: serde_json::Value) -> FeedEvent<Metadata> {
        FeedEvent::Value(serde_json::from_value(json).unwrap())
    }

    fn terminal(thread: &str, id: &str, status: &str) -> serde_json::Value {
        serde_json::json!({
            "threadId": thread, "terminalId": id, "cwd": "/w", "worktreePath": null,
            "status": status, "pid": 7, "exitCode": null, "exitSignal": null,
            "hasRunningSubprocess": false, "label": id, "updatedAt": "2026-01-01T00:00:00.000Z",
        })
    }

    fn ids(listing: &Option<TerminalListing>) -> Vec<(String, bool)> {
        let all = &listing.as_ref().unwrap().terminals;
        all.iter()
            .map(|info| (info.id.clone(), info.running))
            .collect()
    }

    #[test]
    fn a_command_is_typed_line_by_line() {
        let command = |action| TerminalCommand {
            text: "cd app\r\nnpm test".into(),
            action,
            stop_on_settle: false,
        };
        assert_eq!(command(false).typed(), "cd app\rnpm test\r");
        assert_eq!(command(true).typed(), " cd app\rnpm test\r");
    }

    #[test]
    fn a_listing_holds_only_the_terminals_of_its_chat() {
        let mut listing = None;
        let mut hear = |json| {
            follow(&mut listing, event(json), "s", "a");
            listing.clone()
        };
        hear(
            serde_json::json!({ "type": "snapshot", "managerId": "m", "terminals": [
            terminal("a", "term-1", "running"), terminal("b", "term-2", "running"),
        ] }),
        );
        hear(
            serde_json::json!({ "type": "upsert", "terminal": terminal("a", "term-3", "running") }),
        );
        let now =
            hear(serde_json::json!({ "type": "remove", "threadId": "b", "terminalId": "term-1" }));
        assert_eq!(
            ids(&now),
            [("term-1".into(), true), ("term-3".into(), true)]
        );
        let now =
            hear(serde_json::json!({ "type": "remove", "threadId": "a", "terminalId": "term-1" }));
        assert_eq!(ids(&now), [("term-3".into(), true)]);
    }

    #[test]
    fn a_terminal_that_restarts_stays_listed() {
        let mut listing = None;
        let mut hear = |json| {
            follow(&mut listing, event(json), "s", "a");
            listing.clone()
        };
        hear(
            serde_json::json!({ "type": "snapshot", "terminals": [terminal("a", "term-1", "running")] }),
        );
        RESTARTING.with_borrow_mut(|all| all.insert(Key::new("s", "a", "term-1")));
        let gone = serde_json::json!({ "type": "remove", "threadId": "a", "terminalId": "term-1" });
        assert_eq!(ids(&hear(gone.clone())), [("term-1".into(), false)]);
        let now = hear(
            serde_json::json!({ "type": "upsert", "terminal": terminal("a", "term-1", "starting") }),
        );
        assert_eq!(ids(&now), [("term-1".into(), true)]);
        assert_eq!(ids(&hear(gone)), []);
    }
}
