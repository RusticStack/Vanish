//! Vanish signed in to one of the user's MCP servers, for all chats.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod support;

use bytes::Bytes;
use http_body_util::{BodyExt as _, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use support::World;
use support::upstream::{PATIENCE, Upstream, field};
use tokio::net::TcpStream;
use vanish_contracts::{
    McpGatewayServer, McpGatewayServerInput, McpGatewayServerSignIn as SignIn,
    McpGatewayServersInput, McpGatewaySignInCompleteInput, McpGatewaySignOutInput,
    McpServerTransport, ProviderThreadId, ThreadId,
};
use vanish_core::decide::View;
use vanish_core::ids::run_signal_turn_item;
use vanish_core::sessions::mcp::{McpServer, McpSessions as _};
use vanish_mcp::sessions::ChatSessions;

const CALLER: &str = "thread:caller";

type Headers<'a> = &'a [(&'a str, &'a str)];

fn settings(url: &str) -> Value {
    let http = |url: &str| {
        json!({
            "enabled": true,
            "transport": {
                "type": "http",
                "url": url,
                "headers": [{ "name": "X-Team", "value": "${TEST_TOKEN}" }],
            },
        })
    };
    json!({
        "mcpGatewayEnabled": true,
        "dismissedMcpSignIns": ["other", "tickets"],
        "mcpServers": {
            "tickets": http(url),
            "open": http("http://tickets.example/mcp"),
            "local": {
                "enabled": true,
                "transport": { "type": "stdio", "command": "run-me", "args": ["${TEST_TOKEN}"], "env": [] },
            },
        },
    })
}

fn input(server: &str) -> McpGatewayServerInput {
    McpGatewayServerInput {
        server: server.to_owned(),
        project_id: None,
    }
}

async fn sign_in(world: &World, upstream: &Upstream) {
    let started = world.mcp.gateway_sign_in_start(input("tickets")).await;
    let page = started.unwrap().authorization_url;
    let completed = world
        .mcp
        .gateway_sign_in_complete(McpGatewaySignInCompleteInput {
            server: "tickets".to_owned(),
            project_id: None,
            callback_url: upstream.approve(&page),
        });
    completed.await.unwrap();
}

async fn listed(world: &World, name: &str) -> McpGatewayServer {
    let servers = world.mcp.gateway_servers(McpGatewayServersInput::default());
    let servers = servers.await.unwrap().servers;
    servers.into_iter().find(|own| own.name == name).unwrap()
}

/// The servers a chat's program is started with.
async fn offered(world: &World) -> Vec<McpServer> {
    let sessions = ChatSessions::default();
    sessions.connect(Some(world.mcp.clone()));
    let thread = ThreadId::new(CALLER).unwrap();
    sessions.mcp_session(&thread).await.unwrap().servers
}

struct Relayed {
    status: u16,
    headers: http::HeaderMap,
    body: Value,
}

async fn send(
    world: &World,
    name: &str,
    headers: Headers<'_>,
    body: &str,
) -> http::Response<hyper::body::Incoming> {
    let address = world.url.trim_start_matches("http://");
    let address = address.trim_end_matches("/mcp");
    let socket = TcpStream::connect(address).await.unwrap();
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(socket))
        .await
        .unwrap();
    tokio::spawn(connection);
    let mut request = http::Request::post(format!("/mcp/up/{name}"))
        .header("host", address)
        .header("x-vanish-app", "agent")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let body = Full::new(Bytes::from(body.to_owned()));
    let request = request.body(body).unwrap();
    let answer = tokio::time::timeout(PATIENCE, sender.send_request(request)).await;
    answer.unwrap().unwrap()
}

async fn relayed(world: &World, name: &str, headers: Headers<'_>, body: &str) -> Relayed {
    let (head, body) = send(world, name, headers, body).await.into_parts();
    let body = body.collect().await.unwrap().to_bytes();
    Relayed {
        status: head.status.as_u16(),
        headers: head.headers,
        body: serde_json::from_slice(&body).unwrap_or(Value::Null),
    }
}

fn call() -> String {
    json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "x" } })
        .to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_serves_every_chat_and_ends_when_the_user_says() {
    let upstream = Upstream::start().await;
    let world = World::of("read", &settings(&upstream.url())).await;
    let token = format!("Bearer {}", world.token(CALLER, "codex"));
    let auth = [("authorization", token.as_str())];

    let shown = listed(&world, "tickets").await;
    assert_eq!(shown.sign_in, SignIn::SignedOut);
    assert!(shown.unavailable.is_none());
    let local = listed(&world, "local").await;
    assert_eq!(local.summary, "run-me ${TEST_TOKEN}", "no secret is shown");
    assert_eq!(local.sign_in, SignIn::NoSignIn);
    let unsafe_one = listed(&world, "open").await;
    assert_eq!(
        serde_json::to_value(unsafe_one.unavailable).unwrap(),
        "insecure-address"
    );
    // Before the sign-in the program goes to the server itself, as the settings say.
    let own = offered(&world).await;
    let McpServerTransport::Http(http) = &own
        .iter()
        .find(|own| own.name == "tickets")
        .unwrap()
        .transport
    else {
        panic!("not a server at an address")
    };
    assert_eq!(http.url, upstream.url());

    sign_in(&world, &upstream).await;
    assert_eq!(listed(&world, "tickets").await.sign_in, SignIn::SignedIn);
    let exchange = upstream.asked("/token");
    assert_eq!(exchange.len(), 1);
    assert_eq!(
        field(&exchange[0].body, "client_id").as_deref(),
        Some("registered")
    );
    assert_eq!(field(&exchange[0].body, "resource"), Some(upstream.url()));

    let own = offered(&world).await;
    let McpServerTransport::Http(http) = &own
        .iter()
        .find(|own| own.name == "tickets")
        .unwrap()
        .transport
    else {
        panic!("not a server at an address")
    };
    assert_eq!(http.url, format!("{}/up/tickets", world.url));
    let given = format!("{own:?}");
    assert!(
        !given.contains("access-1"),
        "the program never sees the token"
    );

    let headers = [auth[0], ("mcp-session-id", "theirs"), ("cookie", "c=d")];
    let answer = relayed(&world, "tickets", &headers, &call()).await;
    assert_eq!((answer.status, &answer.body["result"]), (200, &json!({})));
    assert_eq!(answer.headers["mcp-session-id"], "theirs");
    assert!(answer.headers.get("set-cookie").is_none());
    let asked = upstream.asked("/mcp").pop().unwrap();
    assert_eq!(asked.headers["authorization"], "Bearer access-1");
    assert_eq!(asked.headers["x-team"], "from the environment");
    assert_eq!(asked.headers["mcp-session-id"], "theirs");
    assert_eq!(asked.body, call());
    for name in ["cookie", "x-vanish-app"] {
        assert!(!asked.headers.contains_key(name), "{name}");
    }

    // The server ended the token early: one new token, and the program notices nothing.
    upstream.end_token();
    let answer = relayed(&world, "tickets", &auth, &call()).await;
    assert_eq!(answer.status, 200);
    assert_eq!(upstream.asked("/token").len(), 2);

    // The user signs out while an answer still comes.
    let events = upstream.stream();
    let mut open = send(&world, "tickets", &auth, &call()).await.into_body();
    events
        .send(Bytes::from_static(b"data: 1\n\n"))
        .await
        .unwrap();
    let first = tokio::time::timeout(PATIENCE, open.frame()).await.unwrap();
    assert_eq!(
        &first.unwrap().unwrap().into_data().unwrap()[..],
        b"data: 1\n\n"
    );
    let sign_out = McpGatewaySignOutInput {
        server: "tickets".to_owned(),
        project_id: None,
        removing_from: None,
    };
    world.mcp.gateway_sign_out(sign_out).await.unwrap();
    let end = tokio::time::timeout(PATIENCE, open.frame()).await.unwrap();
    assert!(end.is_none(), "the stream ends");
    assert_eq!(listed(&world, "tickets").await.sign_in, SignIn::SignedOut);
    let answer = relayed(&world, "tickets", &auth, &call()).await;
    assert_eq!(answer.status, 401);
    assert_eq!(answer.body["error"], "mcp_sign_in_required");
    world.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_revoked_sign_in_is_asked_for_again() {
    let upstream = Upstream::start().await;
    let world = World::of("read", &settings(&upstream.url())).await;
    let token = format!("Bearer {}", world.token(CALLER, "codex"));
    let auth = [("authorization", token.as_str())];
    // The turn the call belongs to runs on a session.
    let thread = ThreadId::new(CALLER).unwrap();
    let id = thread.clone();
    let runs = world
        .env
        .store
        .read(move |conn| View::new(conn).live_runs(&id));
    let mut run = runs.await.unwrap().pop().unwrap();
    run.provider_thread_id = Some(ProviderThreadId::new("provider-thread:x").unwrap());
    let event = json!([{
        "id": "event:test:1",
        "type": "run.updated",
        "threadId": thread,
        "runId": run.id,
        "occurredAt": "2026-01-01T00:00:00.000Z",
        "payload": run,
    }]);
    world.seed(&event).await;
    let notice = async || {
        let id = run_signal_turn_item(&run.id, "mcp-gateway-sign-in:tickets");
        let item = world
            .env
            .store
            .read(move |conn| View::new(conn).turn_item(&id));
        let item = item.await.unwrap();
        item.map(|item| serde_json::to_value(item).unwrap())
    };

    sign_in(&world, &upstream).await;
    // Whoever signs in wants to hear of the server again.
    let left = world.settings.get().unwrap().dismissed_mcp_sign_ins.clone();
    assert_eq!(left, ["other"]);
    upstream.revoke();
    let hello = json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize" }).to_string();
    let answer = relayed(&world, "tickets", &auth, &hello).await;
    assert_eq!(answer.status, 401);
    assert_eq!(
        notice().await,
        None,
        "a chat that never uses the server is left alone"
    );
    let answer = relayed(&world, "tickets", &auth, &call()).await;
    let asked = notice().await.unwrap();
    assert_eq!(asked["mcpSignIn"], json!({ "server": "tickets" }));
    assert_eq!(asked["title"], "MCP server tickets needs a sign-in");
    assert_eq!(answer.status, 401);
    assert_eq!(
        answer.body["message"],
        "Sign in to tickets in Vanish, then try again."
    );
    assert_eq!(listed(&world, "tickets").await.sign_in, SignIn::SignedOut);
    let again = relayed(&world, "tickets", &auth, &call()).await;
    assert_eq!(again.status, 401);
    // Not asked a second time with a token that is known to be bad.
    assert_eq!(upstream.asked("/token").len(), 2);
    world.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_chats_own_servers_are_passed_on() {
    let upstream = Upstream::start().await;
    let world = World::of("read", &settings(&upstream.url())).await;
    let token = format!("Bearer {}", world.token(CALLER, "codex"));
    let auth = [("authorization", token.as_str())];
    sign_in(&world, &upstream).await;
    let before = upstream.asked("/mcp").len();
    let page = world.url.trim_end_matches("/mcp");
    let refused: [(&str, Headers<'_>, u16); 6] = [
        ("tickets", &[], 401),
        ("tickets", &[("authorization", "Bearer nonsense")], 401),
        ("tickets", &[auth[0], ("origin", page)], 403),
        ("nobody", &auth, 404),
        ("open", &auth, 404),
        ("local", &auth, 404),
    ];
    for (name, headers, status) in refused {
        let answer = relayed(&world, name, headers, &call()).await;
        assert_eq!(answer.status, status, "{name} {headers:?}");
    }
    assert_eq!(
        upstream.asked("/mcp").len(),
        before,
        "nothing was passed on"
    );

    // A server cannot send the token elsewhere.
    upstream.break_with(Some(307));
    let answer = relayed(&world, "tickets", &auth, &call()).await;
    assert_eq!(answer.status, 502);
    assert_eq!(answer.body["error"], "mcp_upstream_redirect");
    assert!(answer.headers.get("location").is_none());
    upstream.break_with(Some(500));
    assert_eq!(relayed(&world, "tickets", &auth, &call()).await.status, 500);
    world.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_browsers_own_answer_ends_a_sign_in() {
    let upstream = Upstream::start().await;
    let world = World::of("read", &settings(&upstream.url())).await;
    let finish = async |address: String| {
        let completed = world
            .mcp
            .gateway_sign_in_complete(McpGatewaySignInCompleteInput {
                server: "tickets".to_owned(),
                project_id: None,
                callback_url: address,
            });
        completed.await.map(drop).map_err(|error| error.detail)
    };
    assert_eq!(
        finish("http://127.0.0.1:1/callback?code=a&state=b".to_owned()).await,
        Err("Start the sign-in to tickets again.".to_owned())
    );
    let started = world.mcp.gateway_sign_in_start(input("tickets")).await;
    let good = upstream.approve(&started.unwrap().authorization_url);
    let foreign = "That address isn't from this sign-in. Paste the address your browser went to after you approved.";
    let (address, query) = good.split_once('?').unwrap();
    let state = field(query, "state").unwrap();
    for bad in [
        format!("{address}?code=the-code&state=other"),
        format!("http://127.0.0.1:1/callback?{query}"),
        format!("https://evil.example/callback?{query}"),
    ] {
        assert_eq!(finish(bad).await, Err(foreign.to_owned()));
    }
    assert_eq!(
        finish(format!("{address}?error=access_denied&state={state}")).await,
        Err("The sign-in to tickets was declined.".to_owned())
    );
    assert!(upstream.asked("/token").is_empty(), "no code left");
    // As a browser shows it, without its beginning.
    let short = good.trim_start_matches("http://").to_owned();
    assert_eq!(finish(short.clone()).await, Ok(()));
    assert!(finish(short).await.is_err(), "good only once");

    for (name, detail) in [
        ("nobody", "nobody isn't one of this environment's servers."),
        ("local", "Vanish can't sign local in for the gateway."),
        ("open", "Vanish can't sign open in for the gateway."),
    ] {
        let refused = world.mcp.gateway_sign_in_start(input(name)).await;
        assert_eq!(refused.unwrap_err().detail, detail);
    }
    world.stop().await;
}
