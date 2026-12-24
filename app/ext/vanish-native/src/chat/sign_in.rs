//! The sign-in to an MCP server that an agent of a chat needs.

use nsh_core::prelude::*;
use vanish_client::ChatKey;
use vanish_client::contracts::{
    OrchestrationV2TurnItem as Item, ProviderMcpSignInCompleteInput, ProviderMcpSignInStartInput,
    ProviderThreadId, ThreadId, methods,
};
use vanish_client::settings::mcp::{self, WithoutSignIn};

use super::mcp_icons::McpIcons;
use super::rows::shared;
use crate::live;

/// A server that needs a sign-in.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatSignIn {
    /// The name of the server.
    pub server: SharedString,
    /// Its picture.
    pub icon: Option<SharedString>,
    /// The conversation that waits for it.
    pub place: SharedString,
    /// The agent asked for it: it stands on a card.
    pub requested: bool,
}

/// What can be done instead of signing in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ChatWithoutSignIn {
    TurnOff,
    IsOff,
    DoNotAsk,
    Nothing,
}

pub fn of(item: &Item, icons: &McpIcons) -> Option<ChatSignIn> {
    let Item::SystemNotice(notice) = item else {
        return None;
    };
    let sign_in = notice.mcp_sign_in.as_ref()?;
    Some(ChatSignIn {
        server: shared(&sign_in.server),
        icon: icons.of_server(&sign_in.server),
        place: shared(notice.provider_thread_id.as_ref()?.as_str()),
        requested: sign_in.requested.is_some(),
    })
}

/// Gives the page to approve it on, or none when the sign-in is done already.
pub async fn start(chat: ChatKey, name: &str, place: &str) -> Result<Option<String>, String> {
    let input = ProviderMcpSignInStartInput {
        thread_id: ThreadId::new(&*chat.thread).map_err(|error| error.to_string())?,
        provider_thread_id: ProviderThreadId::new(place).map_err(|error| error.to_string())?,
        server: name.to_owned(),
    };
    let call = live::command(|client| {
        client.call::<methods::ProviderMcpSignInStart>(chat.server.clone(), &input)
    });
    Ok(call.await?.authorization_url)
}

pub async fn finish(chat: ChatKey, name: &str, place: &str, address: String) -> Result<(), String> {
    if !mcp::is_answer(&address) {
        let error = "That address holds no answer of the sign-in page. Copy the whole address.";
        return Err(error.to_owned());
    }
    let input = ProviderMcpSignInCompleteInput {
        thread_id: ThreadId::new(&*chat.thread).map_err(|error| error.to_string())?,
        provider_thread_id: ProviderThreadId::new(place).map_err(|error| error.to_string())?,
        server: name.to_owned(),
        callback_url: address,
    };
    let call = live::command(|client| {
        client.call::<methods::ProviderMcpSignInComplete>(chat.server.clone(), &input)
    });
    call.await?;
    Ok(())
}

pub fn without(chat: &ChatKey, name: &str) -> ChatWithoutSignIn {
    let server = live::client().and_then(|client| client.server(&chat.server));
    let Some(config) = server.and_then(|server| server.config.clone()) else {
        return ChatWithoutSignIn::Nothing;
    };
    match mcp::without_sign_in(&config.settings, name) {
        WithoutSignIn::TurnOff => ChatWithoutSignIn::TurnOff,
        WithoutSignIn::IsOff => ChatWithoutSignIn::IsOff,
        WithoutSignIn::DoNotAsk => ChatWithoutSignIn::DoNotAsk,
        WithoutSignIn::Nothing => ChatWithoutSignIn::Nothing,
    }
}

/// Turns the agent's own server off, or stops the notices about one of Vanish.
pub async fn skip(chat: ChatKey, name: &str) -> Result<(), String> {
    let server = live::client().and_then(|client| client.server(&chat.server));
    let config = server.and_then(|server| server.config.clone());
    let config = config.ok_or("Not connected to a server.")?;
    let patch = match mcp::without_sign_in(&config.settings, name) {
        WithoutSignIn::TurnOff => mcp::set_off(name, true),
        WithoutSignIn::DoNotAsk => mcp::do_not_ask(&config.settings, name),
        WithoutSignIn::IsOff | WithoutSignIn::Nothing => return Ok(()),
    };
    crate::settings::save(chat.server, patch).await
}
