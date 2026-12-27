//! What one chat used, for the card beside it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use nsh_core::prelude::*;
use vanish_client::contracts::{ThreadId, UsageThread, UsageThreadInput, methods};
use vanish_client::usage as told;
use vanish_client::{Changes, ChatKey, Client, Phase, ServerKey};

use super::shown::{UsageByModel, UsageTokens};
use crate::live::{self, Listening, LiveValue};

/// What a chat and its subagents have used since it began.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ThreadUsed {
    /// The models, the dearest first; empty while nothing is known.
    pub models: Vec<UsageByModel>,
    /// The cost at API prices; missing when no price is known.
    pub cost: Option<f64>,
    /// The tokens of all models.
    pub tokens: UsageTokens,
    /// The cost leaves out what has no known price.
    pub partly_priced: bool,
    /// Its server may not read the files of the account yet.
    pub needs_access: bool,
}

thread_local! {
    /// The last answers, so that a chat shows them again at once.
    static KNOWN: RefCell<HashMap<ChatKey, UsageThread>> = RefCell::default();
}

/// What makes a new question worth it.
#[derive(Debug, Clone, PartialEq)]
struct Seen {
    connected: bool,
    counted: bool,
    /// The run that ended last; none while one goes on.
    ended: Option<String>,
    working: bool,
}

struct Follow {
    chat: ChatKey,
    seen: RefCell<Option<Seen>>,
    asking: Cell<bool>,
    again: Cell<bool>,
    used: LiveValue<ThreadUsed>,
}

/// Whether the server may count what the chat's account uses.
fn is_counted(client: &Client, chat: &ChatKey) -> bool {
    let Some(server) = client.server(&chat.server) else {
        return false;
    };
    let thread = server.chats.threads.get(&chat.thread);
    let config = server.config.as_deref();
    thread
        .zip(config)
        .is_some_and(|(thread, config)| told::may_count(config, &thread.provider_instance_id))
}

fn read(client: &Client, chat: &ChatKey) -> ThreadUsed {
    let used = KNOWN.with_borrow(|known| known.get(chat).and_then(told::chat_use));
    let Some(used) = used else {
        let is_known = client.server(&chat.server).is_some_and(|server| {
            server.config.is_some() && server.chats.threads.contains_key(&chat.thread)
        });
        return ThreadUsed {
            needs_access: is_known && !is_counted(client, chat),
            ..ThreadUsed::default()
        };
    };
    ThreadUsed {
        models: used.models.into_iter().map(Into::into).collect(),
        cost: used.cost,
        tokens: used.tokens.into(),
        partly_priced: used.partly_priced,
        needs_access: false,
    }
}

fn touches(changes: &Changes, chat: &ChatKey) -> bool {
    changes.server_list
        || changes.servers.get(&chat.server).is_some_and(|server| {
            server.connection
                || server.config
                || server.chats_reset
                || server.chats.contains(&chat.thread)
        })
}

impl Follow {
    fn seen(&self, client: &Client) -> Option<Seen> {
        let server = client.server(&self.chat.server)?;
        let thread = server.chats.threads.get(&self.chat.thread)?;
        let working = thread.active_run_id.is_some();
        let last = thread.latest_run_id.as_ref().filter(|_| !working);
        Some(Seen {
            connected: server.connection.phase == Phase::Connected,
            counted: is_counted(client, &self.chat),
            ended: last.map(ToString::to_string),
            working,
        })
    }

    /// Asks when a turn has ended since, and once when the chat comes on screen.
    fn look(self: &Rc<Self>, client: &Client) {
        let Some(seen) = self.seen(client) else {
            return;
        };
        if self.seen.borrow().as_ref() == Some(&seen) {
            return;
        }
        let (connected, working) = (seen.connected, seen.working);
        self.seen.replace(Some(seen));
        let is_known = KNOWN.with_borrow(|known| known.contains_key(&self.chat));
        // While an agent works, the server says no more than before.
        if connected && !(working && is_known) {
            self.ask();
        }
    }

    fn ask(self: &Rc<Self>) {
        if self.asking.replace(true) {
            self.again.set(true);
            return;
        }
        let follow = self.clone();
        live::keep_running(async move {
            loop {
                follow.again.set(false);
                // Without an answer, as from an older server, there is nothing to show.
                if let Ok(answer) = ask(&follow.chat).await {
                    KNOWN.with_borrow_mut(|known| known.insert(follow.chat.clone(), answer));
                    follow.used.refresh();
                }
                if !follow.again.get() {
                    break;
                }
            }
            follow.asking.set(false);
        });
    }
}

async fn ask(chat: &ChatKey) -> Result<UsageThread, String> {
    let input = UsageThreadInput {
        thread_id: ThreadId::new(&*chat.thread).map_err(|error| error.to_string())?,
    };
    let server = chat.server.clone();
    live::command(|client| client.call::<methods::ServerGetThreadUsage>(server, &input)).await
}

/// What a chat has used. Its server is asked when somebody begins to follow it and when a turn
/// ends.
#[class]
pub struct ThreadUsage {
    follow: Rc<Follow>,
    _listening: Listening,
}

#[class]
impl ThreadUsage {
    /// Follows a chat.
    pub fn new(server: String, thread: String) -> Self {
        let chat = ChatKey::new(ServerKey::new(server), thread);
        let (touched, shown) = (chat.clone(), chat.clone());
        let follow = Rc::new(Follow {
            chat,
            seen: RefCell::default(),
            asking: Cell::default(),
            again: Cell::default(),
            used: LiveValue::new(
                move |changes| touches(changes, &touched),
                move |client| read(client, &shown),
            ),
        });
        let hears = Rc::downgrade(&follow);
        let listening = live::listen(move |client, changes| {
            if let Some(follow) = hears.upgrade()
                && touches(changes, &follow.chat)
            {
                follow.look(client);
            }
        });
        if let Some(client) = live::client() {
            follow.look(&client);
        }
        Self {
            follow,
            _listening: listening,
        }
    }

    /// What is known.
    pub fn now(&self) -> ThreadUsed {
        self.follow.used.now()
    }

    /// Hears every later state.
    pub fn on_change(&self, #[args(used)] listener: Callback<ThreadUsed>) -> Stop {
        self.follow.used.on_change(listener)
    }
}
