//! The chats that the agent of a chat started as chats of their own.

use vanish_contracts::OrchestrationV2LatestVisibleMessageSummaryRole as Role;

use super::bonds::starter;
use super::card::Around;
use super::overview::request;
use super::progress::{Progress, chat_status, chat_word, is_active, is_streaming, label, tone};
use super::text::compact;
use super::{Kind, Relation, Row, Stop};
use crate::{ServerSnapshot, ThreadShell};

/// The row of such a chat.
pub(super) fn row(chat: &ThreadShell, around: &Around) -> Row {
    let word = chat_word(chat);
    let is_working = is_active(chat_status(chat));
    // While it works its last message grows with every bit of text.
    let said = chat
        .latest_visible_message
        .as_ref()
        .filter(|message| message.role == Role::Assistant && !is_streaming(chat));
    let account = chat.model_selection.instance_id.as_str();
    Row {
        thread: Some(chat.id.as_str().into()),
        account: Some(account.to_owned()),
        driver: around.driver(account).map(str::to_owned),
        status: label(word),
        tone: tone(word),
        attention: request(chat),
        timing: Progress::of_chat(chat).timing().filter(|_| is_working),
        detail: said.and_then(|message| compact(&message.text)),
        card: around.chat_card(&chat.model_selection, None),
        stop: is_working.then(|| Stop::Chat {
            thread: chat.id.as_str().into(),
        }),
        ..Row::new(
            format!("thread:{}", chat.id),
            0,
            Kind::Chat(Relation::Started),
            chat.title.clone(),
        )
    }
}

/// Those of a chat that work right now, the oldest first.
pub(super) fn working<'a>(server: &'a ServerSnapshot, thread: &str) -> Vec<&'a ThreadShell> {
    let threads = server.chats.threads.values().map(|chat| &**chat);
    let mut working: Vec<&ThreadShell> = threads
        .filter(|chat| starter(server, chat) == Some(thread) && is_active(chat_status(chat)))
        .collect();
    working.sort_by_key(|chat| (chat.created_at.epoch_millis(), chat.id.as_str()));
    working
}
