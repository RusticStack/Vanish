//! The client against today's TypeScript server, started from this repository on a temporary data
//! folder with only its `Replay (dev)` provider. Run with:
//! `cargo test -p vanish-client --features ts-server --test ts_server -- --nocapture`
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Write as _;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::json;
use vanish_client::chat::TurnItem;
use vanish_client::contracts::{self, methods};
use vanish_client::{
    ChatKey, ChatSnapshot, Client, Mode, NewChat, Options, Phase, Quiet, SendMessage, ServerKey,
    ServerTarget, SyncStatus, ThreadCommand, Workspace, new_id,
};

/// The server process and its folders. Dropping it ends the process by its id.
struct TsServer {
    child: Option<Child>,
    root: PathBuf,
    home: tempfile::TempDir,
    port: u16,
}

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .unwrap()
        .to_path_buf()
}

/// Only what the server needs: no vendor program can be found and no real home can be read.
fn environment(command: &mut Command, home: &Path) {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let kept: Vec<PathBuf> = std::env::split_paths(&path)
        .filter(|dir| {
            let has = |name: &str| {
                dir.join(format!("{name}.exe")).exists()
                    || dir.join(format!("{name}.cmd")).exists()
                    || dir.join(name).exists()
            };
            !(has("claude") || has("codex") || has("agy"))
        })
        .collect();
    command.env("PATH", std::env::join_paths(kept).unwrap());
    for name in [
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "CLAUDE_CONFIG_DIR",
        "CODEX_HOME",
        "T3CODE_HOME",
        "XDG_CONFIG_HOME",
    ] {
        let dir = home.join(name.to_ascii_lowercase());
        std::fs::create_dir_all(&dir).unwrap();
        command.env(name, dir);
    }
    for name in ["ANTHROPIC_API_KEY", "OPENAI_API_KEY", "VITE_DEV_SERVER_URL"] {
        command.env_remove(name);
    }
    command.env("T3_DEV_REPLAY_MAX_DELAY_MS", "20");
}

impl TsServer {
    fn start() -> Self {
        let home = tempfile::tempdir().unwrap();
        let data = home.path().join("data");
        std::fs::create_dir_all(data.join("userdata")).unwrap();
        std::fs::create_dir_all(home.path().join("project")).unwrap();
        let off = |driver: &str| json!({ "driver": driver, "enabled": false });
        std::fs::write(
            data.join("userdata/settings.json"),
            json!({ "providerInstances": {
                "codex": off("codex"),
                "claudeAgent": off("claudeAgent"),
                "antigravity": off("antigravity"),
            }})
            .to_string(),
        )
        .unwrap();
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        Self {
            child: None,
            root: repository(),
            home,
            port,
        }
    }

    fn command(&self) -> Command {
        let mut command = Command::new("node");
        command
            .arg(self.root.join("apps/server/src/bin.ts"))
            .current_dir(self.home.path());
        environment(&mut command, self.home.path());
        command
    }

    fn flags(&self, command: &mut Command) {
        command
            .arg("--base-dir")
            .arg(self.home.path().join("data"))
            .args(["--dev-url", "http://127.0.0.1:9"]);
    }

    fn launch(&mut self) {
        let log = std::fs::File::options()
            .create(true)
            .append(true)
            .open(self.home.path().join("server.log"))
            .unwrap();
        let mut command = self.command();
        self.flags(&mut command);
        command
            .args(["--host", "127.0.0.1", "--no-browser", "--port"])
            .arg(self.port.to_string())
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log);
        self.child = Some(command.spawn().expect("node"));
        let started = Instant::now();
        while TcpStream::connect(("127.0.0.1", self.port)).is_err() {
            assert!(
                started.elapsed() < Duration::from_secs(120),
                "the server did not listen:\n{}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        println!("server listening after {:?}", started.elapsed());
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.home.path().join("server.log")).unwrap_or_default()
    }

    fn token(&self) -> String {
        let mut command = self.command();
        command.args(["auth", "session", "issue", "--token-only"]);
        self.flags(&mut command);
        let output = command.output().expect("node");
        let text = String::from_utf8_lossy(&output.stdout);
        let token = text
            .lines()
            .map(str::trim)
            .rfind(|line| !line.is_empty())
            .unwrap_or_default()
            .to_owned();
        assert!(
            !token.is_empty(),
            "no token ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        token
    }

    /// Ends the process this test started, and what it started, by its id.
    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            if cfg!(windows) {
                let _ = Command::new("taskkill")
                    .args(["/F", "/T", "/PID", &child.id().to_string()])
                    .output();
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for TsServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn until<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn server_key() -> ServerKey {
    ServerKey::new("test")
}

fn connect(client: &Client, server: &TsServer, token: &str) {
    let mut target = ServerTarget::new(
        server_key(),
        "Test PC",
        format!("ws://127.0.0.1:{}", server.port),
    );
    target.this_machine = true;
    target.bearer = Some(token.to_owned());
    client.add_server(target);
}

fn list_live(client: &Client) -> bool {
    client
        .server(&server_key())
        .is_some_and(|server| server.chats.status == SyncStatus::Live)
}

fn chat_where(
    client: &Client,
    key: &ChatKey,
    what: &str,
    ready: impl Fn(&ChatSnapshot) -> bool,
) -> std::sync::Arc<ChatSnapshot> {
    let started = Instant::now();
    loop {
        let chat = client.chat(key);
        if let Some(chat) = &chat
            && ready(chat)
        {
            return chat.clone();
        }
        assert!(
            started.elapsed() < Duration::from_secs(90),
            "timed out waiting for {what}: {:#?}",
            chat.map(|chat| (
                chat.status,
                chat.error.clone(),
                chat.pending.len(),
                chat.data.as_ref().map(|data| (
                    data.runs.values().map(|run| run.status).collect::<Vec<_>>(),
                    data.timeline()
                        .map(|(_, item)| item.clone())
                        .collect::<Vec<_>>(),
                    data.runtime_requests.len(),
                ))
            ))
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn finished(chat: &ChatSnapshot, runs: usize) -> bool {
    use contracts::OrchestrationV2RunStatus as Status;
    chat.data.as_ref().is_some_and(|data| {
        data.runs.len() == runs
            && data
                .runs
                .values()
                .all(|run| run.status == Status::Completed)
    })
}

fn say(thread: &str, text: &str) -> SendMessage {
    SendMessage {
        thread: thread.into(),
        text: text.to_owned(),
        ..SendMessage::default()
    }
}

fn model(name: &str) -> contracts::ModelSelection {
    serde_json::from_value(json!({ "instanceId": "devReplay", "model": name })).unwrap()
}

fn new_chat(project: &str, thread: &str, scenario: &str) -> SendMessage {
    let runtime_mode = if scenario == "approval" {
        contracts::RuntimeMode::ApprovalRequired
    } else {
        contracts::RuntimeMode::FullAccess
    };
    SendMessage {
        new_chat: Some(NewChat {
            project: project.into(),
            title: "Test chat".to_owned(),
            generate_title: false,
            model_selection: model(scenario),
            runtime_mode,
            interaction_mode: contracts::ProviderInteractionMode::Default,
            workspace: Workspace::Root { branch: None },
            group: None,
        }),
        ..say(thread, "Show me what you can do")
    }
}

fn create_project(client: &Client, folder: &Path) -> String {
    let id = new_id().to_string();
    let input: contracts::ProjectMutation = serde_json::from_value(json!({
        "type": "project.create",
        "commandId": new_id().to_string(),
        "projectId": id,
        "title": "Test project",
        "workspaceRoot": folder,
    }))
    .unwrap();
    client
        .call::<methods::ProjectsMutate>(server_key(), &input)
        .wait()
        .expect("project.create");
    id
}

/// With `VANISH_RECORD` set, keeps what this server sent as fixtures for the other tests. The
/// temporary folder's path is replaced, so nothing of this machine's is kept.
fn write_fixture(server: &TsServer, name: &str, value: &impl serde::Serialize) {
    let home = server.home.path().to_str().unwrap();
    let mut text = serde_json::to_string_pretty(value).unwrap();
    for spelled in [
        home.replace('\\', "\\\\"),
        home.replace('\\', "/"),
        home.to_owned(),
    ] {
        text = text.replace(&spelled, "/fixture");
    }
    let repository = server.root.to_str().unwrap();
    text = text.replace(&repository.replace('\\', "\\\\"), "/repo");
    if let Ok(host) = std::env::var("COMPUTERNAME") {
        text = text.replace(&host, "test-pc");
    }
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(name), text + "\n").unwrap();
}

fn record(server: &TsServer, client: &Client, what: &str) {
    if std::env::var_os("VANISH_RECORD").is_none() {
        return;
    }
    let snapshot = client.server(&server_key()).unwrap();
    match what {
        "shell" => {}
        "config" => {
            let mut config = serde_json::to_value(snapshot.config.as_deref().unwrap()).unwrap();
            // Which editors this machine has is nobody's business.
            config["availableEditors"] = json!([]);
            write_fixture(server, "server-config.json", &config);
        }
        _ => {
            let row = snapshot.chats.threads.values().next().unwrap();
            write_fixture(server, "thread-shell.json", row.as_ref());
            let project = snapshot.chats.projects.values().next().unwrap();
            write_fixture(server, "project-shell.json", project.as_ref());
        }
    }
}

fn projection(client: &Client, chat: &ChatKey) -> contracts::OrchestrationV2ThreadProjection {
    let input: contracts::OrchestrationV2GetThreadProjectionInput =
        serde_json::from_value(json!({ "threadId": &*chat.thread })).unwrap();
    client
        .call::<methods::GetThreadProjection>(server_key(), &input)
        .wait()
        .expect("projection")
}

/// The rows and messages shown are the server's, item for item and in its order.
fn assert_same_as_server(client: &Client, chat: &ChatKey) {
    let whole = projection(client, chat);
    let shown = client.chat(chat).unwrap().data.clone().unwrap();
    let server_ids: Vec<&str> = whole
        .visible_turn_items
        .iter()
        .map(|row| row.source_item_id.as_str())
        .collect();
    let shown_ids: Vec<&str> = shown.rows.iter().map(|row| &*row.item_id).collect();
    assert_eq!(shown_ids, server_ids);
    for (server_row, (_, item)) in whole.visible_turn_items.iter().zip(shown.timeline()) {
        assert_eq!(item, &server_row.item);
    }
    assert_eq!(shown.messages.len(), whole.messages.len());
}

#[test]
fn against_the_typescript_server() {
    let mut server = TsServer::start();
    // Before the server runs, so the command owns the new database while it creates it.
    let token = server.token();
    server.launch();
    let cache = tempfile::tempdir().unwrap();
    let options = || Options {
        cache_dir: Some(cache.path().to_path_buf()),
        ..Options::default()
    };
    let client = Client::start(options()).unwrap();

    let started = Instant::now();
    connect(&client, &server, &token);
    until("the connection", || {
        (client.connection(&server_key())?.phase == Phase::Connected).then_some(())
    });
    println!("connected after {:?}", started.elapsed());
    until("a live list", || list_live(&client).then_some(()));
    println!(
        "connect to live list (empty server): {:?}",
        started.elapsed()
    );
    // A second start of a client against the now warm server.
    let warm = Client::start(Options::default()).unwrap();
    let started = Instant::now();
    connect(&warm, &server, &token);
    until("a live list again", || list_live(&warm).then_some(()));
    println!(
        "connect to live list (warm server): {:?}",
        started.elapsed()
    );
    drop(warm);
    let snapshot = client.server(&server_key()).unwrap();
    assert_eq!(snapshot.connection.phase, Phase::Connected);
    assert!(snapshot.config.is_some());

    let project = create_project(&client, &server.home.path().join("project"));
    until("the project", || {
        client
            .server(&server_key())?
            .chats
            .projects
            .contains_key(project.as_str())
            .then_some(())
    });

    record(&server, &client, "shell");

    // A new chat: launch, stream, finish.
    let thread = new_id().to_string();
    let chat = ChatKey::new(server_key(), &thread);
    let _ = client.take_changes();
    let (first_message, sent) =
        client.send_message(server_key(), new_chat(&project, &thread, "showcase"));
    client.open_chat(chat.clone());
    until("the message to show at once", || {
        let chat = client.chat(&chat)?;
        let pending = chat.pending.iter().any(|m| m.message_id == first_message);
        let stored = chat
            .data
            .as_ref()
            .is_some_and(|data| data.messages.contains_key(&*first_message));
        (pending || stored).then_some(())
    });
    sent.wait().expect("launch");
    let appends = std::cell::Cell::new(0);
    let done = chat_where(&client, &chat, "the turn to finish", |snapshot| {
        appends.set(
            appends.get()
                + client
                    .take_changes()
                    .chats
                    .get(&chat)
                    .map_or(0, |changes| changes.appended.len()),
        );
        snapshot.status == SyncStatus::Live && finished(snapshot, 1)
    });
    let appended = appends.get();
    let data = done.data.as_ref().unwrap();
    assert!(
        done.pending.is_empty(),
        "the echo replaced the pending copy"
    );
    assert!(data.messages.contains_key(&*first_message));
    assert!(data.timeline().count() > 3, "rows: {}", data.rows.len());
    println!(
        "showcase: {} rows, {} messages, {appended} append notices",
        data.rows.len(),
        data.messages.len()
    );
    assert!(
        data.timeline()
            .any(|(_, item)| matches!(item, TurnItem::AssistantMessage(_)))
    );

    // The same chat, a second message.
    client
        .send_message(server_key(), say(&thread, "And again"))
        .1
        .wait()
        .expect("dispatch");
    chat_where(&client, &chat, "the second turn", |snapshot| {
        finished(snapshot, 2)
    });

    // What the server holds and what is shown are the same.
    let whole = projection(&client, &chat);
    if std::env::var_os("VANISH_RECORD").is_some() {
        write_fixture(&server, "thread-projection.json", &whole);
        record(&server, &client, "config");
        record(&server, &client, "threads");
    }
    assert_same_as_server(&client, &chat);

    // Commands: the list shows the effect at once and keeps it.
    let title = || {
        client.server(&server_key()).and_then(|s| {
            s.chats
                .threads
                .get(thread.as_str())
                .map(|t| t.title.clone())
        })
    };
    let renamed = client.thread_command(
        chat.clone(),
        ThreadCommand::Rename {
            title: "Renamed".to_owned(),
        },
    );
    until("the new title", || (title()? == "Renamed").then_some(()));
    renamed.wait().expect("rename");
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
    let refused = client
        .thread_command(
            ChatKey::new(server_key(), "no-such-thread"),
            ThreadCommand::Archive,
        )
        .wait()
        .expect_err("a thread that does not exist");
    println!("refusal text: {refused}");

    // An approval and a question, answered from here.
    let approval = new_id().to_string();
    let approval_chat = ChatKey::new(server_key(), &approval);
    client.open_chat(approval_chat.clone());
    client
        .send_message(server_key(), new_chat(&project, &approval, "approval"))
        .1
        .wait()
        .expect("launch approval");
    let asking = chat_where(
        &client,
        &approval_chat,
        "the approval request",
        |snapshot| {
            snapshot.data.as_ref().is_some_and(|data| {
                data.runtime_requests.values().any(|request| {
                    request.status == contracts::OrchestrationV2RuntimeRequestStatus::Pending
                })
            })
        },
    );
    let request = asking
        .data
        .as_ref()
        .unwrap()
        .runtime_requests
        .keys()
        .next()
        .unwrap()
        .clone();
    client
        .thread_command(
            approval_chat.clone(),
            ThreadCommand::Approve {
                request,
                decision: contracts::ProviderApprovalDecision::Accept,
                feedback: None,
            },
        )
        .wait()
        .expect("approve");
    chat_where(&client, &approval_chat, "the approved turn", |snapshot| {
        finished(snapshot, 1)
    });

    // In the background nothing but the quiet connection stays; coming back catches up.
    client.set_mode(Mode::Background(Quiet::default()));
    until("the quiet connection", || {
        let server = client.server(&server_key())?;
        (server.chats.status == SyncStatus::Cached
            && server.connection.phase == Phase::Connected
            && server.notifications_error.is_some())
        .then_some(())
    });
    println!(
        "background: {:?}",
        client.server(&server_key()).unwrap().notifications_error
    );
    // A second client writes while this one is in the background.
    let other = Client::start(Options::default()).unwrap();
    connect(&other, &server, &token);
    until("the other client", || list_live(&other).then_some(()));
    other
        .send_message(server_key(), say(&thread, "While you were away"))
        .1
        .wait()
        .expect("dispatch from the other client");
    std::thread::sleep(Duration::from_millis(500));
    assert!(finished(&client.chat(&chat).unwrap(), 2), "nothing arrived");
    client.set_mode(Mode::Foreground);
    let caught_up = chat_where(&client, &chat, "catch-up", |snapshot| {
        snapshot.status == SyncStatus::Live && finished(snapshot, 3)
    });
    let ids: std::collections::HashSet<_> = caught_up
        .data
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .map(|row| row.item_id.clone())
        .collect();
    assert_eq!(ids.len(), caught_up.data.as_ref().unwrap().rows.len());
    assert_same_as_server(&client, &chat);
    drop(other);

    // The server goes away and comes back: what is shown stays, then catches up.
    let generation = client.connection(&server_key()).unwrap().generation;
    let rows = caught_up.data.as_ref().unwrap().rows.len();
    server.stop();
    until("the loss", || {
        let status = client.connection(&server_key())?;
        (status.phase == Phase::Reconnecting).then_some(())
    });
    let lost = client.server(&server_key()).unwrap();
    println!("lost: {}", lost.connection.text());
    assert_eq!(lost.chats.status, SyncStatus::Cached);
    assert!(!lost.chats.threads.is_empty());
    let offline = client
        .send_message(server_key(), say(&thread, "Nobody hears this"))
        .1
        .wait()
        .expect_err("no server");
    println!("send without a server: {offline}");
    assert!(client.chat(&chat).unwrap().pending.is_empty());
    server.launch();
    client.retry(server_key());
    until("the reconnect", || {
        let status = client.connection(&server_key())?;
        (status.generation > generation && list_live(&client)).then_some(())
    });
    let again = chat_where(&client, &chat, "the chat after reconnect", |snapshot| {
        snapshot.status == SyncStatus::Live
    });
    println!(
        "rows before and after the restart: {rows}, {}",
        again.data.as_ref().unwrap().rows.len()
    );
    assert_same_as_server(&client, &chat);
    let rows = again.data.as_ref().unwrap().rows.len();

    // A restarted app shows the list and the chat from disk before the server answers.
    let listed = client.server(&server_key()).unwrap().chats.threads.len();
    client.close_chat(chat.clone());
    drop(client);
    server.stop();
    let restarted = Client::start(options()).unwrap();
    connect(&restarted, &server, &token);
    restarted.open_chat(chat.clone());
    let cached = until("the cached list", || {
        restarted
            .server(&server_key())
            .filter(|server| server.chats.status == SyncStatus::Cached)
    });
    assert_eq!(cached.chats.threads.len(), listed);
    let shown = chat_where(&restarted, &chat, "the cached chat", |snapshot| {
        snapshot.data.is_some()
    });
    assert_eq!(shown.status, SyncStatus::Cached);
    assert_eq!(shown.data.as_ref().unwrap().rows.len(), rows);
    server.launch();
    restarted.retry(server_key());
    let started = Instant::now();
    chat_where(&restarted, &chat, "the live chat", |snapshot| {
        snapshot.status == SyncStatus::Live
    });
    println!("cached chat live again after {:?}", started.elapsed());
    drop(restarted);
    std::io::stdout().flush().unwrap();
}
