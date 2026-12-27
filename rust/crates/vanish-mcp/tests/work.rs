//! Calls that wait for something another person or chat does.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod support;

use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::{Value, json};
use support::World;
use vanish_contracts::{CommandId, RunId, ThreadId, TurnItemId};

const CALLER: &str = "thread:caller";
const CARD: &str = "turn-item:secret-request:thread%3Acaller:run%3Athread%3Acaller%3A2%3A";

async fn call(world: &World, tool: &str, arguments: Value) -> Value {
    let token = world.token(CALLER, "codex");
    let message = world
        .client
        .call(&token, &[], tool, &arguments)
        .await
        .message();
    let result = &message["result"];
    match result.get("structuredContent") {
        Some(answer) => answer.clone(),
        None => panic!("{tool} {arguments}: {message}"),
    }
}

/// Waits until a command whose id contains `id` was accepted.
async fn handled(world: &World, id: &str) {
    let seen = async {
        while !world
            .commands()
            .await
            .iter()
            .any(|(known, _)| known.contains(id))
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let seen = tokio::time::timeout(Duration::from_secs(60), seen).await;
    assert!(seen.is_ok(), "no command {id}");
}

async fn answer_card(world: &World, key: &str, status: &str) {
    let command = json!({
        "type": "secret_request.record",
        "commandId": format!("command:user:{key}"),
        "threadId": CALLER,
        "runId": "run:thread:caller:2",
        "nodeId": "node:run:thread:caller:2",
        "turnItemId": format!("{CARD}{key}"),
        "label": "Key",
        "reason": "To deploy",
        "secretStatus": status,
    });
    let command: vanish_core::model::Command = serde_json::from_value(command).unwrap();
    world.threads.dispatch(command).await.unwrap();
}

fn ask(key: &str) -> Value {
    json!({
        "label": "Key",
        "reason": "To deploy",
        "delivery": "secretRef",
        "clientRequestId": key,
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_secret_reaches_the_agent_as_a_name() {
    let world = World::of("requests", &json!({})).await;
    let item = TurnItemId::new(format!("{CARD}one")).unwrap();
    world
        .double
        .secrets
        .lock()
        .unwrap()
        .push((item, "DEPLOY_KEY".to_owned()));
    let user = async {
        handled(&world, "secret-pending").await;
        answer_card(&world, "one", "saved").await;
    };
    let (answer, ()) = tokio::join!(call(&world, "request_secret", ask("one")), user);
    assert_eq!(
        answer,
        json!({ "status": "saved", "secretRef": "DEPLOY_KEY" })
    );
    let before = world.commands().await.len();
    assert_eq!(call(&world, "request_secret", ask("one")).await, answer);
    assert_eq!(world.commands().await.len(), before);

    let user = async {
        handled(&world, "%3Atwo").await;
        answer_card(&world, "two", "declined").await;
    };
    let (answer, ()) = tokio::join!(call(&world, "request_secret", ask("two")), user);
    assert_eq!(answer["status"], "declined");

    // The program goes away: nobody can use an answer any more, so the card closes.
    let token = world.token(CALLER, "codex");
    let (client, arguments) = (world.client, ask("three"));
    let asking = tokio::spawn(async move {
        client.call(&token, &[], "request_secret", &arguments).await;
    });
    handled(&world, "%3Athree").await;
    asking.abort();
    handled(&world, "secret-cancelled").await;
    world.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_launched_thread_shows_in_the_timeline_of_its_caller() {
    let world = World::of("launch", &json!({})).await;
    let ask = json!({ "title": "Plain", "message": "Do it", "clientRequestId": "one" });
    let launched = call(&world, "vanish_thread_launch", ask.clone()).await;
    call(&world, "vanish_thread_launch", ask).await;
    let id = ThreadId::new(launched["threadId"].as_str().unwrap()).unwrap();
    let (cards, shell) = world
        .threads
        .env()
        .store
        .read(move |conn| {
            let mut statement = conn.prepare(
                "SELECT json_extract(body, '$.targetThreadId') FROM items
                 WHERE thread_id = ?1 AND json_extract(body, '$.type') = 'thread_created'",
            )?;
            let cards = statement.query_map([CALLER], |row| row.get(0))?;
            let cards: Vec<String> = cards.collect::<Result<_, _>>()?;
            Ok((cards, vanish_core::read::thread_shell(conn, &id)?))
        })
        .await
        .unwrap();
    assert_eq!(cards, [launched["threadId"].as_str().unwrap()], "once");
    let from = shell.unwrap().launched_from.unwrap();
    assert_eq!(
        from.thread_id.as_str(),
        CALLER,
        "lists can tell who started it"
    );
    world.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queued_message_can_be_read_changed_and_steered() {
    let world = World::of("threads", &json!({})).await;
    let start = json!({ "threadId": "thread:a", "message": "Start", "clientRequestId": "start" });
    call(&world, "vanish_thread_send", start).await;
    let queue = |action: &str, more: Value| {
        let mut arguments = json!({ "action": action, "threadId": "thread:a" });
        for (key, value) in more.as_object().unwrap() {
            arguments[key] = value.clone();
        }
        arguments
    };
    let mut queued = Vec::new();
    for text in ["First", "Second"] {
        let sent = json!({
            "threadId": "thread:a", "message": text, "mode": "queue", "clientRequestId": text,
        });
        let sent = call(&world, "vanish_thread_send", sent).await;
        queued.push(sent["runId"].as_str().unwrap().to_owned());
    }
    let list = call(&world, "vanish_queue", queue("list", json!({}))).await;
    assert_eq!(list["items"].as_array().unwrap().len(), 2, "{list}");
    let page = call(&world, "vanish_queue", queue("list", json!({ "limit": 1 }))).await;
    assert_eq!(page["nextCursor"], 1, "{page}");
    let edit = json!({ "queuedRunId": queued[0], "text": "First, changed" });
    call(&world, "vanish_queue", queue("edit", edit)).await;
    let first = call(
        &world,
        "vanish_queue",
        queue("read", json!({ "queuedRunId": queued[0] })),
    )
    .await;
    assert!(first.to_string().contains("First, changed"), "{first}");
    let order = json!({ "queuedRunId": queued[1], "beforeRunId": queued[0] });
    call(&world, "vanish_queue", queue("reorder", order)).await;
    let list = call(&world, "vanish_queue", queue("list", json!({}))).await;
    assert!(list["items"][0].to_string().contains("Second"), "{list}");
    call(
        &world,
        "vanish_queue",
        queue("cancel", json!({ "queuedRunId": queued[1] })),
    )
    .await;

    // As a scheduled task does. The turn runs in no session that takes messages, so it waits.
    let busy = ThreadId::new("thread:a").unwrap();
    let steer = CommandId::new("command:test:steer").unwrap();
    let run = RunId::new(queued[0].as_str()).unwrap();
    let steered = world.threads.steer_queued(&busy, steer, &run).await;
    assert!(!steered.unwrap());
    let list = call(&world, "vanish_queue", queue("list", json!({}))).await;
    assert_eq!(list["items"].as_array().unwrap().len(), 1, "{list}");
    world.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_workflow_is_started_once_and_answered() {
    let world = World::of("threads", &json!({ "workflowsEnabled": true })).await;
    let run = |arguments: Value| call(&world, "vanish_workflow", arguments);
    let start = json!({
        "action": "start", "workflow": "ask", "input": {}, "idempotencyKey": "one",
    });
    let started = run(start.clone()).await;
    let id = started["run"]["runId"].as_str().expect("an id").to_owned();
    assert_eq!(run(start).await["run"]["runId"], json!(id));
    let list = run(json!({ "action": "list" })).await;
    assert_eq!(list["runs"].as_array().unwrap().len(), 1, "{list}");

    let read = json!({ "action": "read", "runId": id });
    let reach = async |status: &str| {
        let reached = async {
            while run(read.clone()).await["run"]["status"] != status {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let reached = tokio::time::timeout(Duration::from_secs(60), reached).await;
        assert!(reached.is_ok(), "{}", run(read.clone()).await);
    };
    reach("waiting").await;
    run(json!({ "action": "signal", "runId": id, "wait": "go", "value": "yes" })).await;
    reach("completed").await;
    assert_eq!(run(read).await["run"]["result"], "yes");

    // Before writing a file and after, an agent asks how it looks and what is wrong with it.
    let format = run(json!({ "action": "format" })).await;
    assert!(
        format["format"].as_str().unwrap().contains("## Steps"),
        "{format}"
    );
    assert_eq!(format["workflows"], json!(["ask"]));
    assert_eq!(format["problems"], json!([]));
    let folder = std::path::Path::new(format["folder"].as_str().unwrap());
    std::fs::write(folder.join("broken.yaml"), "steps:\n  - { id: a }\n").unwrap();
    let format = run(json!({ "action": "format" })).await;
    assert_eq!(format["problems"][0]["file"], "broken.yaml", "{format}");
    assert_eq!(format["problems"][0]["line"], 2.0, "{format}");
    let token = world.token(CALLER, "codex");
    let start = json!({
        "action": "start", "workflow": "broken", "input": {}, "idempotencyKey": "two",
    });
    let refused = world
        .client
        .call(&token, &[], "vanish_workflow", &start)
        .await
        .message()
        .to_string();
    assert!(refused.contains("broken.yaml"), "{refused}");
    assert!(
        refused.contains("tells how a workflow file looks"),
        "{refused}"
    );
    world.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_reads_how_other_models_review() {
    let world = World::of("threads", &json!({})).await;
    let guide = call(&world, "vanish_review", json!({})).await;
    let how = guide["how"].as_str().unwrap();
    assert!(how.contains("each helper uses the user's plan"), "{how}");
    world.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_is_stored_with_pictures_for_wide_and_narrow_rows() {
    let world = World::of("read", &json!({})).await;
    let stored = |id: &Value, kind: &str| {
        let name = format!("{}.{kind}", id.as_str().unwrap());
        std::fs::read(world.root.join("state/attachments").join(name)).unwrap()
    };
    let chart = json!({ "html": "<h1>Costs</h1>", "title": " Costs " });
    // Without a browser the page is still there to be opened.
    let shown = call(&world, "html_render", chart.clone()).await;
    let page = &shown["htmlRender"];
    assert_eq!(
        (&page["title"], &page["height"]),
        (&json!("Costs"), &json!(320))
    );
    assert!(page.get("pictures").is_none());

    world.double.browses.store(true, Ordering::Relaxed);
    let shown = call(&world, "html_render", chart).await;
    let page = &shown["htmlRender"];
    let html = String::from_utf8(stored(&page["attachmentId"], "html")).unwrap();
    assert!(html.ends_with("<h1>Costs</h1>") && html.contains("html{background"));
    let sizes: Vec<&Value> = page["pictures"]
        .as_array()
        .unwrap()
        .iter()
        .inspect(|picture| assert!(stored(&picture["attachmentId"], "png").starts_with(b"\x89PNG")))
        .map(|picture| &picture["width"])
        .collect();
    assert_eq!(sizes, [736, 360]);
    let drawn = std::mem::take(&mut *world.double.drawn.lock().unwrap());
    assert!(drawn.iter().all(|page| page.transparent && !page.install));

    let checked = json!({ "html": "<img src=\"/nowhere/a.png\">", "width": 5 });
    let seen = call(&world, "html_preview", checked).await;
    assert_eq!(seen["missingImages"], json!(["/nowhere/a.png"]));
    assert_eq!(
        (&seen["width"], &seen["contentHeight"]),
        (&json!(240), &json!(5000))
    );

    let ended = world.token("thread:limited", "codex");
    let refused = json!({ "path": "/nowhere/page.html" });
    let refused = world
        .client
        .call(&ended, &[], "html_preview", &refused)
        .await;
    let refused = refused.message().to_string();
    assert!(
        refused.contains("only full-access threads may pass a path"),
        "{refused}"
    );
    world.stop().await;
}

/// The chat has full access, but the message that its turn answers was sent with less.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_may_do_no_more_here_than_its_message_allows() {
    let world = World::of("read", &json!({})).await;
    let token = world.token(CALLER, "codex");
    let page = json!({ "path": "/nowhere/page.html" });
    let refused = async || {
        let answer = world.client.call(&token, &[], "html_preview", &page).await;
        let answer = answer.message().to_string();
        answer.contains("only full-access threads may pass a path")
    };
    assert!(!refused().await);
    let mut event = support::recorded("read")
        .iter()
        .filter_map(|step| step["events"].as_array())
        .flatten()
        .find(|event| event["type"] == "run.created" && event["runId"] == "run:thread:caller:2")
        .unwrap()
        .clone();
    event["id"] = "event:less".into();
    event["type"] = "run.updated".into();
    event["payload"]["modes"] =
        json!({ "runtimeMode": "approval-required", "interactionMode": "default" });
    world.seed(&json!([event])).await;
    assert!(refused().await);
    world.stop().await;
}
