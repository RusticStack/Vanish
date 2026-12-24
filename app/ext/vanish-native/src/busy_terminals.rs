//! The terminals of a server in which a program runs, for the mark on their chats.

use nsh_core::prelude::*;
use vanish_client::contracts::{
    Empty, TerminalMetadataStreamEvent as Metadata, TerminalSessionStatus, TerminalSummary, methods,
};
use vanish_client::{FeedEvent, ServerKey};

use crate::live::LiveFeed;

/// The terminals of a chat in which a program runs.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BusyTerminals {
    pub thread: String,
    /// Their ids, never empty.
    pub terminals: Vec<String>,
}

fn is_busy(terminal: &TerminalSummary) -> bool {
    terminal.status == TerminalSessionStatus::Running && terminal.has_running_subprocess
}

fn set(all: &mut Vec<BusyTerminals>, thread: &str, terminal: &str, busy: bool) {
    let at = all.iter().position(|chat| chat.thread == thread);
    match (at, busy) {
        (Some(at), true) => {
            let terminals = &mut all[at].terminals;
            if !terminals.iter().any(|held| held == terminal) {
                terminals.push(terminal.to_owned());
            }
        }
        (None, true) => all.push(BusyTerminals {
            thread: thread.to_owned(),
            terminals: vec![terminal.to_owned()],
        }),
        (Some(at), false) => {
            all[at].terminals.retain(|held| held != terminal);
            if all[at].terminals.is_empty() {
                all.remove(at);
            }
        }
        (None, false) => {}
    }
}

fn follow(all: &mut Vec<BusyTerminals>, event: FeedEvent<Metadata>) {
    match event {
        FeedEvent::Value(Metadata::Snapshot(snapshot)) => {
            all.clear();
            for terminal in snapshot
                .terminals
                .iter()
                .filter(|terminal| is_busy(terminal))
            {
                set(all, &terminal.thread_id, &terminal.terminal_id, true);
            }
        }
        FeedEvent::Value(Metadata::Upsert(event)) => {
            let terminal = &event.terminal;
            set(
                all,
                &terminal.thread_id,
                &terminal.terminal_id,
                is_busy(terminal),
            );
        }
        FeedEvent::Value(Metadata::Remove(event)) => {
            set(all, &event.thread_id, &event.terminal_id, false);
        }
        // A snapshot follows.
        FeedEvent::Restarted => {}
        FeedEvent::Failed(error) => {
            eprintln!("vanish: the running terminals of a server are not known: {error}");
        }
    }
}

/// The chats of one server in whose terminals a program runs.
#[class]
pub struct BusyTerminalFeed(LiveFeed<Vec<BusyTerminals>>);

#[class]
impl BusyTerminalFeed {
    /// Follows a server.
    pub fn new(server: String) -> Self {
        Self(LiveFeed::new::<methods::SubscribeTerminalMetadata>(
            ServerKey::new(server),
            &Empty::default(),
            follow,
        ))
    }

    /// The chats, empty before the server sent them.
    pub fn now(&self) -> Vec<BusyTerminals> {
        self.0.now()
    }

    /// Hears every later state.
    pub fn on_change(&self, #[args(chats)] listener: Callback<Vec<BusyTerminals>>) -> Stop {
        self.0.on_change(listener)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_is_listed_while_a_program_runs_in_one_of_its_terminals() {
        let mut all = Vec::new();
        set(&mut all, "a", "1", true);
        set(&mut all, "a", "2", true);
        set(&mut all, "a", "2", true);
        set(&mut all, "b", "1", false);
        assert_eq!(
            all,
            [BusyTerminals {
                thread: "a".into(),
                terminals: vec!["1".into(), "2".into()]
            }]
        );
        set(&mut all, "a", "1", false);
        set(&mut all, "a", "2", false);
        assert!(all.is_empty());
    }
}
