//! What a chat's program connects to, and programs that do.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod support;

use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::{Value, json};
use support::World;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::TcpStream;
use vanish_contracts::{McpServerTransport, ServerSettingsPatch, ThreadId};
use vanish_core::sessions::mcp::{McpSessions, Reach};
use vanish_mcp::bridge::{Letterhead, pass_on};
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
    // A session that opens before the server is ready waits for it.
    let early = sessions.mcp_session(&thread);
    let mcp = world.mcp.clone();
    let (session, ()) = tokio::join!(early, async { sessions.connect(Some(mcp)) });
    let session = session.unwrap();
    assert_eq!(session.reach, Reach::Http(world.url.clone()));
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

    let without = ChatSessions::default();
    without.connect(None);
    assert!(without.mcp_session(&thread).await.is_none());
    world.stop().await;
}

/// What the tools do is the server's. Here is who may use them, and that an answer arrives whole.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_browser_is_for_agents_the_user_lets() {
    let world = World::of("read", &json!({})).await;
    let token = world.token("thread:caller", "codex");
    let sessions = ChatSessions::default();
    sessions.connect(Some(world.mcp.clone()));
    let thread = ThreadId::new("thread:caller").unwrap();
    let offered = async || -> usize {
        let reply = world
            .client
            .request(&token, &[], "tools/list", json!({}))
            .await;
        let tools = reply.message()["result"]["tools"].clone();
        let named = tools.as_array().unwrap().iter().filter(|tool| {
            let name = tool["name"].as_str().unwrap();
            name.starts_with("preview_") || name.starts_with("vanish_preview_")
        });
        let named = named.count();
        // The instructions name the tools exactly when they are there.
        let session = sessions.mcp_session(&thread).await.unwrap();
        assert_eq!(session.browser_tools, named > 0);
        named
    };
    let allow = |patch: Value| {
        let patch: ServerSettingsPatch = serde_json::from_value(patch).unwrap();
        world.settings.update(&patch).unwrap();
    };

    assert_eq!(offered().await, 0, "a server without a browser");
    world.double.browses.store(true, Ordering::Relaxed);
    assert_eq!(offered().await, 14);

    let input = json!({ "url": "localhost:5173", "open": false });
    let open = async || {
        let reply = world.client.call(&token, &[], "preview_open", &input).await;
        reply.message()["result"].clone()
    };
    let asked = json!({ "thread": "thread:caller", "tool": "preview_open", "input": input });
    let whole = json!({
        "content": [
            { "type": "text", "text": asked.to_string() },
            { "type": "image", "data": "AAAA", "mimeType": "image/png" },
        ],
        "structuredContent": asked,
        "isError": false,
    });
    assert_eq!(open().await, whole);
    // The way Antigravity takes.
    let through = json!({ "name": "vanish_preview_close", "arguments": { "tabId": "tab_1" } });
    let reply = world.client.call(&token, &[], "tool_call", &through).await;
    let failed = &reply.message()["result"];
    assert_eq!(failed["isError"], true);
    assert_eq!(failed["structuredContent"]["input"], through["arguments"]);
    let wrong = json!({ "url": 5 });
    let reply = world.client.call(&token, &[], "preview_open", &wrong).await;
    assert!(reply.message()["error"]["message"].is_string());

    allow(json!({ "enableAgentBrowserAccess": false }));
    assert_eq!(offered().await, 0);
    // An agent that still has the old list is told why.
    let refused = open().await;
    assert_eq!(refused["isError"], true);
    let why = refused["content"][0]["text"].as_str().unwrap();
    assert!(why.contains("browser preview tools are off"), "{why}");

    allow(json!({
        "projectSettingsOverrides": {
            "project:recorded": { "enableAgentBrowserAccess": true },
        },
    }));
    assert_eq!(offered().await, 14, "a project decides for itself");
    assert_eq!(open().await, whole);
    world.stop().await;
}

/// Off until the user allows them: the devices, and that agents use them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn devices_are_for_agents_the_user_lets() {
    let world = World::of("read", &json!({})).await;
    world.double.browses.store(true, Ordering::Relaxed);
    let token = world.token("thread:caller", "codex");
    let sessions = ChatSessions::default();
    sessions.connect(Some(world.mcp.clone()));
    let thread = ThreadId::new("thread:caller").unwrap();
    let allow = |patch: Value| {
        let patch: ServerSettingsPatch = serde_json::from_value(patch).unwrap();
        world.settings.update(&patch).unwrap();
    };
    let tap = json!({ "x": 5, "y": 7.5 });
    let used = async || {
        let list = json!({});
        let reply = world.client.request(&token, &[], "tools/list", list).await;
        let tools = reply.message()["result"]["tools"].clone();
        let mut tools = tools.as_array().unwrap().iter();
        let offered = tools.any(|tool| tool["name"] == "device_tap");
        let session = sessions.mcp_session(&thread).await.unwrap();
        assert_eq!(session.device_tools, offered);
        let reply = world.client.call(&token, &[], "device_tap", &tap).await;
        let result = reply.message()["result"].clone();
        assert_eq!(result["isError"], !offered);
        (
            offered,
            result["content"][0]["text"].as_str().unwrap().to_owned(),
        )
    };
    for patch in [
        json!({}),
        json!({ "enableDeviceSupport": true }),
        json!({ "enableDeviceSupport": false, "enableAgentDeviceAccess": true }),
    ] {
        allow(patch);
        let (offered, why) = used().await;
        assert!(!offered && why.contains("Agents can use devices"), "{why}");
    }
    allow(json!({ "enableDeviceSupport": true }));
    let (offered, asked) = used().await;
    let asked: Value = serde_json::from_str(&asked).unwrap();
    assert!(offered);
    assert_eq!(
        (&asked["tool"], &asked["input"]),
        (&json!("device_tap"), &tap)
    );
    allow(json!({
        "projectSettingsOverrides": {
            "project:recorded": { "enableAgentDeviceAccess": false },
        },
    }));
    assert!(!used().await.0, "a project decides for itself");
    world.stop().await;
}

/// The same over stdin and stdout, here to a TCP port instead of a Unix socket.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_bridge_passes_messages_on() {
    let world = World::of("read", &json!({})).await;
    let address = world
        .url
        .trim_start_matches("http://")
        .trim_end_matches("/mcp")
        .to_owned();
    let (mut program, input) = tokio::io::duplex(1 << 20);
    let (output, answers) = tokio::io::duplex(1 << 20);
    let letterhead = Letterhead::new(
        world.token("thread:caller", "codex"),
        Some("direct".to_owned()),
    );
    let bridge = tokio::spawn(async move {
        let connect = || TcpStream::connect(&address);
        pass_on(connect, letterhead, input, output).await
    });
    let mut answers = BufReader::new(answers).lines();
    let mut next = async || -> Value {
        let line = tokio::time::timeout(Duration::from_secs(60), answers.next_line()).await;
        serde_json::from_str(&line.unwrap().unwrap().unwrap()).unwrap()
    };
    let mut say = async |message: Value| {
        program
            .write_all(format!("{message}\n").as_bytes())
            .await
            .unwrap();
    };
    let wait = json!({
        "name": "vanish_thread_wait",
        "arguments": { "threadId": "thread:limited", "timeoutMs": 40_000 },
    });
    say(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": wait })).await;
    say(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).await;
    say(json!({ "jsonrpc": "2.0", "id": "list", "method": "tools/list" })).await;
    // The list does not wait for the call before it.
    let list = next().await;
    assert_eq!(list["id"], "list");
    assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 2);
    // A call that is not wanted any more ends in the server too.
    let cancel = json!({ "requestId": 1 });
    say(json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": cancel })).await;
    say(json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" })).await;
    let pong = loop {
        let message = next().await;
        if message["id"] == 2 {
            break message;
        }
    };
    assert_eq!(pong["result"], json!({}));
    drop(program);
    bridge.await.unwrap().unwrap();
    world.stop().await;
}

#[tokio::test]
async fn the_bridge_says_when_the_server_is_gone() {
    let (mut program, input) = tokio::io::duplex(1 << 16);
    let (output, answers) = tokio::io::duplex(1 << 16);
    let gone = || std::future::ready(Err::<TcpStream, _>(std::io::Error::other("gone")));
    let bridge = tokio::spawn(pass_on(
        gone,
        Letterhead::new("x".to_owned(), None),
        input,
        output,
    ));
    program
        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"ping\"}\n")
        .await
        .unwrap();
    let line = BufReader::new(answers)
        .lines()
        .next_line()
        .await
        .unwrap()
        .unwrap();
    let answer: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(answer["id"], 7);
    assert_eq!(answer["error"]["message"], "Vanish cannot be reached: gone");
    drop(program);
    bridge.await.unwrap().unwrap();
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
    assert_eq!(got["server"], "Vanish");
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
