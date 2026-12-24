//! A data folder with one answered chat, made by the real server and its replay agent:
//! `VANISH_REPLAY=1 VANISH_SERVER_BIN=…/vanish first_chat <data folder> <project folder>`, and
//! `first_chat stop <data folder>` to end a server that is still there.
#![allow(clippy::expect_used)]

use std::error::Error;
use std::time::{Duration, Instant};

use serde_json::json;
use vanish_client::chat::TurnItem;
use vanish_client::contracts::{self, methods};
use vanish_client::{
    ChatKey, Client, NewChat, Options, Phase, SendMessage, ServerKey, ServerTarget, Workspace,
    new_id,
};
use vanish_launch::Launch;

const TITLE: &str = "Good morning";

fn until(what: &str, mut ready: impl FnMut() -> bool) -> Result<(), String> {
    let started = Instant::now();
    while !ready() {
        if started.elapsed() > Duration::from_secs(120) {
            return Err(format!("timed out waiting for {what}"));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    println!("{what} after {:?}", started.elapsed());
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [first, second] = arguments.as_slice() else {
        return Err("first_chat <data folder> <project folder> | stop <data folder>".into());
    };
    let stop = first == "stop";
    if !stop && std::env::var("VANISH_REPLAY").as_deref() != Ok("1") {
        return Err("set VANISH_REPLAY=1: without it the server uses your own accounts".into());
    }
    let launch = Launch {
        program: std::env::var("VANISH_SERVER_BIN")
            .unwrap_or_default()
            .into(),
        base_dir: if stop { second } else { first }.into(),
        port: 0,
    };
    if stop {
        println!("stopped: {}", launch.stop());
        return Ok(());
    }
    let started = Instant::now();
    let (running, _child) = launch.ensure()?;
    println!("ready after {:?}", started.elapsed());

    let key = ServerKey::new("local");
    let client = Client::start(Options::default())?;
    client.add_server(ServerTarget::new(key.clone(), "Here", running.url()));
    until("connected", || {
        client
            .connection(&key)
            .is_some_and(|status| status.phase == Phase::Connected)
    })?;
    let project = new_id();
    let create: contracts::ProjectMutation = serde_json::from_value(json!({
        "type": "project.create", "commandId": new_id().to_string(),
        "projectId": project.to_string(), "title": "harbor", "workspaceRoot": second,
    }))?;
    client
        .call::<methods::ProjectsMutate>(key.clone(), &create)
        .wait()?;

    let chat = ChatKey::new(key.clone(), new_id());
    client.open_chat(chat.clone());
    let new_chat = NewChat {
        project,
        title: TITLE.to_owned(),
        generate_title: false,
        model_selection: serde_json::from_value(
            json!({ "instanceId": "devReplay", "model": "reply" }),
        )?,
        runtime_mode: contracts::RuntimeMode::FullAccess,
        interaction_mode: contracts::ProviderInteractionMode::Default,
        workspace: Workspace::Root { branch: None },
        group: None,
    };
    let message = SendMessage {
        thread: chat.thread.clone(),
        text: TITLE.to_owned(),
        new_chat: Some(new_chat),
        ..SendMessage::default()
    };
    client.send_message(key, message).1.wait()?;
    until("answered", || {
        let snapshot = client.chat(&chat);
        let data = snapshot.as_ref().and_then(|chat| chat.data.as_ref());
        data.is_some_and(|data| {
            data.turn_items.values().any(
                |item| matches!(&**item, TurnItem::AssistantMessage(answer) if !answer.streaming),
            )
        })
    })?;
    drop(client);
    let stopping = Instant::now();
    if !launch.stop() {
        return Err("the server did not stop".into());
    }
    println!("stopped after {:?}", stopping.elapsed());
    Ok(())
}
