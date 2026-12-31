//! Turns that nobody typed, that wait for something, or that the server's end cuts off.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[allow(dead_code, reason = "shared with the other tests")]
mod common;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/fakes.rs"]
mod fakes;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/peer.rs"]
mod peer;

use std::path::Path;
use std::time::{Duration, Instant};

use common::{Folders, Program};
use peer::Peer;
use serde_json::{Value, json};
use vanish_client::ChatKey;
use vanish_client::chat::TurnItem;
use vanish_client::contracts::methods as m;

fn model(id: &str) -> Value {
    json!({ "instanceId": "devReplay", "model": id })
}

fn wait<T>(what: &str, mut look: impl FnMut() -> Option<T>) -> T {
    let began = Instant::now();
    loop {
        if let Some(found) = look() {
            return found;
        }
        assert!(began.elapsed() < Duration::from_secs(90), "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn runs(peer: &Peer, thread: &str) -> Value {
    let chat = peer
        .call::<m::GetThreadProjection>(json!({ "threadId": thread }))
        .unwrap();
    chat["runs"].clone()
}

fn git(folder: &Path, arguments: &[&str]) {
    let who = [
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.invalid",
    ];
    let mut git = std::process::Command::new("git");
    let done = git
        .current_dir(folder)
        .args(who)
        .args(arguments)
        .output()
        .unwrap();
    assert!(done.status.success(), "{done:?}");
}

#[test]
fn a_worktree_runs_its_setup_script_before_the_agent_and_its_settle_script_at_the_end() {
    let folders = Folders::new();
    let project = folders.path("project");
    git(&project, &["init", "-q", "-b", "main"]);
    git(&project, &["commit", "-q", "--allow-empty", "-m", "first"]);
    let program = folders.start();
    let peer = Peer::connect(&program);
    peer.call::<m::ProjectsMutate>(json!({
        "type": "project.create",
        "commandId": "command:project",
        "projectId": "project-one",
        "title": "One",
        "workspaceRoot": project,
        "scripts": [{
            "id": "prepare",
            "name": "Prepare",
            "command": "sleep 2; echo ready > prepared.txt",
            "icon": "configure",
            "runOnWorktreeCreate": true,
            "async": false,
        }, {
            "id": "tidy",
            "name": "Tidy",
            "command": "echo done > settled.txt",
            "icon": "configure",
            "runOnWorktreeCreate": false,
            "runOnSettle": true,
        }],
    }))
    .unwrap();
    peer.call::<m::LaunchThread>(json!({
        "commandId": "command:launch",
        "threadId": "thread-one",
        "projectId": "project-one",
        "title": "A chat",
        "modelSelection": model("reply"),
        "runtimeMode": "full-access",
        "interactionMode": "default",
        "workspaceStrategy": { "type": "worktree", "baseRef": "main" },
        "initialMessage": { "text": "Good morning", "attachments": [] },
    }))
    .unwrap();
    let key = ChatKey::new(peer.key.clone(), "thread-one");
    peer.client.open_chat(key.clone());
    peer.wait_for_answer(&key);

    let input = json!({ "threadId": "thread-one" });
    let chat = peer.call::<m::GetThreadProjection>(input).unwrap();
    let worktree = Path::new(chat["thread"]["worktreePath"].as_str().unwrap());
    assert!(
        worktree.join("prepared.txt").exists(),
        "the agent did not wait"
    );
    assert!(!project.join("prepared.txt").exists());

    assert!(!worktree.join("settled.txt").exists());
    // The answer stands there a moment before its turn is over.
    wait("the turn does not end", || {
        (runs(&peer, "thread-one")[0]["status"] == "completed").then_some(())
    });
    peer.call::<m::DispatchCommand>(json!({
        "type": "thread.settle",
        "commandId": "command:settle",
        "threadId": "thread-one",
    }))
    .unwrap();
    wait("the settle script does not run", || {
        worktree.join("settled.txt").exists().then_some(())
    });
    program.end();
}

#[test]
fn a_scheduled_task_starts_a_chat() {
    let folders = Folders::new();
    let program = folders.start();
    let peer = Peer::connect(&program);
    peer.create_project(&folders.path("project"));
    let made = peer
        .call::<m::ScheduledTasksUpsert>(json!({
            "title": "Nightly",
            "prompt": "Look around.",
            "enabled": true,
            "schedule": { "type": "interval", "everyMs": 86_400_000 },
            "projectId": "project-one",
            "workspaceStrategy": { "type": "root" },
            "modelSelection": model("reply"),
            "runtimeMode": "full-access",
            "interactionMode": "default",
        }))
        .unwrap();
    let id = &made["task"]["id"];
    assert!(id.is_string(), "{made}");
    peer.call::<m::ScheduledTasksRunNow>(json!({ "id": id }))
        .unwrap();
    let chat = wait("the task starts no chat", || {
        let server = peer.client.server(&peer.key)?;
        Some(server.chats.threads.keys().next()?.to_string())
    });
    wait("its turn does not end", || {
        (runs(&peer, &chat)[0]["status"] == "completed").then_some(())
    });
    program.end();
}

/// As the app asks after an update: the new program starts once nobody works.
#[test]
fn a_server_told_to_end_when_idle_lets_the_turn_finish() {
    let folders = Folders::new();
    let mut program = folders.start();
    let peer = Peer::connect(&program);
    peer.create_project(&folders.path("project"));
    peer.create_chat("showcase");
    peer.say("Show me");
    wait("the turn does not start", || {
        (runs(&peer, "thread-one")[0]["status"] == "running").then_some(())
    });
    let app = "x-vanish-app: 1\r\n";
    assert_eq!(program.http("POST", "/api/shutdown?when=idle", "").0, 403);
    assert_eq!(program.http("POST", "/api/shutdown?when=idle", app).0, 202);
    let ended = wait("the server still runs", || {
        program.child.try_wait().unwrap()
    });
    assert!(ended.success(), "{ended}");

    let program = folders.start();
    let peer = Peer::connect(&program);
    let first = runs(&peer, "thread-one")[0].clone();
    assert_eq!(first["status"], "completed", "{first}");
    // Nobody works now: it ends at once.
    program.end_with("/api/shutdown?when=idle");
}

/// The turn before it ends while the app has it open: it still takes the change.
#[test]
fn a_waiting_message_is_not_sent_while_it_is_edited() {
    let folders = Folders::new();
    let program = folders.start();
    let peer = Peer::connect(&program);
    peer.create_project(&folders.path("project"));
    let key = peer.create_chat("showcase");
    peer.say("Show me");
    peer.call::<m::DispatchCommand>(json!({
        "type": "message.dispatch",
        "commandId": "command:next",
        "createdBy": "user",
        "creationSource": "web",
        "threadId": "thread-one",
        "messageId": "message-two",
        "text": "Then this.",
        "attachments": [],
        "dispatchMode": { "type": "queue_after_active" },
    }))
    .unwrap();
    let status = |run: usize| runs(&peer, "thread-one")[run]["status"].clone();
    assert_eq!(status(1), "queued");
    let waiting = runs(&peer, "thread-one")[1]["id"].clone();
    let edits = |editing| {
        let run = waiting.as_str().unwrap().into();
        peer.client.set_editing(key.clone(), run, editing);
    };
    edits(true);
    wait("the turn does not end", || {
        (status(0) == "completed").then_some(())
    });
    peer.call::<m::DispatchCommand>(json!({
        "type": "queued-run.edit",
        "commandId": "command:edit",
        "threadId": "thread-one",
        "runId": waiting,
        "text": "Then that.",
        "attachments": [],
    }))
    .unwrap();
    assert_eq!(status(1), "queued");
    edits(false);
    wait("the message is not sent", || {
        (status(1) == "completed").then_some(())
    });
    program.end();
}

#[test]
fn a_stopped_turn_goes_on_when_the_user_resumes_it() {
    let folders = Folders::new();
    let program = folders.start_with(|command| {
        command.env("VANISH_REPLAY_PAUSE", "20");
    });
    let peer = Peer::connect(&program);
    peer.create_project(&folders.path("project"));
    let key = peer.create_chat("bench-stream");
    peer.client.open_chat(key.clone());
    peer.say("Go");
    wait("nothing is said", || {
        let chat = peer.client.chat(&key)?;
        let said = |item: &std::sync::Arc<TurnItem>| match &**item {
            TurnItem::AssistantMessage(answer) => answer.text.contains("Step 1"),
            _ => false,
        };
        chat.data
            .as_ref()?
            .turn_items
            .values()
            .any(said)
            .then_some(())
    });
    let first = runs(&peer, "thread-one")[0]["id"].clone();
    peer.call::<m::DispatchCommand>(json!({
        "type": "run.interrupt",
        "commandId": "command:stop",
        "threadId": "thread-one",
        "runId": first,
        "holdQueue": true,
    }))
    .unwrap();
    wait("the turn does not stop", || {
        (runs(&peer, "thread-one")[0]["status"] == "interrupted").then_some(())
    });
    peer.call::<m::DispatchCommand>(json!({
        "type": "message.dispatch",
        "commandId": "command:resume",
        "createdBy": "user",
        "creationSource": "web",
        "threadId": "thread-one",
        "messageId": "message-two",
        "text": "Continue where you left off.",
        "attachments": [],
        "manualContinuationOfRunId": first,
        "dispatchMode": { "type": "start_immediately" },
    }))
    .unwrap();
    peer.call::<m::DispatchCommand>(json!({
        "type": "queue.resume",
        "commandId": "command:queue",
        "threadId": "thread-one",
    }))
    .unwrap();
    let second = wait("the turn does not go on", || {
        let run = runs(&peer, "thread-one")[1].clone();
        let status = run["status"].as_str()?.to_owned();
        (!["queued", "starting", "preparing"].contains(&status.as_str())).then_some(status)
    });
    std::thread::sleep(Duration::from_millis(300));
    let run = runs(&peer, "thread-one")[1].clone();
    assert!(
        ["running", "completed"].contains(&run["status"].as_str().unwrap()),
        "{second} {run:#}"
    );
    program.end();
}

#[test]
fn a_webhook_starts_a_chat_for_a_caller_who_only_knows_its_address() {
    let folders = Folders::new();
    let program = folders.start();
    let peer = Peer::connect(&program);
    peer.create_project(&folders.path("project"));
    let made = peer
        .call::<m::ScheduledTasksUpsert>(json!({
            "title": "Build failed",
            "prompt": "Look at the build.",
            "enabled": true,
            "schedule": { "type": "webhook", "signature": null },
            "projectId": "project-one",
            "workspaceStrategy": { "type": "root" },
            "modelSelection": model("reply"),
            "runtimeMode": "full-access",
            "interactionMode": "default",
        }))
        .unwrap();
    let path = made["task"]["webhook"]["path"].as_str().unwrap();
    let error = |(status, answer): (u16, String)| {
        (status, answer.split("\r\n\r\n").nth(1).unwrap().to_owned())
    };
    // Which hooks exist cannot be found out.
    let (hook, _) = path.rsplit_once('/').unwrap();
    let wrong = error(program.http("POST", &format!("{hook}/wrong"), ""));
    assert_eq!(wrong.0, 404);
    assert_eq!(
        wrong,
        error(program.http("POST", "/api/hooks/nothing/wrong", ""))
    );
    let large = error(program.http("POST", path, "Content-Length: 99000000\r\n"));
    assert_eq!(large.0, 413, "{large:?}");
    assert_eq!(program.http("GET", path, "").0, 403);

    assert_eq!(program.http("POST", path, "").0, 202);
    let chat = wait("the webhook starts no chat", || {
        let server = peer.client.server(&peer.key)?;
        Some(server.chats.threads.keys().next()?.to_string())
    });
    wait("its turn does not end", || {
        (runs(&peer, &chat)[0]["status"] == "completed").then_some(())
    });
    program.end();
}

#[test]
fn workflow_saves_through_the_server_require_the_reviewed_file() {
    let folders = Folders::new();
    let program = folders.start();
    let peer = Peer::connect(&program);
    let config = peer.call::<m::ServerGetConfig>(json!({})).unwrap();
    assert_eq!(
        config["environment"]["capabilities"]["workflowFileChecks"],
        true
    );
    peer.call::<m::ServerUpdateSettings>(json!({ "patch": { "workflowsEnabled": true } }))
        .unwrap();
    let create = "steps:\n  - stop: original\n";
    let second = "steps:\n  - stop: second\n";
    let other = "steps:\n  - stop: another editor\n";
    let save = |input| peer.call::<m::WorkflowsSaveDefinition>(input).unwrap();
    let name = "test.yaml";
    assert_eq!(
        save(json!({ "name": name, "source": create }))["changed"],
        true
    );
    // Older clients can still create. An update from one cannot destroy an unseen edit.
    assert_eq!(
        save(json!({ "name": name, "source": other }))["changed"],
        false
    );
    assert_eq!(
        save(json!({ "name": name, "source": second, "ifSource": create }))["changed"],
        true
    );
    assert_eq!(
        save(json!({ "name": name, "source": other, "ifSource": create }))["changed"],
        false
    );
    let files = peer.call::<m::WorkflowsGetDefinition>(json!({})).unwrap();
    assert_eq!(files["files"][0]["source"], second);
    program.end();
}

#[test]
fn a_program_of_the_user_starts_a_workflow_whose_agent_answers() {
    let folders = Folders::new();
    let program = folders.start();
    let peer = Peer::connect(&program);
    let project = folders.path("project");
    peer.create_project(&project);
    peer.call::<m::ServerUpdateSettings>(json!({ "patch": { "workflowsEnabled": true } }))
        .unwrap();
    let definition = format!(
        "steps:\n  - id: ask\n    agent: Say hello to ${{{{ input.name }}}}.\n    project: {}\n    \
         model: {{ instanceId: devReplay, model: reply }}\nresult: ${{{{ steps.ask.output }}}}\n",
        project.to_string_lossy().replace('\\', "/")
    );
    let saved = peer
        .call::<m::WorkflowsSaveDefinition>(json!({ "name": "hello.yaml", "source": definition }))
        .unwrap();
    assert_eq!(saved["problems"], json!([]), "{definition}");

    let start = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {
            "name": "vanish_workflow",
            "arguments": {
                "action": "start", "workflow": "hello", "input": { "name": "Kim" },
                "idempotencyKey": "one",
            },
        },
    })
    .to_string();
    let (status, answer) = program.http(
        "POST",
        "/mcp",
        &format!(
            "x-vanish-app: script\r\nContent-Type: application/json\r\n\
             Accept: application/json, text/event-stream\r\nContent-Length: {}\r\n\r\n{start}",
            start.len()
        ),
    );
    assert_eq!(status, 200, "{answer}");
    let answer = answer.replace('\\', "");
    let id = answer.split("\"runId\":\"").nth(1);
    let id = id.and_then(|rest| rest.split('"').next());
    let id = id.unwrap_or_else(|| panic!("no run: {answer}"));
    let run = wait("the workflow does not end", || {
        let run = peer
            .call::<m::WorkflowsGet>(json!({ "runId": id }))
            .unwrap();
        (run["run"]["status"] != "running" && run["run"]["status"] != "waiting").then_some(run)
    });
    assert_eq!(run["run"]["status"], "completed", "{run:#}");
    let server = peer.client.server(&peer.key).unwrap();
    assert_eq!(server.chats.threads.len(), 1, "the agent has a chat");
    program.end();
}

#[test]
fn the_app_learns_what_stops_when_it_quits() {
    let folders = Folders::new();
    let program = folders.start();
    let peer = Peer::connect(&program);
    let effects = |peer: &Peer| peer.call::<m::ServerGetQuitEffects>(json!({})).unwrap();
    let nothing = json!({
        "service": false, "agents": 0, "schedules": 0, "workflows": 0, "watches": 0, "devices": 0,
    });
    assert_eq!(effects(&peer), nothing);

    #[cfg(windows)]
    {
        let service = |enabled: Option<bool>| match enabled {
            None => peer.call::<m::ServerGetBackgroundService>(json!({})),
            Some(on) => peer.call::<m::ServerSetBackgroundService>(json!({ "enabled": on })),
        };
        assert_eq!(service(None).unwrap(), json!({ "state": "off" }));
        // Chosen, but its task is gone. No test may make a real one.
        let chosen = folders.path("data").join("userdata").join("service.xml");
        std::fs::write(&chosen, "").unwrap();
        assert_eq!(effects(&peer)["service"], true);
        let broken = service(None).unwrap();
        assert_eq!(broken["state"], "broken", "{broken}");
        assert_eq!(service(Some(false)).unwrap(), json!({ "state": "off" }));
        assert!(!chosen.exists());
        assert_eq!(effects(&peer), nothing);
    }

    peer.create_project(&folders.path("project"));
    peer.create_chat("bench-stream");
    peer.say("Take your time");
    let pull = json!({ "host": "github.com", "repository": "acme/harbor", "number": 7 });
    for (number, mut command) in [
        json!({
            "type": "thread.pull-request.link",
            "url": "https://github.com/acme/harbor/pull/7",
            "source": "manual",
        }),
        json!({ "type": "thread.pull-request.watch", "watching": true }),
    ]
    .into_iter()
    .enumerate()
    {
        command["threadId"] = json!("thread-one");
        command["commandId"] = json!(format!("command:pull-{number}"));
        command
            .as_object_mut()
            .unwrap()
            .extend(pull.as_object().unwrap().clone());
        peer.call::<m::DispatchCommand>(command).unwrap();
    }
    peer.call::<m::ScheduledTasksUpsert>(json!({
        "title": "Nightly",
        "prompt": "Look around.",
        "enabled": true,
        "schedule": { "type": "interval", "everyMs": 86_400_000 },
        "projectId": "project-one",
        "workspaceStrategy": { "type": "root" },
        "modelSelection": model("reply"),
        "runtimeMode": "full-access",
        "interactionMode": "default",
    }))
    .unwrap();
    let phone = Peer::connect(&program);
    let mut expected = nothing;
    for name in ["agents", "schedules", "watches", "devices"] {
        expected[name] = json!(1);
    }
    assert_eq!(effects(&peer), expected);
    phone.client.remove_server(phone.key.clone());
    wait("the phone stays connected", || {
        (effects(&peer)["devices"] == 0).then_some(())
    });
    program.end();
}

/// A server of Vanish in WSL shows up at the same port on Windows, and the app took it for its own.
#[test]
fn the_address_of_a_crashed_server_is_forgotten_before_the_next_one_listens() {
    let folders = Folders::new();
    let data = folders.path("data");
    let record = data.join("userdata").join("server-runtime.json");
    std::fs::create_dir_all(data.join("userdata")).unwrap();
    let other = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = other.local_addr().unwrap();
    let left = json!({ "version": 1, "pid": 4, "port": address.port(), "origin": format!("http://{address}"), "startedAt": "" });
    std::fs::write(&record, left.to_string()).unwrap();
    let port = address.port().to_string();
    let arguments = [
        "serve",
        "--port",
        &port,
        "--base-dir",
        data.to_str().unwrap(),
    ];
    let ended = folders.command(&arguments).output().unwrap();
    assert!(!ended.status.success());
    assert!(!record.exists());
}

#[test]
fn a_server_that_ends_in_a_turn_leaves_no_turn_that_runs() {
    let folders = Folders::new();
    let program = folders.start();
    let peer = Peer::connect(&program);
    peer.create_project(&folders.path("project"));
    peer.create_chat("bench-stream");
    peer.say("Take your time");
    // A turn that said nothing yet would wait in the queue again.
    wait("the agent says nothing", || {
        let input = json!({ "threadId": "thread-one" });
        let chat = peer.call::<m::GetThreadProjection>(input).unwrap();
        let mut items = chat["turnItems"].as_array().unwrap().iter();
        items
            .any(|item| item["type"] == "assistant_message")
            .then_some(())
    });
    let ended = program.end();
    assert!(ended < Duration::from_secs(8), "took {ended:?} to end");

    let program = folders.start();
    let peer = Peer::connect(&program);
    let first = wait("the turn still counts as running", || {
        let first = runs(&peer, "thread-one")[0].clone();
        (first["status"] != "running").then_some(first)
    });
    assert_eq!(first["status"], "cancelled", "{first}");
    assert!(first["completedAt"].is_string(), "{first}");
    program.end();
}

/// A chat on Antigravity, with a fake of its program.
#[cfg(debug_assertions)]
struct Antigravity(Folders);

#[cfg(debug_assertions)]
impl Antigravity {
    fn new() -> Self {
        let folders = Folders::new();
        fakes::install_vendors(folders.root.path(), &folders.path("log"));
        Self(folders)
    }

    fn start(&self) -> (Program, Peer) {
        let program = self.0.start_with(|command| {
            command
                .env_remove("VANISH_REPLAY")
                .env("VANISH_FAKE_PROGRAMS", self.0.root.path());
        });
        let peer = Peer::connect(&program);
        (program, peer)
    }

    fn create(&self, peer: &Peer) {
        let instances = json!({ "antigravity": { "driver": "antigravity", "enabled": true } });
        peer.call::<m::ServerUpdateSettings>(
            json!({ "patch": { "providerInstances": instances } }),
        )
        .unwrap();
        peer.create_project(&self.0.path("project"));
        peer.create_chat_with(&json!({
            "instanceId": "antigravity",
            "model": "antigravity-default",
        }));
    }

    /// Sends message `number` of the chat: how its run ended and what it said.
    fn say(&self, peer: &Peer, number: usize, text: &str) -> (Value, String) {
        peer.call::<m::DispatchCommand>(json!({
            "type": "message.dispatch",
            "commandId": format!("command:message-{number}"),
            "createdBy": "user",
            "creationSource": "web",
            "threadId": "thread-one",
            "messageId": format!("message-{number}"),
            "text": text,
            "attachments": [],
            "dispatchMode": { "type": "start_immediately" },
        }))
        .unwrap();
        let began = Instant::now();
        loop {
            let input = json!({ "threadId": "thread-one" });
            let chat = peer.call::<m::GetThreadProjection>(input).unwrap();
            let run = &chat["runs"][number - 1];
            let items = chat["turnItems"].as_array().unwrap().iter();
            let mut said = items.rev().filter(|item| item["runId"] == run["id"]);
            let said = said.find_map(|item| match item["type"].as_str()? {
                "assistant_message" if run["status"] == "completed" => item["text"].as_str(),
                "error" => item["failure"]["message"].as_str(),
                _ => None,
            });
            if let Some(said) = said.filter(|_| run["completedAt"].is_string()) {
                return (run["status"].clone(), said.to_owned());
            }
            let log = || std::fs::read_to_string(self.0.path("log")).unwrap();
            let patient = began.elapsed() < Duration::from_secs(120);
            assert!(patient, "the turn does not end: {chat:#}\n{}", log());
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The conversations the program opened for the chat: how, which one, and what came of it.
    fn opened(&self) -> Vec<(String, Value, Value)> {
        let log = std::fs::read_to_string(self.0.path("log")).unwrap();
        log.lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|entry| {
                let folder = entry["folder"].as_str().map(Path::new);
                entry["program"] == "agy"
                    && folder.is_some_and(|folder| folder.ends_with("project"))
            })
            .map(|mut entry| {
                let method = entry["method"].as_str().unwrap().to_owned();
                (method, entry["session"].take(), entry["opened"].take())
            })
            .collect()
    }
}

#[cfg(debug_assertions)]
#[test]
fn an_antigravity_chat_goes_on_in_its_conversation_after_a_restart() {
    let antigravity = Antigravity::new();
    let (program, peer) = antigravity.start();
    antigravity.create(&peer);
    let (status, said) = antigravity.say(&peer, 1, "Good morning");
    assert!(
        status == "completed" && said.contains("Good morning"),
        "{status} {said}"
    );
    program.end();

    let (program, peer) = antigravity.start();
    let (status, said) = antigravity.say(&peer, 2, "Good evening");
    assert!(
        status == "completed" && said.contains("Good evening"),
        "{status} {said}"
    );
    // It has the conversation, so it is not told what was said before.
    assert!(!said.contains("Good morning"), "{said}");
    program.end();
    let opened = antigravity.opened();
    let id = &opened[0].2;
    assert!(id.is_string(), "{opened:?}");
    let expected = [
        ("session/new".to_owned(), Value::Null, id.clone()),
        ("session/resume".to_owned(), id.clone(), id.clone()),
    ];
    assert_eq!(opened, expected);
}

/// The program does not say why. A second failure in a row means that its saved conversation
/// cannot be sent any more, as with a damaged picture in it.
#[cfg(debug_assertions)]
#[test]
fn an_antigravity_chat_that_only_fails_goes_on_in_a_new_conversation() {
    let antigravity = Antigravity::new();
    let (program, peer) = antigravity.start();
    antigravity.create(&peer);
    let marker = antigravity.0.path("log.broken");
    std::fs::write(&marker, "").unwrap();
    let (status, said) = antigravity.say(&peer, 1, "Look at my harbor");
    assert_eq!(status, "failed");
    assert_eq!(said, "Antigravity stopped this turn because of an error.");
    let (status, said) = antigravity.say(&peer, 2, "Try again");
    assert_eq!(status, "failed");
    assert!(
        said.contains("starts a fresh Antigravity session"),
        "{said}"
    );

    std::fs::remove_file(marker).unwrap();
    let (status, said) = antigravity.say(&peer, 3, "And now");
    assert_eq!(status, "completed", "{said}");
    assert!(
        said.contains("Look at my harbor") && said.contains("And now"),
        "{said}"
    );
    program.end();
    let how: Vec<String> = antigravity
        .opened()
        .into_iter()
        .map(|(how, ..)| how)
        .collect();
    assert_eq!(how, ["session/new", "session/new"]);
}
