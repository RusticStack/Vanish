//! What a chat tells the user while they look elsewhere: it finished, failed, asks for approval
//! or asks a question. The server decides what is worth it; how it is shown is up to TSX.

use nsh_core::prelude::*;
use vanish_client::{Attention, Client, Notification, sidebar};

use crate::live;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum AlertKind {
    Finished,
    Failed,
    /// Failed because the account's usage limit is reached.
    Limited,
    Approval,
    Question,
    /// Answered or opened elsewhere: what was shown for the chat goes.
    Cleared,
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct Alert {
    pub server: String,
    pub thread: String,
    /// The thread's title.
    pub title: String,
    pub kind: AlertKind,
    /// Plain text, at most a few lines; may be empty.
    pub text: String,
    /// The server the chat is on, when `server` only passes this on and cannot open the chat.
    pub origin: Option<String>,
}

impl From<&Notification> for Alert {
    fn from(from: &Notification) -> Self {
        Self {
            server: from.server.to_string(),
            thread: from.thread.to_string(),
            title: from.title.clone(),
            kind: match from.attention {
                Attention::Finished => AlertKind::Finished,
                Attention::Failed => AlertKind::Failed,
                Attention::Limited => AlertKind::Limited,
                Attention::Approval => AlertKind::Approval,
                Attention::Question => AlertKind::Question,
                Attention::Cleared => AlertKind::Cleared,
            },
            text: from.text.clone(),
            origin: from.origin.clone(),
        }
    }
}

/// A chat the user put out of sight stays quiet.
pub(crate) fn is_told(client: &Client, from: &Notification) -> bool {
    from.attention == Attention::Cleared
        || !client
            .server(&from.server)
            .is_some_and(|server| sidebar::is_hidden(&server, &from.thread))
}

/// What chats of every server tell the user.
#[module]
pub struct Alerts;

#[module]
impl Alerts {
    /// Asks the servers for alerts from now on, until stopped. Listen only while the user wants
    /// them: without a listener nothing is sent.
    pub fn listen(listener: Callback<Vec<Alert>>) -> Stop {
        if let Some(client) = live::client() {
            client.set_alerts(true);
        }
        let listening = live::listen(move |client, changes| {
            let told = changes.notifications.iter();
            let told: Vec<Alert> = told
                .filter(|from| is_told(client, from))
                .map(Alert::from)
                .collect();
            if !told.is_empty() {
                live::tell(&listener, told);
            }
        });
        Stop::new(move || {
            drop(listening);
            if let Some(client) = live::client() {
                client.set_alerts(false);
            }
        })
    }
}
