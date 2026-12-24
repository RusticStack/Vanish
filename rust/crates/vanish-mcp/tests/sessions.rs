//! What a chat's program connects to, and programs that do.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod support;

use std::path::Path;

use serde_json::{Value, json};
use support::World;
use vanish_contracts::{McpServerTransport, ThreadId};
use vanish_core::sessions::mcp::McpSessions;
use vanish_mcp::sessions::ChatSessions;

fn http(url: &str, header: &str) -> Value {
    json!({
        "enabled": true,
        "transport": {
            "type": "http",
            "url": url,
            "headers": [{ "name": "Authorization", "value": header }],
        },
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_gets_the_tools_and_the_users_servers() {
    let mut off = http("https://off.example/mcp", "x");
    off["enabled"] = json!(false);
    let settings = json!({
        "mcpServers": {
            "web": http("https://web.example/mcp", "Bearer ${TEST_TOKEN}"),
            "unset": http("https://unset.example/mcp", "Bearer ${NOT_SET_ANYWHERE}"),
            "fallback": http("https://${NOT_SET_ANYWHERE:-fallback.example}/mcp", "x"),
            "off": off,
        },
        "disabledSkills": ["b", "a"],
        "disabledAgentMcpServers": ["theirs", "web"],
    });
    let world = World::of("read", &settings).await;
    let sessions = ChatSessions::default();
    let thread = ThreadId::new("thread:caller").unwrap();
    assert!(sessions.mcp_session(&thread).await.is_none());

    sessions.connect(world.mcp.clone());
    let session = sessions.mcp_session(&thread).await.unwrap();
    assert_eq!(session.endpoint, world.url);
    let servers: Vec<(&str, String)> = session
        .servers
        .iter()
        .map(|server| match &server.transport {
            McpServerTransport::Http(http) => (
                server.name.as_str(),
                format!("{} {}", http.url, http.headers[0].value),
            ),
            McpServerTransport::Stdio(_) => panic!("no such server"),
        })
        .collect();
    assert_eq!(
        servers,
        [
            ("fallback", "https://fallback.example/mcp x".to_owned()),
            (
                "web",
                "https://web.example/mcp Bearer from the environment".to_owned()
            ),
        ]
    );
    assert_eq!(session.disabled_skills, ["a", "b"]);
    assert_eq!(session.disabled_agent_servers, ["theirs"]);

    // What the session says is enough to be let in, as this chat.
    let mut headers = vec![("authorization", session.authorization.expose().as_str())];
    headers.extend(
        session
            .headers
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str())),
    );
    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": "vanish_thread_list", "arguments": {} },
    });
    let reply = world.client.post(&headers, &body.to_string()).await;
    let found = &reply.message()["result"]["structuredContent"]["currentThreadId"];
    assert_eq!(*found, "thread:caller");

    let gone = ThreadId::new("thread:gone").unwrap();
    assert!(sessions.mcp_session(&gone).await.is_none());
    assert!(!sessions.has_pending_wake(&thread).await);
    world.stop().await;
}

/// `VANISH_MCP_SDK` names a folder of `@modelcontextprotocol/sdk`, the client the vendors' own
/// programs are built on or modelled after.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs Node.js and the official SDK"]
async fn the_official_sdk_works_with_it() {
    let sdk = std::env::var("VANISH_MCP_SDK").expect("VANISH_MCP_SDK");
    let world = World::of("read", &json!({})).await;
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/sdk.mjs");
    let done = tokio::process::Command::new("node")
        .arg(script)
        .args([&sdk, &world.url, &world.token("thread:caller", "codex")])
        .output()
        .await
        .unwrap();
    let error = String::from_utf8_lossy(&done.stderr);
    assert!(done.status.success(), "{error}");
    let got: Value = serde_json::from_slice(&done.stdout).unwrap();
    println!("{got:#}");
    assert_eq!(got["server"], "vanish");
    assert_eq!(
        got["direct"],
        json!(["delegate_task", "vanish_thread_wait"])
    );
    assert_eq!(got["proxy"].as_array().unwrap().len(), 5);
    assert_eq!(got["list"], 5);
    assert_eq!(got["unknown"], true);
    assert_eq!(got["wait"]["timedOut"], true);
    assert!(got["waited"].as_u64().unwrap() >= 7000);
    assert_eq!(got["stopped"], "stopped");
    world.stop().await;
}
