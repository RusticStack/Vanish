//! The output of a command while it runs.

use std::cell::RefCell;

use nsh_core::prelude::*;
use vanish_ansi::{Output, TerminalOutput};
use vanish_client::contracts::{
    OrchestrationV2CommandOutputFrameKind as FrameKind, OrchestrationV2SubscribeCommandOutputInput,
    methods,
};
use vanish_client::{FeedEvent, ServerKey};

use super::detail::{ChatOutputText, painted};
use super::rows::shared;
use crate::live::LiveFeed;

/// How much of the end is shown while more comes, in UTF-16 units: each step draws all of it.
const TAIL: usize = 16 * 1024;

/// What a running command printed so far.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ChatLiveOutput {
    pub output: ChatOutputText,
    /// Something arrived.
    pub started: bool,
    pub error: Option<SharedString>,
}

/// Follows what a running command prints.
#[class]
pub struct ChatOutput(LiveFeed<ChatLiveOutput>);

#[class]
impl ChatOutput {
    /// Follows a command of a chat by its item.
    pub fn new(server: String, thread: String, item: String) -> Result<ChatOutput, String> {
        let input = serde_json::json!({ "threadId": thread, "itemId": item });
        let input: OrchestrationV2SubscribeCommandOutputInput =
            serde_json::from_value(input).map_err(|error| error.to_string())?;
        let screen = RefCell::new(TerminalOutput::with_tail_chars(TAIL));
        let feed = LiveFeed::new::<methods::SubscribeCommandOutput>(
            ServerKey::new(server),
            &input,
            move |state: &mut ChatLiveOutput, event| match event {
                FeedEvent::Value(frame) => {
                    let mut screen = screen.borrow_mut();
                    if matches!(frame.kind, FrameKind::Replace) {
                        *screen = TerminalOutput::with_tail_chars(TAIL);
                    }
                    if frame.truncated {
                        screen.mark_truncated();
                    }
                    screen.append(&frame.text);
                    *state = ChatLiveOutput {
                        output: painted(&Output {
                            text: screen.text().to_owned(),
                            truncated: screen.truncated(),
                        }),
                        started: true,
                        error: None,
                    };
                }
                // The next value replaces everything.
                FeedEvent::Restarted => {}
                FeedEvent::Failed(error) => state.error = Some(shared(error.to_string())),
            },
        );
        Ok(ChatOutput(feed))
    }

    /// The output so far.
    pub fn now(&self) -> ChatLiveOutput {
        self.0.now()
    }

    /// Hears every later state.
    pub fn on_change(&self, #[args(output)] listener: Callback<ChatLiveOutput>) -> Stop {
        self.0.on_change(listener)
    }
}
