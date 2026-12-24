//! A program Vanish did not start (`claude mcp add ...`): it has no token and no chat.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod support;

use serde_json::{Value, json};
use support::World;
use vanish_contracts::{ProviderInstanceId, ThreadId};
use vanish_mcp::catalog::Catalog;
use vanish_mcp::token::Tokens;

const PROJECT: &str = "project:recorded";
const SESSION: &str = "0123456789abcdef0123456789abcdef";

async fn send(world: &World, headers: &[(&str, &str)], method: &str, params: Value) -> Value {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    let reply = world.client.post(headers, &body.to_string()).await;
    assert_eq!(reply.status, 200, "{method}: {}", reply.body);
    reply.message()["result"].take()
}

async fn answer(world: &World, tool: &str, arguments: Value) -> Value {
    let params = json!({"name": tool, "arguments": arguments});
    let mut result = send(world, &[("mcp-session-id", SESSION)], "tools/call", params).await;
    assert_eq!(result["isError"], false, "{tool}: {result}");
    result["structuredContent"].take()
}

/// The code and the text of a refusal.
async fn refusal(world: &World, tool: &str, arguments: Value) -> (String, String) {
    let params = json!({"name": tool, "arguments": arguments});
    let result = send(world, &[], "tools/call", params).await;
    assert_eq!(result["isError"], true, "{tool}: {result}");
    let failure: Value =
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
    let text = |name: &str| failure[name].as_str().unwrap().to_owned();
    (text("code"), text("message"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_program_without_a_token_is_let_in() {
    let world = World::of("threads", &json!({})).await;
    let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}).to_string();
    let port = world
        .url
        .rsplit(':')
        .next()
        .unwrap()
        .trim_end_matches("/mcp");
    let page = format!("http://127.0.0.1:{port}");
    let ended = Tokens::new().unwrap().issue(&vanish_mcp::token::Origin {
        thread_id: ThreadId::new("thread:caller").unwrap(),
        instance_id: ProviderInstanceId::new("codex").unwrap(),
    });
    let ended = format!("Bearer {ended}");
    let wrong: [&[(&str, &str)]; 5] = [
        &[("authorization", "Bearer nonsense")],
        &[("authorization", &ended)],
        &[("authorization", "")],
        &[("authorization", "Basic eDp5")],
        // The server's own address: the door lets a page of it pass.
        &[("origin", &page)],
    ];
    for headers in wrong {
        let reply = world.client.post(headers, &list).await;
        assert_eq!(reply.status, 401, "{headers:?}: {}", reply.body);
    }
    let foreign = world
        .client
        .post(&[("origin", "https://example.com")], &list)
        .await;
    assert_eq!(foreign.status, 403, "{}", foreign.body);
    let plain = [
        ("content-type", "application/json"),
        ("accept", "application/json, text/event-stream"),
    ];
    let unnamed = world.client.send("POST", &plain, &list).await;
    assert_eq!(unnamed.status, 403, "{}", unnamed.body);

    let hello = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}});
    let hello = world.client.post(&[], &hello.to_string()).await;
    assert_eq!(hello.status, 200);
    assert_eq!(hello.header("mcp-session-id").unwrap().len(), 32);
    world.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tool_about_the_calling_chat_says_that_there_is_none() {
    let world = World::of("threads", &json!({})).await;
    let listed = send(&world, &[], "tools/list", json!({})).await;
    let listed: Vec<&str> = listed["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    let about: Vec<String> = Catalog::load()
        .unwrap()
        .all()
        .iter()
        .filter(|tool| tool.needs_chat())
        .map(|tool| tool.name.clone())
        .collect();
    assert_eq!(about.len(), 10, "{about:?}");
    for tool in &about {
        assert!(!listed.contains(&tool.as_str()), "{tool}");
        let (code, message) = refusal(&world, tool, json!({})).await;
        assert_eq!(code, "thread_credential_required", "{tool}");
        assert!(message.contains("not running inside a Vanish thread"));
    }
    for tool in [
        "vanish_project_list",
        "vanish_thread_launch",
        "vanish_thread_read",
        "vanish_thread_send",
        "schedule_task",
        "orchestrator_capabilities",
    ] {
        assert!(listed.contains(&tool), "{tool} in {listed:?}");
    }

    for (tool, arguments) in [
        ("vanish_thread_list", json!({})),
        ("vanish_thread_organize", json!({"action": "archive"})),
        ("list_thread_pull_requests", json!({})),
        (
            "schedule_task",
            json!({"prompt": "Look", "schedule": {"type": "interval", "everyMs": 3_600_000}}),
        ),
        ("vanish_thread_launch", json!({"title": "New"})),
    ] {
        let (code, message) = refusal(&world, tool, arguments).await;
        assert_eq!(code, "target_required", "{tool}: {message}");
        assert!(message.starts_with("Pass "), "{tool}: {message}");
    }
    world.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn it_does_what_the_user_may() {
    let model = json!({"instanceId": "codex", "model": "gpt-5.4"});
    let world = World::of(
        "threads",
        &json!({"defaultModelSelection": model, "defaultRuntimeMode": "auto-accept-edits"}),
    )
    .await;
    let projects = answer(&world, "vanish_project_list", json!({})).await;
    assert_eq!(projects["projects"][0]["id"], PROJECT);

    let can = answer(&world, "orchestrator_capabilities", json!({})).await;
    assert_eq!(can["parentThreadId"], Value::Null);
    assert_eq!(can["runtimeMode"], "full-access");

    let found = answer(&world, "vanish_thread_search", json!({"query": "caller"})).await;
    assert_eq!(found["currentThreadId"], Value::Null);
    assert!(!found["matches"].as_array().unwrap().is_empty(), "{found}");

    // A repeated call starts no second chat.
    let launch = json!({
        "projectId": PROJECT,
        "title": "From outside",
        "message": "Look at it",
        "clientRequestId": "one",
    });
    let first = answer(&world, "vanish_thread_launch", launch.clone()).await;
    let again = answer(&world, "vanish_thread_launch", launch).await;
    assert_eq!(first["threadId"], again["threadId"]);
    assert_eq!(first["modelSelection"], model);
    let id = ThreadId::new(first["threadId"].as_str().unwrap()).unwrap();
    let chat = world
        .env
        .store
        .read(move |conn| vanish_core::store::reads::thread(conn, &id))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(chat.launched_from, None);
    assert_eq!(chat.runtime_mode.as_str(), "auto-accept-edits");
    let launches = world.commands().await;
    let launches = launches.iter().filter(|(_, kind)| kind == "thread.create");
    assert_eq!(launches.count(), 1);

    let task = json!({
        "projectId": PROJECT,
        "prompt": "Look",
        "schedule": {"type": "interval", "everyMs": 3_600_000},
    });
    let saved = answer(&world, "schedule_task", task.clone()).await;
    let listed = answer(&world, "list_scheduled_tasks", json!({})).await;
    assert_eq!(
        listed["tasks"][0]["scheduledTaskId"],
        saved["scheduledTaskId"]
    );
    let mut bound = task;
    bound["bindToCurrentThread"] = true.into();
    let (code, message) = refusal(&world, "schedule_task", bound).await;
    assert_eq!(code, "invalid_request", "{message}");
    world.stop().await;
}
