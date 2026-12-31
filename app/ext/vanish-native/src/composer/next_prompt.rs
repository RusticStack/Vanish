//! What the user may want to write next, as the provider of the last answer expects it.

use std::rc::Rc;

use vanish_client::chat::ChatData;
use vanish_client::composer as logic;
use vanish_client::contracts::{
    OrchestrationV2PromptSuggestion as Suggestion, OrchestrationV2SubscribePromptSuggestionInput,
    ThreadId, methods,
};
use vanish_client::{Changes, Client, Feed, FeedEvent, ServerSnapshot};

use super::state::{Shared, Stale};

#[derive(Default)]
pub struct NextPrompt {
    /// Follows the server while a screen shows the chat.
    feed: Option<Feed<Option<Suggestion>>>,
    said: Option<Suggestion>,
    /// The run whose text the user put away.
    dismissed: Option<String>,
}

impl NextPrompt {
    pub fn stop(&mut self) {
        self.feed = None;
        self.said = None;
    }

    pub(super) fn has_dismissal(&self) -> bool {
        self.dismissed.is_some()
    }

    /// Takes what arrived. True when there was something.
    pub fn hear(&mut self, changes: &Changes) -> bool {
        let Some(feed) = &mut self.feed else {
            return false;
        };
        if !changes.feeds.contains(&feed.id) {
            return false;
        }
        while let Some(event) = feed.try_next() {
            if let FeedEvent::Value(said) = event {
                self.said = said;
            }
        }
        true
    }

    fn offered(&self, data: &ChatData) -> Option<String> {
        let said = self.said.as_ref()?;
        let run = said.run_id.as_str();
        (self.dismissed.as_deref() != Some(run) && logic::is_last_answer(data, run))
            .then(|| said.text.clone())
    }
}

impl Shared {
    pub fn read_next_prompt(
        &self,
        client: &Client,
        server: &ServerSnapshot,
        data: Option<&ChatData>,
    ) {
        let config = server.config.as_deref();
        let on = config.is_some_and(|config| config.settings.prompt_suggestions_enabled);
        // A chat has none before its first answer.
        let data = data.filter(|data| on && !data.runs.is_empty());
        let mut local = self.local.borrow_mut();
        let next = &mut local.next_prompt;
        let Some(data) = data else {
            next.stop();
            drop(local);
            self.parts().next_prompt.set(None);
            return;
        };
        if next.feed.is_none()
            && let Some(chat) = self.chat()
            && let Ok(thread_id) = ThreadId::new(&*chat.thread)
        {
            let input = OrchestrationV2SubscribePromptSuggestionInput { thread_id };
            let feed = client.watch::<methods::SubscribePromptSuggestion>(chat.server, &input);
            next.feed = Some(feed);
        }
        let offered = next.offered(data);
        drop(local);
        self.parts().next_prompt.set(offered);
    }

    pub fn dismiss_next_prompt(self: &Rc<Self>) {
        {
            let next = &mut self.local.borrow_mut().next_prompt;
            next.dismissed = next.said.as_ref().map(|said| said.run_id.to_string());
        }
        self.reread(Stale::CHAT);
    }
}
