//! What agents and the app do on another computer of the same person: two real servers, with
//! stand-ins for the vendors' programs.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[allow(dead_code, reason = "shared with the other tests")]
mod common;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/computers.rs"]
mod computers;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/fakes.rs"]
mod fakes;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/peer.rs"]
mod peer;

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

use computers::{Computer, ORIGIN, git, wait};
use serde_json::{Value, json};
use vanish_client::contracts::methods as m;
use vanish_client::{Attention, Client, ForwardedPort, Options, ServerKey, ServerTarget};
use vanish_db::rusqlite::Connection;
use vanish_workflows::host::{AgentLaunch, AgentStart};

struct World {
    here: Computer,
    there: Computer,
    /// The id of the second one.
    id: String,
}

impl World {
    /// Both have the project, and the first has a chat on Codex.
    fn new() -> Self {
        let (here, there) = (
            Computer::with_vendors("Desk"),
            Computer::with_vendors("Laptop"),
        );
        here.knows(&there);
        for computer in [&here, &there] {
            let folder = computer.folders.path("project");
            git(&folder, &["init", "--quiet"]);
            std::fs::write(folder.join("a.txt"), "one\n").unwrap();
            git(&folder, &["add", "."]);
            git(&folder, &["commit", "--quiet", "-m", "first"]);
            git(&folder, &["remote", "add", "origin", ORIGIN]);
            computer.peer().create_project(&folder);
        }
        here.peer()
            .create_chat_with(&json!({ "instanceId": "codex", "model": "gpt-test" }));
        let world = Self {
            here,
            there,
            id: String::new(),
        };
        let links = world.outside("vanish_environment_links", &json!({}));
        let link = &links["links"][0];
        assert_eq!(
            (&link["label"], &link["reachable"]),
            (&json!("Laptop"), &json!(true))
        );
        let id = link["environmentId"].as_str().unwrap().to_owned();
        Self { id, ..world }
    }

    /// The whole result of a tool for a program that Vanish did not start.
    fn outside_result(&self, tool: &str, arguments: &Value) -> Value {
        let port = self.here.program.as_ref().unwrap().port;
        let params = json!({ "name": tool, "arguments": arguments });
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params });
        let body = body.to_string();
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let request = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nx-vanish-app: test\r\n\
             Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        let message = answer.lines().find_map(|line| {
            let start = line.find("{\"")?;
            serde_json::from_str::<Value>(&line[start..]).ok()
        });
        message.unwrap_or_else(|| panic!("{tool}: {answer}"))["result"].clone()
    }

    fn outside(&self, tool: &str, arguments: &Value) -> Value {
        let result = self.outside_result(tool, arguments);
        assert_eq!(result["isError"], false, "{tool}: {result}");
        result["structuredContent"].clone()
    }

    /// The agent of the chat here calls a tool. With "Hold on" in it, its turn goes on.
    fn agent_uses(&self, tool: &str, arguments: &Value) -> Value {
        self.here.peer().say(&format!("Use {tool} {arguments}"));
        let log = self.here.log();
        wait(&format!("{tool} does not answer"), || {
            let text = std::fs::read_to_string(&log).unwrap();
            let mut notes = text
                .lines()
                .filter_map(|line| serde_json::from_str::<Value>(line).ok());
            let note = notes.find(|note| note["method"] == *tool)?;
            let answer = note["answer"].as_str().unwrap();
            let start = answer.find("{\"").unwrap();
            let message: Value = serde_json::from_str(answer[start..].trim()).unwrap();
            Some(message["result"].clone())
        })
    }

    fn task(&self) -> Value {
        self.here.thread("thread-one")["subagents"][0].clone()
    }

    fn delegate(&self, task: &str) -> Value {
        let target = json!({ "environmentId": self.id });
        let result = self.agent_uses(
            "delegate_task",
            &json!({ "task": task, "title": "Counting", "target": target }),
        );
        assert_eq!(result["isError"], false, "{result}");
        result["structuredContent"].clone()
    }
}

#[test]
fn a_task_is_done_on_the_other_computer() {
    let world = World::new();
    let answer = world.delegate("Count to three");
    let child = answer["remoteChild"]["threadId"].as_str().unwrap();
    assert_eq!(answer["remoteChild"]["label"], "Laptop");
    let task = wait("the task has no result", || {
        let task = world.task();
        (!task["result"].is_null()).then_some(task)
    });
    assert_eq!(task["status"], "completed", "{task}");
    assert!(
        task["result"].as_str().unwrap().contains("Count to three"),
        "{task}"
    );
    let chat = world.there.thread(child);
    let from = &chat["thread"]["delegatedFrom"];
    assert_eq!(
        (&from["threadId"], &from["title"]),
        (&json!("thread-one"), &json!("A chat"))
    );
    assert_eq!(chat["thread"]["title"], "Counting");
    assert_eq!(
        chat["messages"][0]["linkedSender"]["threadId"],
        "thread-one"
    );
    assert_eq!(chat["runs"].as_array().unwrap().len(), 1);
    // The result is told to the agent that asked.
    wait("the agent is not told", || {
        let chat = world.here.thread("thread-one");
        let messages = chat["messages"].as_array()?.clone();
        messages
            .iter()
            .any(|message| {
                let text = message["text"].as_str().unwrap();
                text.starts_with("Delegated task \"Counting\" [completed]")
            })
            .then_some(())
    });
}

impl World {
    /// Starts a workflow with one agent step on the other computer. Gives the id of its run.
    fn step(&self, brief: &str, more: &str) -> String {
        let folder = self.there.folders.path("project");
        let folder = folder.to_string_lossy().replace('\\', "/");
        let definition = format!(
            "steps:\n  - id: far\n    agent: {}\n    project: {folder}\n    environment: {}\n    \
             model: {{ instanceId: codex, model: gpt-test }}\n{more}\
             result: ${{{{ steps.far.output }}}}\n",
            json!(brief),
            self.id,
        );
        self.start_workflow(definition)
    }

    fn start_workflow(&self, definition: String) -> String {
        let peer = self.here.peer();
        peer.call::<m::ServerUpdateSettings>(json!({ "patch": { "workflowsEnabled": true } }))
            .unwrap();
        let file = json!({ "name": "far.yaml", "source": definition });
        let saved = peer.call::<m::WorkflowsSaveDefinition>(file).unwrap();
        assert_eq!(saved["problems"], json!([]), "{definition}");
        let start = json!({ "action": "start", "workflow": "far", "idempotencyKey": "one" });
        let run = self.outside("vanish_workflow", &start);
        run["run"]["runId"].as_str().unwrap().to_owned()
    }

    /// The run once it, or its step, is as wanted.
    fn run(&self, id: &str, what: &str, wanted: impl Fn(&Value) -> bool) -> Value {
        wait(what, || {
            let input = json!({ "runId": id });
            let run = self.here.peer().call::<m::WorkflowsGet>(input).unwrap();
            wanted(&run).then_some(run)
        })
    }
}

fn chats(computer: &Computer) -> usize {
    let server = computer.peer().client.server(&computer.peer().key);
    server.unwrap().chats.threads.len()
}

#[test]
fn a_workflow_step_is_done_on_the_other_computer() {
    let world = World::new();
    let schema = "    returns: { type: object, required: [ok] }\n";
    let brief = r#"Use vanish_submit_output {"json":"{\"ok\":true}"}"#;
    let id = world.step(brief, schema);
    let run = world.run(&id, "the run does not end", |run| {
        !["running", "waiting"].contains(&run["run"]["status"].as_str().unwrap())
    });
    assert_eq!(run["run"]["status"], "completed", "{run:#}");
    assert_eq!(run["run"]["result"], json!({ "ok": true }));
    let step = &run["steps"][0];
    assert_eq!(step["environmentId"], world.id);
    assert!(
        step["said"].as_str().unwrap().contains("codex heard Use"),
        "{step}"
    );
    assert_eq!(chats(&world.here), 1, "only the chat of the test");
    let chat = world.there.thread(step["threadId"].as_str().unwrap());
    let origin = &chat["thread"]["workflowRun"];
    assert_eq!(
        (&origin["runId"], &origin["step"]),
        (&json!(id), &json!("far"))
    );
    assert_ne!(origin["environmentId"], world.id, "the run is here");
}

/// The only chat of the other computer once its agent has read the step's prompt, and that chat.
fn heard(there: &Computer) -> (String, Value) {
    wait("the agent does not start", || {
        let peer = there.peer();
        let server = peer.client.server(&peer.key).unwrap();
        let id = server.chats.threads.keys().next()?.to_string();
        let chat = there.thread(&id);
        let mut messages = chat["messages"].as_array().unwrap().iter();
        let answers = messages.any(|message| message["role"] == "assistant");
        answers.then_some((id, chat))
    })
}

/// The turn there dies with its server. Either that server goes on with it by itself, or the run
/// has it tried once more in a chat of its own.
#[test]
fn a_workflow_step_goes_on_after_both_servers_were_gone() {
    let mut world = World::new();
    let id = world.step("Hold on", "");
    let (first, _) = heard(&world.there);
    world.here.kill();
    world.there.kill();
    world.there.start("Laptop");
    world.here.knows(&world.there);
    world.here.start("Desk");
    world.run(&id, "the run does not learn of it", |run| {
        let chat = run["steps"][0]["threadId"].as_str();
        run["run"]["status"] == "completed" || chat.is_some_and(|chat| chat != first)
    });
}

/// However far the turn there had come.
#[test]
fn a_workflow_step_is_not_lost_when_both_servers_go_as_it_begins() {
    let mut world = World::new();
    let id = world.step("Count to three", "");
    world.run(&id, "the step does not start", |run| {
        run["steps"][0]["threadId"].is_string()
    });
    world.here.kill();
    world.there.kill();
    world.there.start("Laptop");
    world.here.knows(&world.there);
    world.here.start("Desk");
    let run = world.run(&id, "the run does not end", |run| {
        !["running", "waiting"].contains(&run["run"]["status"].as_str().unwrap())
    });
    assert_eq!(run["run"]["status"], "completed", "{run:#}");
}

#[test]
fn a_workflow_that_is_cancelled_stops_its_step_on_the_other_computer() {
    let world = World::new();
    let id = world.step("Hold on", "");
    let (chat, before) = heard(&world.there);
    assert_eq!(before["runs"][0]["status"], "running");
    let stop = json!({ "action": "cancel", "runId": id });
    world.outside("vanish_workflow", &stop);
    wait("the agent goes on", || {
        (world.there.thread(&chat)["runs"][0]["status"] == "interrupted").then_some(())
    });
}

/// The turn's end and the run's are two writes. Here the power goes between them.
#[test]
fn a_workflow_step_that_was_done_as_its_server_went_is_not_done_again() {
    let mut world = World::new();
    let id = world.step("Count to three", "");
    let run = world.run(&id, "the run does not end", |run| {
        run["run"]["status"] == "completed"
    });
    let chat = run["steps"][0]["threadId"].as_str().unwrap();
    let turn = world.there.thread(chat)["runs"][0]["id"].clone();
    world.there.kill();
    let state = world.there.folders.path("data").join("userdata");
    let changed = Connection::open(state.join("statev2.sqlite"))
        .unwrap()
        .execute(
            "UPDATE runs SET status = 'running', completed_at = NULL,
               body = json_set(body, '$.status', 'running', '$.completedAt', NULL)
             WHERE id = ?1",
            [turn.as_str().unwrap()],
        )
        .unwrap();
    assert_eq!(changed, 1);
    world.there.start("Laptop");
    assert_eq!(world.there.thread(chat)["runs"][0]["status"], "cancelled");
    let end = ask_step(&world.there, &json!({ "ask": "end", "runId": turn }), 200);
    let reply = end["Completed"]["reply"].as_str();
    assert!(
        reply.is_some_and(|reply| reply.contains("Count to three")),
        "{end}"
    );
}

fn ask_step(there: &Computer, question: &Value, expected: u16) -> Value {
    let body = question.to_string();
    let headers = format!(
        "x-vanish-app: test\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let program = there.program.as_ref().unwrap();
    let (status, answer) = program.http("POST", "/api/peer/steps", &headers);
    assert_eq!(status, expected, "{answer}");
    serde_json::from_str(answer.split_once("\r\n\r\n").unwrap().1).unwrap()
}

fn environment_of(computer: &Computer) -> String {
    let config = computer
        .peer()
        .call::<m::ServerGetConfig>(json!({}))
        .unwrap();
    config["environment"]["environmentId"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn active(run: &Value) -> bool {
    matches!(
        run["status"].as_str(),
        Some("preparing" | "starting" | "running" | "waiting")
    )
}

#[test]
fn cancelling_an_unsent_workflow_start_survives_the_destinations_restart() {
    let mut there = Computer::new("Laptop");
    there.peer().create_project(&there.folders.path("project"));
    let launch = AgentLaunch {
        key: "run/late/0".to_owned(),
        environment: Some(environment_of(&there)),
        thread_id: None,
    };
    let step = AgentStart {
        key: launch.key.clone(),
        environment: launch.environment.clone(),
        title: "Work".to_owned(),
        brief: "Hold this.".to_owned(),
        project: Some("project-one".to_owned()),
        model: Some(json!({"instanceId": "devReplay", "model": "question"})),
        ..AgentStart::default()
    };
    ask_step(
        &there,
        &json!({ "ask": "cancelLaunch", "launch": launch }),
        200,
    );
    there.kill();
    there.start("Laptop");
    let refused = ask_step(
        &there,
        &json!({ "ask": "start", "step": step, "runOn": "desk" }),
        422,
    );
    assert!(
        refused["message"].as_str().unwrap().contains("cancelled"),
        "{refused}"
    );
    assert_eq!(chats(&there), 0);
}

#[test]
fn cancelling_a_queued_workflow_correction_leaves_the_users_turn_running() {
    let there = Computer::new("Laptop");
    there.peer().create_project(&there.folders.path("project"));
    there.peer().create_chat("question");
    there.peer().say("Please ask me.");
    let user = there.thread("thread-one")["runs"][0]["id"].clone();
    let launch = AgentLaunch {
        key: "run/far/0/correct/1".to_owned(),
        environment: Some(environment_of(&there)),
        thread_id: Some(vanish_contracts::ThreadId::new("thread-one").unwrap()),
    };
    let step = AgentStart {
        key: launch.key.clone(),
        environment: launch.environment.clone(),
        thread_id: launch.thread_id.clone(),
        brief: "Please return the result.".to_owned(),
        ..AgentStart::default()
    };
    let turn = ask_step(
        &there,
        &json!({"ask": "start", "step": step, "runOn": "desk"}),
        200,
    );
    assert_ne!(turn["turn_id"], user);
    let cancel = json!({"ask": "cancelLaunch", "launch": launch});
    ask_step(&there, &cancel, 200);
    ask_step(&there, &cancel, 200);
    let wait = json!({"ask": "wait", "threadId": "thread-one", "runId": turn["turn_id"],
        "untilOutput": false, "millis": 0});
    let ended = ask_step(&there, &wait, 200);
    assert_eq!(ended["run"]["status"], "cancelled", "{ended}");
    let chat = there.thread("thread-one");
    let runs = chat["runs"].as_array().unwrap();
    assert!(active(runs.iter().find(|r| r["id"] == user).unwrap()));
}

/// Answer discovery, then keep the request open so the other server never sees its reply.
async fn hold_step(link: &tokio::net::TcpListener, id: &str) -> (tokio::net::TcpStream, Value) {
    use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};

    loop {
        let (mut socket, _) = link.accept().await.unwrap();
        let mut reader = BufReader::new(&mut socket);
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            assert_ne!(reader.read_line(&mut head).await.unwrap(), 0);
        }
        if head.starts_with("GET /.well-known/vanish/environment ") {
            let body = json!({"environmentId": id, "label": "Laptop"}).to_string();
            let answer = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(answer.as_bytes()).await.unwrap();
            continue;
        }
        assert!(head.starts_with("POST /api/peer/steps "), "{head}");
        let len = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().unwrap())
            })
            .unwrap();
        let mut body = vec![0; len];
        reader.read_exact(&mut body).await.unwrap();
        return (socket, serde_json::from_slice(&body).unwrap());
    }
}

#[test]
fn cancelling_a_workflow_before_the_launch_reply_survives_the_origins_restart() {
    let there = Computer::new("Laptop");
    there.peer().create_project(&there.folders.path("project"));
    there.peer().create_chat("question");
    there.peer().say("Please ask me.");
    let id = environment_of(&there);
    let mut world = World {
        here: Computer::new("Desk"),
        there,
        id,
    };
    let io = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let link = io
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let list =
        json!([{"name":"other","host":"127.0.0.1","port":link.local_addr().unwrap().port()}]);
    std::fs::write(world.here.folders.path("others.json"), list.to_string()).unwrap();
    let hold = || {
        io.block_on(async {
            tokio::time::timeout(Duration::from_secs(30), hold_step(&link, &world.id))
                .await
                .unwrap()
        })
    };

    // Both the user's chat and the new workflow chat wait for answers on the same computer.
    let run = world.start_workflow(format!(
        "steps:\n  - id: far\n    agent: Hold.\n    project: project-one\n    environment: {}\n    \
         model: {{ instanceId: devReplay, model: question }}\n",
        world.id
    ));
    let (reply, start) = hold();
    assert_eq!(start["step"]["key"], format!("{run}/far/0"));
    let turn = ask_step(&world.there, &start, 200);
    let chat = turn["thread_id"].as_str().unwrap();
    assert_ne!(chat, "thread-one");
    let before = world.there.thread(chat);
    assert_eq!(before["runs"][0]["id"], turn["turn_id"]);
    assert!(active(&before["runs"][0]), "{before}");
    world.outside("vanish_workflow", &json!({"action":"cancel", "runId":run}));
    let (lost, cancel) = hold();
    assert_eq!(cancel["ask"], "cancelLaunch");
    assert_eq!(cancel["launch"]["key"], start["step"]["key"]);
    let mut wrong = cancel.clone();
    wrong["launch"]["environment"] = json!("another-computer");
    ask_step(&world.there, &wrong, 409);
    assert!(active(&world.there.thread(chat)["runs"][0]));

    world.here.kill();
    drop((reply, lost, link));
    world.here.knows(&world.there);
    world.here.start("Desk");
    let wait = json!({"ask": "wait", "threadId": chat, "runId": turn["turn_id"],
        "untilOutput": false, "millis": 30_000});
    let stopped = ask_step(&world.there, &wait, 200);
    assert_eq!(stopped["timedOut"], false, "{stopped}");
    ask_step(&world.there, &cancel, 200);
    let after = world.there.thread(chat);
    assert_eq!(after["runs"].as_array().unwrap().len(), 1);
    assert_eq!(after["runs"][0]["id"], before["runs"][0]["id"]);
    assert_eq!(after["runs"][0]["status"], "interrupted");
    assert!(active(&world.there.thread("thread-one")["runs"][0]));
}

#[test]
fn a_workflow_step_on_an_unknown_computer_is_refused() {
    let mut world = World::new();
    world.id = "nowhere".to_owned();
    let id = world.step("Count to three", "");
    let run = world.run(&id, "the run does not pause", |run| {
        run["run"]["status"] == "paused"
    });
    let detail = run["run"]["detail"].as_str().unwrap();
    assert!(
        detail.contains("None of your computers has the id nowhere"),
        "{detail}"
    );
    // The run can be refused before the list of chats arrives.
    wait("the chat is not listed", || {
        (chats(&world.here) > 0).then_some(())
    });
    assert_eq!(chats(&world.here), 1, "only the chat of the test");
}

#[test]
fn a_task_goes_on_after_both_servers_were_gone() {
    let mut world = World::new();
    let answer = world.delegate("Hold on");
    let child = answer["remoteChild"]["threadId"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(answer["status"], "running", "{answer}");
    world.here.kill();
    world.there.kill();
    world.there.start("Laptop");
    world.here.knows(&world.there);
    world.here.start("Desk");
    let stop = json!({ "threadId": child, "environmentId": world.id });
    world.outside("vanish_thread_interrupt", &stop);
    let task = wait("the task has no result", || {
        let task = world.task();
        (!task["result"].is_null()).then_some(task)
    });
    println!("{task}");
    let shells = world
        .there
        .peer()
        .client
        .server(&world.there.peer().key)
        .unwrap();
    assert_eq!(shells.chats.threads.len(), 1, "one chat works on it");
}

#[test]
fn a_question_of_a_task_reaches_the_chat_that_gave_it() {
    let world = World::new();
    let answer = world.delegate("Ask me first");
    let child = answer["remoteChild"]["threadId"].as_str().unwrap();
    let told = wait("the chat here is not told", || {
        let chat = world.here.thread("thread-one");
        // The agent repeats what it is told, and its answer can stand before the notification.
        let mut messages = chat["messages"].as_array()?.iter();
        let found = messages.find(|message| {
            message["role"] == "user"
                && message["text"]
                    .as_str()
                    .unwrap()
                    .contains("blocked on a question")
        });
        found.cloned()
    });
    assert_eq!(
        told["notification"]["summary"],
        "Delegated task has a question"
    );
    let there = json!({ "environmentId": world.id, "threadId": child });
    let ask = |action: &str, more: Value| {
        let mut input = there.clone();
        input["action"] = action.into();
        for (name, value) in more.as_object().unwrap() {
            input[name] = value.clone();
        }
        world.outside("vanish_pending_request", &input)
    };
    let request = ask("list", json!({}))["requestIds"][0].clone();
    assert!(
        told["text"]
            .as_str()
            .unwrap()
            .contains(request.as_str().unwrap()),
        "{told}"
    );
    let read = ask("read", json!({ "requestId": request }));
    assert_eq!(read["questions"][0]["question"], "Which size?");
    ask(
        "respond",
        json!({ "requestId": request, "answers": { "size": "Big" } }),
    );
    let task = wait("the task has no result", || {
        let task = world.task();
        (!task["result"].is_null()).then_some(task)
    });
    assert_eq!(task["status"], "completed", "{task}");
    assert!(
        task["result"].as_str().unwrap().contains("told Big"),
        "{task}"
    );
}

#[test]
fn a_task_the_user_stops_here_is_stopped_there() {
    let world = World::new();
    let answer = world.delegate("Hold on");
    let child = answer["remoteChild"]["threadId"].as_str().unwrap();
    let run = wait("the task does not run", || {
        let run = world.there.thread(child)["runs"][0].clone();
        (run["status"] == "running").then_some(run)
    });
    world
        .here
        .peer()
        .call::<m::DispatchCommand>(json!({
            "type": "thread.stop",
            "commandId": "command:stop",
            "threadId": "thread-one",
        }))
        .unwrap();
    let task = wait("the task does not end", || {
        let task = world.task();
        (!task["result"].is_null()).then_some(task)
    });
    assert_ne!(task["status"], "completed", "{task}");
    wait("it goes on there", || {
        let now = world.there.thread(child)["runs"][0].clone();
        assert_eq!(now["id"], run["id"]);
        ["interrupted", "cancelled"]
            .contains(&now["status"].as_str()?)
            .then_some(())
    });
}

#[test]
fn tools_act_where_they_are_told_to() {
    let mut world = World::new();
    let there = &world.id;
    let launched = world.outside(
        "vanish_thread_launch",
        &json!({
            "environmentId": there,
            "projectId": "project-one",
            "title": "Far away",
            "modelSelection": { "instanceId": "codex", "model": "gpt-test" },
            "workspaceStrategy": { "type": "root" },
            "message": "Hello",
        }),
    );
    let child = launched["threadId"].as_str().unwrap();
    assert!(
        launched["link"].as_str().unwrap().contains(there.as_str()),
        "{launched}"
    );
    let waited = world.outside(
        "vanish_thread_wait",
        &json!({ "environmentId": there, "threadId": child, "timeoutMs": 45_000 }),
    );
    assert_eq!(waited["status"], "completed", "{waited}");
    let listed = world.outside(
        "vanish_thread_list",
        &json!({
            "environmentId": there, "projectId": "project-one",
        }),
    );
    assert_eq!(listed["threads"][0]["threadId"], child, "{listed}");
    let own = world.outside("vanish_thread_list", &json!({ "projectId": "project-one" }));
    assert_eq!(own["threads"][0]["threadId"], "thread-one", "{own}");

    let unknown = world.outside_result(
        "vanish_thread_list",
        &json!({ "environmentId": "nobody", "projectId": "project-one" }),
    );
    let text = unknown["content"][0]["text"].as_str().unwrap();
    assert!(
        text.contains("None of the user's computers has the id nobody"),
        "{text}"
    );
    world.there.kill();
    let off = world.outside_result(
        "vanish_thread_list",
        &json!({ "environmentId": world.id, "projectId": "project-one" }),
    );
    let text = off["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("Laptop does not answer now"), "{text}");
}

/// The dev server runs in a terminal of the other computer, which ends with its server.
#[test]
fn a_dev_server_there_is_opened_here() {
    let world = World::new();
    let folder = world.there.folders.path("project");
    std::fs::write(
        folder.join("serve.cjs"),
        "const s = require('http').createServer((q, r) => r.end('from there ' + q.url));\n\
         s.listen(0, '127.0.0.1', () => require('fs').writeFileSync('port', `${s.address().port}`));\n",
    )
    .unwrap();
    let there = world.there.peer();
    let terminal = json!({ "threadId": "shell", "terminalId": "default", "cwd": folder });
    there.call::<m::TerminalOpen>(terminal).unwrap();
    let line = json!({ "threadId": "shell", "terminalId": "default", "data": "node serve.cjs\r" });
    there.call::<m::TerminalWrite>(line).unwrap();
    let port: u16 = wait("the dev server does not start", || {
        std::fs::read_to_string(folder.join("port"))
            .ok()?
            .parse()
            .ok()
    });
    // Not a dev server, so nothing of it may be reached.
    let private = TcpListener::bind("127.0.0.1:0").unwrap();
    let hidden = private.local_addr().unwrap().port();

    let (client, key) = (&there.client, &there.key);
    // The server looks after what runs in its terminals from time to time.
    let opened = wait("the dev server is not found", || {
        client.open_port(key.clone(), port).wait().ok()
    });
    assert_eq!(opened.port, port);
    let get = |path: &str| {
        let mut stream = TcpStream::connect(("127.0.0.1", opened.local_port))?;
        stream.set_read_timeout(Some(Duration::from_secs(20)))?;
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
        )?;
        let mut answer = String::new();
        stream.read_to_string(&mut answer)?;
        Ok::<_, std::io::Error>(answer)
    };
    for path in ["/one", "/two"] {
        let answer = get(path).unwrap();
        assert!(answer.ends_with(&format!("from there {path}")), "{answer}");
    }
    let lists = |ports: &[ForwardedPort]| (client.server(key)?.ports == ports).then_some(());
    wait("the port is not listed", || {
        lists(std::slice::from_ref(&opened))
    });
    client.close_port(key.clone(), port);
    wait("the port stays listed", || lists(&[]));
    wait("the port stays open", || {
        get("/three").is_err().then_some(())
    });
    assert!(client.open_port(key.clone(), hidden).wait().is_err());
}

/// The app of a computer that reaches a server over SSH: its way ends on 127.0.0.1, like this one.
#[test]
fn the_app_lends_its_way_to_an_ssh_server() {
    let (desk, server) = (Computer::new("Desk"), Computer::new("Build box"));
    std::fs::write(desk.folders.path("others.json"), "[]").unwrap();
    for computer in [&desk, &server] {
        let folder = computer.folders.path("project");
        git(&folder, &["init", "--quiet"]);
        std::fs::write(folder.join("a.txt"), "one\n").unwrap();
        git(&folder, &["add", "."]);
        git(&folder, &["commit", "--quiet", "-m", "first"]);
        git(&folder, &["remote", "add", "origin", ORIGIN]);
        computer.peer().create_project(&folder);
        computer.peer().create_chat("question");
    }
    let labels = || {
        let input = json!({ "threadId": "thread-one" });
        let options = desk.peer().call::<m::ThreadHandoffOptions>(input).unwrap();
        let options = options["options"].as_array().unwrap().clone();
        options
            .iter()
            .map(|option| option["label"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(labels(), Vec::<Value>::new());

    let app = Client::start(Options::default()).unwrap();
    for (key, computer) in [("local", &desk), ("ssh", &server)] {
        let url = format!("ws://127.0.0.1:{}", computer.program.as_ref().unwrap().port);
        let mut target = ServerTarget::new(ServerKey::new(key), key, url);
        target.this_machine = key == "local";
        app.add_server(target);
    }
    app.set_alerts(true);
    wait("the way is not lent", || {
        (labels() == ["Build box"]).then_some(())
    });

    // A device that knows only the first computer.
    let phone = &desk.peer().client;
    phone.set_alerts(true);
    let told = |client: &Client, attention: Attention| {
        wait(&format!("nobody says {attention:?}"), || {
            let notifications = client.take_changes().notifications;
            notifications
                .into_iter()
                .find(|said| said.attention == attention)
        })
    };
    server.peer().say("Ask me");
    let asked = told(phone, Attention::Question);
    assert_eq!(
        (asked.origin.as_deref(), &*asked.thread),
        (Some("ssh"), "thread-one")
    );
    // The app itself hears it from the server, and not a second time.
    let own = told(&app, Attention::Question);
    assert_eq!((own.server.as_str(), own.origin), ("ssh", None));
    server
        .peer()
        .call::<m::DispatchCommand>(json!({
            "type": "thread.archive",
            "commandId": "command:archive",
            "threadId": "thread-one",
        }))
        .unwrap();
    assert_eq!(told(phone, Attention::Cleared).clears, Some(asked.sequence));
    let again = app.take_changes().notifications;
    assert!(
        again.iter().all(|said| said.server.as_str() == "ssh"),
        "{again:?}"
    );

    drop(app);
    wait("the way is still there", || {
        labels().is_empty().then_some(())
    });
}
