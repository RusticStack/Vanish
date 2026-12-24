//! What the app lends the server on its own computer while it runs: the ways it holds to servers
//! over SSH, which that server cannot reach itself, and what those servers say needs the user, for
//! the devices that only know this computer.

use std::rc::Rc;

use serde_json::json;
use vanish_contracts::{PassedAttention, PeersPassOnInput, Rpc as _, methods};
use vanish_rpc::{Acks, CallError};

use crate::ServerKey;
use crate::attention::{self, Item, unknown_method};
use crate::connection::is_loopback;
use crate::core::{Core, Server, Session};
use crate::shell_sync::{Sessions, retry_delay, session_after};

/// A server whose way begins on this computer.
struct Way {
    environment_id: vanish_contracts::EnvironmentId,
    label: String,
    port: u16,
}

fn way(server: &Server) -> Option<Way> {
    if server.target.this_machine || !is_loopback(&server.target.url) {
        return None;
    }
    let (_, port) = crate::http::authority(&server.target.url)?.rsplit_once(':')?;
    Some(Way {
        environment_id: server.config.as_ref()?.environment.environment_id.clone(),
        label: server.target.label.clone(),
        port: port.parse().ok()?,
    })
}

pub(crate) async fn run(core: Rc<Core>, key: ServerKey) {
    let sessions = core.with(|state| Some(state.servers.get(&key)?.session.subscribe()));
    let Some(mut there) = sessions else { return };
    let (mut ended, mut cursor) = (0, None);
    while let Some(session) = session_after(&mut there, ended).await {
        ended = session.generation;
        let found = core.with(|state| {
            let way = way(state.servers.get(&key)?)?;
            let home = state
                .servers
                .values()
                .find(|server| server.target.this_machine)?;
            Some((way, home.session.subscribe()))
        });
        let work = async {
            match found {
                Some((way, home)) => to_home(&way, &session, home, &mut cursor).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            () = work => {}
            changed = there.changed() => if changed.is_err() { return },
        }
    }
}

/// Ends with the server on this computer.
async fn to_home(way: &Way, there: &Session, mut homes: Sessions, cursor: &mut Option<u64>) {
    let mut ended = 0;
    while let Some(home) = session_after(&mut homes, ended).await {
        ended = home.generation;
        let work = async { tokio::join!(offer(way, &home), pass_on(way, there, &home, cursor)) };
        tokio::select! {
            _ = work => {}
            changed = homes.changed() => if changed.is_err() { return },
        }
    }
}

/// Whether to go on, after a pause.
async fn again(error: &CallError, failures: &mut u32) -> bool {
    if unknown_method(error) || matches!(error, CallError::Disconnected(_)) {
        return false;
    }
    tokio::time::sleep(retry_delay(*failures)).await;
    *failures += 1;
    true
}

async fn offer(way: &Way, home: &Session) {
    let mut failures = 0;
    while let Err(error) = hold(way, home).await {
        if !again(&error, &mut failures).await {
            return;
        }
    }
}

/// The offer counts for as long as its stream is open.
async fn hold(way: &Way, home: &Session) -> Result<(), CallError> {
    let method = methods::PeersOffer::METHOD.name();
    let input = json!({ "environmentId": way.environment_id, "port": way.port });
    let mut held = home.client.subscribe(method, &input, Acks::Batched).await?;
    while let Some(nothing) = held.next_chunk().await {
        nothing?;
    }
    Ok(())
}

async fn pass_on(way: &Way, there: &Session, home: &Session, cursor: &mut Option<u64>) {
    let mut failures = 0;
    while let Err(error) = follow(way, there, home, cursor).await {
        if !again(&error, &mut failures).await {
            return;
        }
    }
}

/// Hands on what is said there until its stream ends. `cursor` is what was handed on already.
async fn follow(
    way: &Way,
    there: &Session,
    home: &Session,
    cursor: &mut Option<u64>,
) -> Result<(), CallError> {
    let mut input = json!({});
    if let Some(cursor) = cursor {
        input["afterSequence"] = (*cursor).into();
    }
    let mut said = there
        .client
        .subscribe(attention::METHOD, &input, Acks::Batched)
        .await?;
    let mut pass = PeersPassOnInput {
        environment_id: way.environment_id.clone(),
        label: way.label.clone(),
        is_whole: cursor.is_none(),
        items: Vec::new(),
    };
    let mut is_caught_up = false;
    while let Some(chunk) = said.next_chunk().await {
        let mut newest = *cursor;
        for raw in chunk? {
            let sequence = match vanish_contracts::json::from_str::<Item>(raw.get()) {
                Ok(Item::Attention {
                    sequence,
                    origin_id,
                    ..
                }) => {
                    let item = vanish_contracts::json::from_str::<PassedAttention>(raw.get());
                    // What it has from another server itself goes no further.
                    pass.items.extend(item.ok().filter(|_| origin_id.is_none()));
                    sequence
                }
                Ok(Item::Synchronized { sequence }) => {
                    is_caught_up = true;
                    sequence
                }
                Ok(Item::Gap { sequence }) => sequence,
                Err(_) => continue,
            };
            newest = newest.max(Some(sequence));
        }
        if !is_caught_up {
            continue;
        }
        if pass.is_whole || !pass.items.is_empty() {
            home.client
                .call(methods::PeersPassOn::METHOD.name(), &pass)
                .await?;
            pass.is_whole = false;
            pass.items.clear();
        }
        *cursor = newest;
    }
    Ok(())
}
