//! Commands that run on after the turn that started them.

use std::path::Path;

use indexmap::IndexMap;
use serde_json::{Value, json};
use tokio::time::Instant;
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2PendingBackgroundTask, OrchestrationV2TurnItemStatus as Status,
};

use super::records::{Records, read};
use super::tools::{self, Call};
use super::turns::{HOLD, OVERSLEPT};
use crate::model::Update;
use crate::sessions::bridge::Position;

pub(super) struct Detached {
    pub call: Call,
    /// Of its turn, whose row still changes.
    pub records: Records,
    pub native_id: String,
    pub position: Position,
    /// Its last word, while the thread waits for its end.
    pub awaited: Option<Instant>,
}

impl Detached {
    fn show(&self, id: &str, cwd: &Path, now: DateTimeUtc) -> [Update; 2] {
        let place = (self.native_id.as_str(), id, self.position);
        let [node, mut item] = tools::rows(&self.records, place, &self.call, cwd, now);
        // Its run may no longer listen.
        if let Update::TurnItemUpdated { session_scoped, .. } = &mut item {
            *session_scoped = Some(true);
        }
        [node, item]
    }
}

/// By the id of the call. One that ended stays until a turn shows what followed.
#[derive(Default)]
pub(super) struct Background(IndexMap<String, Detached>);

impl Background {
    pub(super) fn add(&mut self, commands: Vec<(String, Detached)>) {
        self.0.extend(commands);
    }

    fn open(&self) -> impl Iterator<Item = &Detached> {
        self.0.values().filter(|command| command.call.is_open())
    }

    pub(super) fn is_running(&self) -> bool {
        self.open().next().is_some()
    }

    pub(super) fn is_awaited(&self) -> bool {
        self.open().any(|command| command.awaited.is_some())
    }

    /// What the thread waits for.
    pub(super) fn tasks(&self) -> Vec<OrchestrationV2PendingBackgroundTask> {
        self.0
            .iter()
            .filter(|(_, command)| command.awaited.is_some())
            .filter_map(|(id, command)| {
                let state = &command.call.state;
                let text = state
                    .command()
                    .or_else(|| state.text_field("title").map(str::to_owned));
                read(json!({
                    "taskId": id, "kind": "command", "description": text, "awaited": true,
                }))
            })
            .collect()
    }

    /// Shows an update of one of the commands, and tells whether that was its end. `None` when
    /// it is about something else.
    pub(super) fn update(
        &mut self,
        update: &Value,
        cwd: &Path,
        now: DateTimeUtc,
    ) -> Option<(Option<[Update; 2]>, bool)> {
        if !matches!(
            update["sessionUpdate"].as_str(),
            Some("tool_call" | "tool_call_update")
        ) {
            return None;
        }
        let id = update["toolCallId"].as_str()?.trim();
        let command = self.0.get_mut(id)?;
        let was_open = command.call.is_open();
        if let Some(last_word) = &mut command.awaited {
            *last_word = Instant::now();
        }
        let shown = command
            .call
            .update(update)
            .then(|| command.show(id, cwd, now));
        Some((shown, was_open && !command.call.is_open()))
    }

    pub(super) fn forget_ended(&mut self) {
        self.0.retain(|_, command| command.call.is_open());
    }

    /// Ends all of them with the agent's process.
    pub(super) fn end(&mut self, status: Status, cwd: &Path, now: DateTimeUtc) -> Vec<Update> {
        std::mem::take(&mut self.0)
            .into_iter()
            .filter(|(_, command)| command.call.is_open())
            .flat_map(|(id, mut command)| {
                command.call.ended = Some(status);
                command.show(&id, cwd, now)
            })
            .collect()
    }

    /// When the thread stops waiting for a silent command, such as one that reads its input.
    pub(super) fn due(&self) -> Option<Instant> {
        let words = self.open().filter_map(|command| command.awaited);
        words.min().map(|last_word| last_word + HOLD)
    }

    /// True when the thread no longer waits for one of them.
    pub(super) fn give_up(&mut self, at: Instant) -> bool {
        let mut any = false;
        for command in self.0.values_mut().filter(|command| command.call.is_open()) {
            let silent = command
                .awaited
                .and_then(|last_word| at.checked_duration_since(last_word + HOLD));
            match silent {
                // The computer slept meanwhile.
                Some(late) if late > OVERSLEPT => command.awaited = Some(at),
                Some(_) => {
                    command.awaited = None;
                    any = true;
                }
                None => {}
            }
        }
        any
    }
}
