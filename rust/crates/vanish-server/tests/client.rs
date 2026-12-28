//! A client of the apps with a chat, through all that can happen to it: messages, commands, an
//! approval, the background, another client, a server that restarts and an app that restarts.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[allow(dead_code, reason = "shared with the other tests")]
mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{Folders, Program};
use serde_json::json;
use vanish_client::chat::TurnItem;
use vanish_client::contracts::{self, methods};
use vanish_client::{
    ChatKey, ChatSnapshot, Client, Mode, NewChat, Options, Phase, Quiet, SendMessage, ServerKey,
    ServerTarget, SyncStatus, ThreadCommand, Workspace, new_id,
};

fn server_key() -> ServerKey {
    ServerKey::new("test")
}

fn url(program: &Program) -> String {
    format!("ws://127.0.0.1:{}", program.port)
}

fn connect(client: &Client, url: String) {
    let mut target = ServerTarget::new(server_key(), "Test PC", url);
    target.this_machine = true;
    client.add_server(target);
}

fn until<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(
            started.elapsed() < Duration::from_secs(90),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn is_list_live(client: &Client) -> bool {
    client
        .server(&server_key())
        .is_some_and(|server| server.chats.status == SyncStatus::Live)
}

fn chat_where(
    client: &Client,
    key: &ChatKey,
    what: &str,
    is_ready: impl Fn(&ChatSnapshot) -> bool,
) -> Arc<ChatSnapshot> {
    until(what, || client.chat(key).filter(|chat| is_ready(chat)))
}

fn has_finished(chat: &ChatSnapshot, runs: usize) -> bool {
    use contracts::OrchestrationV2RunStatus::Completed;
    chat.data.as_ref().is_some_and(|data| {
        data.runs.len() == runs && data.runs.values().all(|run| run.status == Completed)
    })
}

fn say(thread: &str, text: &str) -> SendMessage {
    SendMessage {
        thread: thread.into(),
        text: text.to_owned(),
        ..SendMessage::default()
    }
}

fn new_chat(project: &str, thread: &str, scene: &str) -> SendMessage {
    let model = json!({ "instanceId": "devReplay", "model": scene });
    SendMessage {
        new_chat: Some(NewChat {
            project: project.into(),
            title: "Test chat".to_owned(),
            generate_title: false,
            model_selection: serde_json::from_value(model).unwrap(),
            runtime_mode: if scene == "approval" {
                contracts::RuntimeMode::ApprovalRequired
            } else {
                contracts::RuntimeMode::FullAccess
            },
            interaction_mode: contracts::ProviderInteractionMode::Default,
            workspace: Workspace::Root { branch: None },
            group: None,
        }),
        ..say(thread, "Show me what you can do")
    }
}

fn create_project(client: &Client, folder: &std::path::Path) -> String {
    let id = new_id().to_string();
    let input = json!({
        "type": "project.create",
        "commandId": new_id().to_string(),
        "projectId": id,
        "title": "Test project",
        "workspaceRoot": folder,
    });
    let input: contracts::ProjectMutation = serde_json::from_value(input).unwrap();
    client
        .call::<methods::ProjectsMutate>(server_key(), &input)
        .wait()
        .expect("project.create");
    id
}

/// The rows and messages shown are the server's, item for item and in its order.
fn assert_same_as_server(client: &Client, chat: &ChatKey) {
    let input = json!({ "threadId": &*chat.thread });
    let input: contracts::OrchestrationV2GetThreadProjectionInput =
        serde_json::from_value(input).unwrap();
    // Something may still be written after the end of a turn, and one of the two has it first.
    let (whole, shown) = until("the rows of the server", || {
        let whole = client
            .call::<methods::GetThreadProjection>(server_key(), &input)
            .wait()
            .expect("projection");
        let shown = client.chat(chat)?.data.clone()?;
        let server_ids = whole.visible_turn_items.iter();
        let server_ids = server_ids.map(|row| row.source_item_id.as_str());
        let is_same = server_ids.eq(shown.rows.iter().map(|row| &*row.item_id));
        is_same.then_some((whole, shown))
    });
    for (server_row, (_, item)) in whole.visible_turn_items.iter().zip(shown.timeline()) {
        assert_eq!(item, &server_row.item);
    }
    assert_eq!(shown.messages.len(), whole.messages.len());
}

/// A new chat and its answer, with the message shown before the server has it.
fn start_chat(client: &Client, project: &str) -> ChatKey {
    let thread = new_id().to_string();
    let chat = ChatKey::new(server_key(), &thread);
    let _ = client.take_changes();
    let (message, sent) = client.send_message(server_key(), new_chat(project, &thread, "showcase"));
    client.open_chat(chat.clone());
    until("the message to show at once", || {
        let chat = client.chat(&chat)?;
        let is_pending = chat
            .pending
            .iter()
            .any(|pending| pending.message_id == message);
        let is_stored = chat
            .data
            .as_ref()
            .is_some_and(|data| data.messages.contains_key(&*message));
        (is_pending || is_stored).then_some(())
    });
    sent.wait().expect("launch");
    let appended = std::cell::Cell::new(0);
    let done = chat_where(client, &chat, "the turn to finish", |snapshot| {
        let changes = client.take_changes();
        let pieces = changes
            .chats
            .get(&chat)
            .map_or(0, |changes| changes.appended.len());
        appended.set(appended.get() + pieces);
        snapshot.status == SyncStatus::Live && has_finished(snapshot, 1)
    });
    assert!(appended.get() > 0, "the answer did not stream");
    assert!(
        done.pending.is_empty(),
        "the server's message replaces the pending one"
    );
    let data = done.data.as_ref().unwrap();
    assert!(data.messages.contains_key(&*message));
    assert!(data.timeline().count() > 3, "rows: {}", data.rows.len());
    assert!(
        data.timeline()
            .any(|(_, item)| matches!(item, TurnItem::AssistantMessage(_)))
    );
    chat
}

/// The list shows the effect of a command at once and keeps it.
fn command_the_list(client: &Client, chat: &ChatKey) {
    let title = || {
        let server = client.server(&server_key())?;
        server
            .chats
            .threads
            .get(&*chat.thread)
            .map(|thread| thread.title.clone())
    };
    let new_title = ThreadCommand::Rename {
        title: "Renamed".to_owned(),
    };
    let renamed = client.thread_command(chat.clone(), new_title);
    until("the new title", || (title()? == "Renamed").then_some(()));
    renamed.wait().expect("rename");
    assert_eq!(title().as_deref(), Some("Renamed"));
    for command in [
        ThreadCommand::Pin { order_key: None },
        ThreadCommand::Unpin,
        ThreadCommand::Settle,
        ThreadCommand::Unsettle {
            restore_unsettled_at: None,
        },
        ThreadCommand::MarkUnread,
    ] {
        let name = format!("{command:?}");
        client
            .thread_command(chat.clone(), command)
            .wait()
            .expect(&name);
    }
    client
        .thread_command(
            ChatKey::new(server_key(), "no-such-thread"),
            ThreadCommand::Archive,
        )
        .wait()
        .expect_err("a chat that does not exist");
}

fn approve(client: &Client, project: &str) {
    use contracts::OrchestrationV2RuntimeRequestStatus::Pending;
    let thread = new_id().to_string();
    let chat = ChatKey::new(server_key(), &thread);
    client.open_chat(chat.clone());
    client
        .send_message(server_key(), new_chat(project, &thread, "approval"))
        .1
        .wait()
        .expect("launch");
    let request = until("the approval request", || {
        let chat = client.chat(&chat)?;
        let mut requests = chat.data.as_ref()?.runtime_requests.iter();
        let (id, _) = requests.find(|(_, request)| request.status == Pending)?;
        Some(id.clone())
    });
    let accept = ThreadCommand::Approve {
        request,
        decision: contracts::ProviderApprovalDecision::Accept,
        feedback: None,
    };
    client
        .thread_command(chat.clone(), accept)
        .wait()
        .expect("approve");
    chat_where(client, &chat, "the approved turn", |snapshot| {
        has_finished(snapshot, 1)
    });
}

/// In the background only the quiet connection stays; coming back shows what another client did.
fn go_away_and_come_back(client: &Client, program: &Program, chat: &ChatKey) {
    client.set_mode(Mode::Background(Quiet::default()));
    until("the quiet connection", || {
        let server = client.server(&server_key())?;
        (server.chats.status == SyncStatus::Cached && server.connection.phase == Phase::Connected)
            .then_some(())
    });
    let other = Client::start(Options::default()).unwrap();
    connect(&other, url(program));
    until("the other client", || is_list_live(&other).then_some(()));
    other
        .send_message(server_key(), say(&chat.thread, "While you were away"))
        .1
        .wait()
        .expect("a message from the other client");
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        has_finished(&client.chat(chat).unwrap(), 2),
        "a chat arrived in the background"
    );
    let server = client.server(&server_key()).unwrap();
    assert_eq!(server.notifications_error, None);
    client.set_mode(Mode::Foreground);
    let caught_up = chat_where(client, chat, "what happened meanwhile", |snapshot| {
        snapshot.status == SyncStatus::Live && has_finished(snapshot, 3)
    });
    let rows = &caught_up.data.as_ref().unwrap().rows;
    let ids: std::collections::HashSet<_> = rows.iter().map(|row| row.item_id.clone()).collect();
    assert_eq!(ids.len(), rows.len(), "a row is there twice");
}

#[test]
fn a_chat_survives_whatever_happens_to_the_server_and_the_app() {
    let folders = Folders::new();
    let program = folders.start();
    let cache = tempfile::tempdir().unwrap();
    let options = || Options {
        cache_dir: Some(cache.path().to_path_buf()),
        ..Options::default()
    };
    let client = Client::start(options()).unwrap();
    connect(&client, url(&program));
    until("a live list", || is_list_live(&client).then_some(()));
    assert!(client.server(&server_key()).unwrap().config.is_some());
    let project = create_project(&client, &folders.path("project"));
    until("the project", || {
        let server = client.server(&server_key())?;
        server
            .chats
            .projects
            .contains_key(project.as_str())
            .then_some(())
    });

    let chat = start_chat(&client, &project);
    client
        .send_message(server_key(), say(&chat.thread, "And again"))
        .1
        .wait()
        .expect("a second message");
    chat_where(&client, &chat, "the second turn", |snapshot| {
        has_finished(snapshot, 2)
    });
    assert_same_as_server(&client, &chat);
    command_the_list(&client, &chat);
    approve(&client, &project);
    go_away_and_come_back(&client, &program, &chat);
    assert_same_as_server(&client, &chat);

    // The server goes away and comes back: what is shown stays, then catches up.
    let generation = client.connection(&server_key()).unwrap().generation;
    program.end();
    until("the loss", || {
        let status = client.connection(&server_key())?;
        (status.phase == Phase::Reconnecting).then_some(())
    });
    let lost = client.server(&server_key()).unwrap();
    assert_eq!(lost.chats.status, SyncStatus::Cached);
    assert!(!lost.chats.threads.is_empty());
    client
        .send_message(server_key(), say(&chat.thread, "Nobody hears this"))
        .1
        .wait()
        .expect_err("no server");
    assert!(client.chat(&chat).unwrap().pending.is_empty());
    let program = folders.start();
    client.move_server(server_key(), url(&program));
    until("the new connection", || {
        let status = client.connection(&server_key())?;
        (status.generation > generation && is_list_live(&client)).then_some(())
    });
    let again = chat_where(
        &client,
        &chat,
        "the chat on the new connection",
        |snapshot| snapshot.status == SyncStatus::Live,
    );
    assert_same_as_server(&client, &chat);

    // An app that starts again shows the list and the chat before the server answers.
    let rows = again.data.as_ref().unwrap().rows.len();
    let listed = client.server(&server_key()).unwrap().chats.threads.len();
    client.close_chat(chat.clone());
    drop(client);
    program.end();
    let restarted = Client::start(options()).unwrap();
    connect(&restarted, String::new());
    restarted.open_chat(chat.clone());
    let cached = until("the cached list", || {
        let server = restarted.server(&server_key())?;
        (server.chats.status == SyncStatus::Cached).then_some(server)
    });
    assert_eq!(cached.chats.threads.len(), listed);
    let shown = chat_where(&restarted, &chat, "the cached chat", |snapshot| {
        snapshot.data.is_some()
    });
    assert_eq!(shown.status, SyncStatus::Cached);
    assert_eq!(shown.data.as_ref().unwrap().rows.len(), rows);
    let program = folders.start();
    restarted.move_server(server_key(), url(&program));
    chat_where(&restarted, &chat, "the live chat", |snapshot| {
        snapshot.status == SyncStatus::Live
    });
    assert_same_as_server(&restarted, &chat);
    program.end();
}
