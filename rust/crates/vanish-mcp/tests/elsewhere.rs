//! An agent of one computer works on another one of the same person.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use support::World;
use vanish_contracts::{EnvironmentId, NodeId, OrchestrationV2Subagent, ThreadId};
use vanish_core::model::{BoxFuture, Command};
use vanish_mcp::Mcp;
use vanish_mcp::elsewhere::{Elsewhere, MoveRequest, NoReply, Others, Question, Reply};
use vanish_mcp::error::Failure;
use vanish_mcp::protocol::Cancel;
use vanish_mcp::token::Origin;

const CALLER: &str = "thread:caller";
const HERE: &str = "environment:here";
const THERE: &str = "environment:there";
const PROJECT: &str = "project:recorded";

fn id(name: &str) -> EnvironmentId {
    EnvironmentId::new(name).unwrap()
}

/// One other computer, and one that is always off.
struct Road {
    there: Arc<Mcp>,
    asked: Mutex<Vec<Question>>,
    /// The next answer gets lost after the work was done.
    loses: Mutex<bool>,
    cancelled: Mutex<Vec<NodeId>>,
}

impl Others for Road {
    fn list(&self) -> BoxFuture<'_, Result<Vec<Elsewhere>, Failure>> {
        let one = |name: &str, label: &str, reachable| Elsewhere {
            environment_id: id(name),
            label: label.to_owned(),
            reachable,
        };
        let all = vec![
            one(THERE, "Laptop", true),
            one("environment:off", "Tower", false),
        ];
        Box::pin(std::future::ready(Ok(all)))
    }

    fn ask<'a>(
        &'a self,
        there: &'a EnvironmentId,
        question: &'a Question,
        _: Duration,
    ) -> BoxFuture<'a, Result<Reply, NoReply>> {
        Box::pin(async move {
            match there.as_str() {
                THERE => {}
                "environment:off" => return Err(NoReply::Off("Tower".to_owned())),
                _ => return Err(NoReply::Unknown),
            }
            self.asked.lock().unwrap().push(question.clone());
            let (_asked, cancel) = Cancel::never();
            // As it comes over the wire.
            let question = serde_json::to_vec(question).unwrap();
            let question = serde_json::from_slice(&question).unwrap();
            // Two servers do not share a stack either.
            let there = Arc::clone(&self.there);
            let reply = tokio::spawn(async move { there.call_from(question, cancel).await })
                .await
                .unwrap();
            if std::mem::take(&mut *self.loses.lock().unwrap()) {
                return Err(NoReply::Lost("Laptop".to_owned()));
            }
            let reply = serde_json::to_vec(&reply).unwrap();
            Ok(serde_json::from_slice(&reply).unwrap())
        })
    }

    fn cancel<'a>(
        &'a self,
        task: &'a OrchestrationV2Subagent,
        _: Option<String>,
    ) -> BoxFuture<'a, Result<(), Failure>> {
        self.cancelled.lock().unwrap().push(task.id.clone());
        Box::pin(std::future::ready(Ok(())))
    }

    fn propose_move<'a>(
        &'a self,
        _: &'a Origin,
        request: MoveRequest,
    ) -> BoxFuture<'a, Result<Option<String>, Failure>> {
        let label = request.environment_id.map(|_| "Laptop".to_owned());
        Box::pin(std::future::ready(Ok(label)))
    }
}

struct Pair {
    here: World,
    there: World,
    road: Arc<Road>,
}

impl Pair {
    async fn of(scenario: &str) -> Self {
        let here = World::of(scenario, &json!({})).await;
        let there = World::of("threads", &json!({})).await;
        here.double.place.set(id(HERE)).unwrap();
        there.double.place.set(id(THERE)).unwrap();
        let road = Arc::new(Road {
            there: Arc::clone(&there.mcp),
            asked: Mutex::default(),
            loses: Mutex::default(),
            cancelled: Mutex::default(),
        });
        let others: Arc<dyn Others> = Arc::clone(&road) as _;
        assert!(here.double.others.set(others).is_ok());
        Self { here, there, road }
    }

    async fn result(&self, tool: &str, arguments: Value) -> Value {
        let token = self.here.token(CALLER, "codex");
        let reply = self.here.client.call(&token, &[], tool, &arguments).await;
        let message = reply.message();
        assert!(message["error"].is_null(), "{tool}: {message}");
        message["result"].clone()
    }

    async fn call(&self, tool: &str, arguments: Value) -> Value {
        let result = self.result(tool, arguments).await;
        assert_eq!(result["isError"], false, "{tool}: {result}");
        result["structuredContent"].clone()
    }

    async fn refusal(&self, tool: &str, arguments: Value) -> (String, String) {
        let result = self.result(tool, arguments).await;
        assert_eq!(result["isError"], true, "{tool}: {result}");
        let text = result["content"][0]["text"].as_str().unwrap();
        let failure: Value = serde_json::from_str(text).unwrap();
        let field = |name: &str| failure[name].as_str().unwrap().to_owned();
        (field("code"), field("message"))
    }

    async fn stop(self) {
        self.here.stop().await;
        self.there.stop().await;
    }

    fn launch(key: &str) -> Value {
        json!({
            "environmentId": THERE,
            "projectId": PROJECT,
            "title": "Far away",
            "modelSelection": { "instanceId": "codex", "model": "gpt-5.4" },
            "workspaceStrategy": { "type": "root" },
            "message": "Look around",
            "clientRequestId": key,
        })
    }

    async fn thread(&self, id: &str) -> Value {
        let id = ThreadId::new(id).unwrap();
        let read = self.there.env.store.read(move |conn| {
            Ok(vanish_core::store::reads::thread(conn, &id)?.map(|thread| json!(thread)))
        });
        read.await.unwrap().unwrap()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tool_runs_on_the_computer_it_names() {
    let pair = Pair::of("threads").await;
    let listed = pair.call("vanish_environment_links", json!({})).await;
    assert_eq!(listed["environmentId"], HERE);
    assert_eq!(
        listed["links"][0],
        json!({ "environmentId": THERE, "label": "Laptop", "reachable": true })
    );

    let read = json!({ "environmentId": THERE, "threadId": "thread:a" });
    let read = pair.call("vanish_thread_read", read).await;
    assert_eq!(read["thread"]["threadId"], "thread:a", "{read}");
    // This computer's own id means here.
    let asked = pair.road.asked.lock().unwrap().len();
    pair.call(
        "vanish_thread_read",
        json!({ "environmentId": HERE, "threadId": CALLER }),
    )
    .await;
    pair.call(
        "vanish_thread_read",
        json!({ "environmentId": "", "threadId": CALLER }),
    )
    .await;
    assert_eq!(pair.road.asked.lock().unwrap().len(), asked);

    let sent = json!({ "environmentId": THERE, "threadId": "thread:a", "message": "Hello" });
    let sent = pair.call("vanish_thread_send", sent).await;
    let message = sent["messageId"].as_str().unwrap().to_owned();
    let message = pair.there.env.store.read(move |conn| {
        let text = "SELECT body FROM messages WHERE id = ?1";
        Ok(conn.query_row(text, [message], |row| row.get::<_, String>(0))?)
    });
    let message: Value = serde_json::from_str(&message.await.unwrap()).unwrap();
    let sender = json!({ "environmentId": HERE, "threadId": CALLER, "title": "The caller" });
    assert_eq!(message["linkedSender"], sender, "{message}");

    let (code, text) = pair
        .refusal(
            "vanish_queue",
            json!({ "environmentId": THERE, "action": "list" }),
        )
        .await;
    assert_eq!(
        (code.as_str(), text.as_str()),
        (
            "target_required",
            "Pass threadId: the calling thread is on another computer."
        )
    );
    let read = |place: &str| json!({ "environmentId": place, "threadId": "thread:a" });
    let (_, text) = pair
        .refusal("vanish_thread_read", read("environment:off"))
        .await;
    assert!(text.starts_with("Tower does not answer now."), "{text}");
    let (_, text) = pair
        .refusal("vanish_thread_read", read("environment:none"))
        .await;
    assert!(text.contains("has the id environment:none"), "{text}");
    pair.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn work_that_was_asked_for_twice_is_done_once() {
    let pair = Pair::of("threads").await;
    let first = pair.call("vanish_thread_launch", Pair::launch("one")).await;
    let again = pair.call("vanish_thread_launch", Pair::launch("one")).await;
    assert_eq!(first["threadId"], again["threadId"]);
    *pair.road.loses.lock().unwrap() = true;
    let mut lost = Pair::launch("");
    lost.as_object_mut().unwrap().remove("clientRequestId");
    let lost = pair.call("vanish_thread_launch", lost).await;
    assert_ne!(first["threadId"], lost["threadId"]);
    let launched = pair.there.commands().await;
    let made = launched
        .iter()
        .filter(|(_, kind)| kind == "thread.create")
        .count();
    assert_eq!(made, 2, "{launched:?}");
    let chat = pair.thread(first["threadId"].as_str().unwrap()).await;
    assert_eq!(chat["launchedFrom"]["threadId"], CALLER, "{chat}");
    assert_eq!(chat["launchedFrom"]["environmentId"], HERE);
    assert_eq!(chat["runtimeMode"], "full-access");
    pair.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_task_there_belongs_to_the_chat_here() {
    let pair = Pair::of("threads").await;
    let target = json!({ "environmentId": THERE, "projectId": PROJECT });
    let ask = json!({ "task": "Count", "title": "Counting", "target": target });
    let task = pair.call("delegate_task", ask).await;
    assert_eq!(
        (&task["status"], &task["childThreadId"]),
        (&json!("running"), &Value::Null)
    );
    assert_eq!(task["remoteChild"]["label"], "Laptop");
    let child = task["remoteChild"]["threadId"].as_str().unwrap();
    let chat = pair.thread(child).await;
    assert_eq!(chat["delegatedFrom"]["threadId"], CALLER, "{chat}");
    assert_eq!(chat["launchedFrom"], Value::Null);

    let id = &task["taskId"];
    let status = pair.call("task_status", json!({ "taskId": id })).await;
    assert_eq!(status["workState"], "working", "{status}");
    pair.call("task_cancel", json!({ "taskId": id })).await;
    assert_eq!(pair.road.cancelled.lock().unwrap().len(), 1);

    let end: Command = serde_json::from_value(json!({
        "type": "delegated_task.remote.complete",
        "commandId": "command:end",
        "parentThreadId": CALLER,
        "taskId": id,
        "status": "completed",
        "result": "One, two",
    }))
    .unwrap();
    pair.here.threads.dispatch(end).await.unwrap();
    let status = pair.call("task_status", json!({ "taskId": id })).await;
    assert_eq!(
        (&status["status"], &status["summary"]),
        (&json!("completed"), &json!("One, two"))
    );

    // Another message to that chat is a task again.
    let more = json!({ "environmentId": THERE, "threadId": child, "message": "And on" });
    let more = pair.call("vanish_thread_send", more).await;
    let next = pair
        .call("task_status", json!({ "taskId": more["taskId"] }))
        .await;
    assert_eq!(
        (&next["status"], &next["summary"]),
        (&json!("running"), &Value::Null),
        "{next}"
    );
    pair.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_may_not_do_more_there_than_here() {
    let pair = Pair::of("limited").await;
    let send = json!({ "environmentId": THERE, "threadId": "thread:a", "message": "Hello" });
    let (_, text) = pair.refusal("vanish_thread_send", send).await;
    assert!(text.contains("above this caller's"), "{text}");
    let rename = json!({ "environmentId": THERE, "projectId": PROJECT, "title": "Mine" });
    let (code, _) = pair.refusal("vanish_project_update", rename).await;
    assert_eq!(code, "capability_denied");
    pair.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_is_only_asked_for() {
    let pair = Pair::of("threads").await;
    let asked = json!({ "environmentId": THERE, "continuationPrompt": "Go on" });
    let asked = pair.call("vanish_thread_handoff", asked).await;
    assert_eq!(
        (&asked["state"], &asked["label"]),
        (&json!("proposed"), &json!("Laptop"))
    );
    let text = asked["message"].as_str().unwrap();
    assert!(
        text.starts_with("The user was asked to confirm the move to Laptop in a card."),
        "{text}"
    );
    let asked = pair.call("vanish_thread_handoff", json!({})).await;
    assert_eq!(asked["label"], Value::Null);
    pair.stop().await;
}
