//! One question to a server. While the app shows invented data, the invented project answers,
//! so that a screen and its tests run the same code with and without a server.

use std::time::Duration;

use nsh_core::prelude::*;
use serde::de::DeserializeOwned;
use serde_json::Value;
use vanish_client::contracts::Rpc;
use vanish_client::{CommandError, ServerKey};

use crate::live;

/// The invented answer that never comes.
pub const SILENCE: &str = "silence";
const REASON: char = '\u{1f}';

/// An invented refusal with the reason a server would name.
pub fn because(reason: &str, text: &str) -> String {
    format!("{reason}{REASON}{text}")
}

fn refused(why: &str) -> CommandError {
    let (tag, message) = match why.split_once(REASON) {
        Some((reason, text)) => (Some(reason.to_owned()), text),
        None => (None, why),
    };
    CommandError::Refused {
        tag,
        message: message.to_owned(),
    }
}

/// Answers a method for the invented project, or `None` when it is another area's.
type Invented = fn(method: &str, input: &Value) -> Option<Result<Value, String>>;

/// Every area with an invented side.
const INVENTED: &[Invented] = &[crate::files::invented::answer, crate::git::invented::answer];

/// Sends `M` to a server and waits. The error is the text for the user.
pub async fn ask<M>(server: &ServerKey, input: &M::Input) -> Result<M::Output, String>
where
    M: Rpc,
    M::Output: DeserializeOwned + Send + 'static,
{
    let answer = try_ask::<M>(server, input).await;
    answer.map_err(|error| error.to_string())
}

/// Like `ask`, for who has to know the reason of a refusal.
pub async fn try_ask<M>(server: &ServerKey, input: &M::Input) -> Result<M::Output, CommandError>
where
    M: Rpc,
    M::Output: DeserializeOwned + Send + 'static,
{
    if !crate::Live::fixtures() {
        let client = live::client().ok_or_else(|| refused("Not connected to a server."))?;
        return client.call::<M>(server.clone(), input).await;
    }
    // As over a connection, the answer comes a little later.
    timer(Duration::from_millis(5)).await;
    let method = M::METHOD.name();
    let unreadable = |error: serde_json::Error| CommandError::Unreadable(error.to_string());
    let input = serde_json::to_value(input).map_err(unreadable)?;
    let answer = INVENTED
        .iter()
        .find_map(|answer| answer(method, &input))
        .unwrap_or_else(|| Err(format!("The invented project has no {method}.")));
    if answer.as_ref().is_err_and(|why| why == SILENCE) {
        std::future::pending::<()>().await;
    }
    serde_json::from_value(answer.map_err(|why| refused(&why))?).map_err(unreadable)
}
