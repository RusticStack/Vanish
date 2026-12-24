#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::{Duration, Instant};

use common::*;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use vanish_http::{APP_HEADER, Limits};

const SOCKET: &str = "/ws?orchestrationProtocol=2";
const APP: (&str, &str) = (APP_HEADER, "test");

fn refused(reply: &Reply, code: &str, words: &str) {
    assert_eq!(reply.status, 403, "{}", reply.json());
    assert_eq!(reply.json()["code"], code);
    let message = reply.json()["message"].as_str().unwrap().to_owned();
    assert!(message.contains(words), "{message}");
}

#[tokio::test(flavor = "multi_thread")]
async fn this_pc_and_the_users_own_devices_are_let_in() {
    let live = live().await;
    let reply = get("127.0.0.1", live.local, &[]).await;
    assert_eq!(reply.status, 200);
    assert_eq!(reply.json()["orchestrationProtocolVersion"], 2);
    assert_eq!(reply.json()["capabilities"]["wsAckWindow"], 4);
    let found = live.server.on_tailnet();
    assert_eq!(found.address(), Some(live.tailnet));
    assert_eq!(found.name().unwrap(), "study-pc.tail1234.ts.net");
    // This PC by its own Tailscale address, and by 127.0.0.1 on that listener: nothing is asked.
    assert_eq!(get(PC, live.tailnet, &[]).await.status, 200);
    assert_eq!(get("127.0.0.1", live.tailnet, &[]).await.status, 200);
    assert_eq!(live.tailscale.asked(PC), 0);
    // Another device of the same user; the answer is used again.
    assert_eq!(get(PHONE, live.tailnet, &[]).await.status, 200);
    assert_eq!(get(PHONE, live.tailnet, &[]).await.status, 200);
    assert_eq!(live.tailscale.asked(PHONE), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn other_peoples_devices_are_refused_in_plain_words() {
    let live = live().await;
    for (device, words) in [
        (STRANGER, "another Tailscale user"),
        (TAGGED, "tagged in Tailscale"),
        (UNHEARD_OF, "could not say whose device"),
    ] {
        let reply = get(device, live.tailnet, &[]).await;
        refused(&reply, "device_refused", words);
        assert_eq!(reply.header("connection"), Some("close"));
        let (reply, _) = websocket(device, live.tailnet, SOCKET, &[APP]).await;
        refused(&reply, "device_refused", words);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tagged_pc_lets_no_other_device_in() {
    let tailscale = FakeTailscale::new("Running");
    tailscale.state.lock().unwrap().tagged_pc = true;
    let live = live_with(tailscale, Limits::default()).await;
    refused(
        &get(PHONE, live.tailnet, &[]).await,
        "device_refused",
        "has no Tailscale user of its own",
    );
    assert_eq!(get("127.0.0.1", live.local, &[]).await.status, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_host_must_name_the_listener() {
    let live = live().await;
    for host in ["127.0.0.1:1", "localhost", "LocalHost:5733"] {
        let reply = get("127.0.0.1", live.local, &[("Host", host)]).await;
        assert_eq!(reply.status, 200, "{host}");
    }
    // A web page that reaches the server through a name of its own, or through a proxy.
    for host in [
        "rebound.example",
        "127.0.0.1.rebound.example",
        "user@127.0.0.1",
        "127.0.0.2",
        "study-pc.tail1234.ts.net",
        "",
    ] {
        let reply = get("127.0.0.1", live.local, &[("Host", host)]).await;
        refused(&reply, "host_refused", "does not name this server");
    }
    for host in [PC, "study-pc.tail1234.ts.net.:80", "study-pc", "STUDY-PC"] {
        let reply = get(PHONE, live.tailnet, &[("Host", host)]).await;
        assert_eq!(reply.status, 200, "{host}");
    }
    for host in ["localhost", "127.0.0.1", "study-pc.other.ts.net"] {
        let reply = get(PHONE, live.tailnet, &[("Host", host)]).await;
        refused(&reply, "host_refused", "does not name this server");
    }
    for request in [
        "GET / HTTP/1.1\r\nConnection: close\r\n\r\n",
        "GET / HTTP/1.1\r\nHost: localhost\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    ] {
        let reply = Reply::parse(&raw("127.0.0.1", live.local, request.as_bytes()).await);
        assert_eq!(reply.status, 400);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_web_page_from_elsewhere_is_refused() {
    let live = live().await;
    let own = format!("http://{}", live.local);
    assert_eq!(
        get("127.0.0.1", live.local, &[("Origin", &own)])
            .await
            .status,
        200
    );
    for origin in [
        "http://evil.example",
        "null",
        "http://127.0.0.1",
        "https://localhost",
    ] {
        let reply = get("127.0.0.1", live.local, &[("Origin", origin)]).await;
        refused(&reply, "origin_refused", "Web pages");
        let headers = [APP, ("Origin", origin)];
        let (reply, _) = websocket("127.0.0.1", live.local, SOCKET, &headers).await;
        refused(&reply, "origin_refused", "Web pages");
    }
    let twice = [("Origin", own.as_str()), ("Origin", "http://evil.example")];
    let reply = get("127.0.0.1", live.local, &twice).await;
    refused(&reply, "origin_refused", "Web pages");
}

#[cfg(not(feature = "ts-client"))]
#[tokio::test(flavor = "multi_thread")]
async fn a_request_without_the_app_header_is_refused() {
    let live = live().await;
    for (method, path) in [
        ("GET", "/.well-known/vanish/environment"),
        ("POST", "/echo"),
        ("OPTIONS", "/echo"),
        ("GET", "/api/auth/session"),
    ] {
        let reply = exactly("127.0.0.1", live.local, method, path, &[], "").await;
        refused(&reply, "app_header_missing", APP_HEADER);
    }
    let (reply, _) = websocket("127.0.0.1", live.local, SOCKET, &[]).await;
    refused(&reply, "app_header_missing", APP_HEADER);
    // Nothing that only looks like a signed address gets by.
    for (method, path) in [
        ("POST", "/api/assets/token/a.png"),
        ("GET", "/api/assets/"),
        ("GET", "/api/assets//echo"),
        ("GET", "/api/assets/../echo"),
        ("GET", "/api/assets/token/../../../echo"),
        ("GET", "/api/assetsx/token/a.png"),
    ] {
        let reply = exactly("127.0.0.1", live.local, method, path, &[], "").await;
        refused(&reply, "app_header_missing", APP_HEADER);
    }
    // There is no sign-in to answer for.
    let reply = exactly(
        "127.0.0.1",
        live.local,
        "GET",
        "/api/auth/session",
        &[APP],
        "",
    )
    .await;
    assert_eq!(reply.status, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_signed_address_needs_no_app_header_but_every_other_check() {
    let live = live().await;
    let path = "/api/assets/token/my%20picture.png";
    // 404 comes from the app behind the door.
    for method in ["GET", "HEAD"] {
        let reply = exactly("127.0.0.1", live.local, method, path, &[], "").await;
        assert_eq!(reply.status, 404);
    }
    let foreign = [("Origin", "http://evil.example")];
    let reply = exactly("127.0.0.1", live.local, "GET", path, &foreign, "").await;
    refused(&reply, "origin_refused", "Web pages");
    let renamed = [("Host", "evil.example")];
    let reply = exactly("127.0.0.1", live.local, "GET", path, &renamed, "").await;
    refused(&reply, "host_refused", "Host");
    let reply = exactly(STRANGER, live.tailnet, "GET", path, &[], "").await;
    assert_eq!(reply.status, 403);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_webhook_needs_no_app_header_but_every_other_check() {
    let live = live().await;
    let path = "/api/hooks/one/secret";
    // 404 comes from the app behind the door.
    let reply = exactly("127.0.0.1", live.local, "POST", path, &[], "{}").await;
    assert_eq!(reply.status, 404);
    let reply = exactly(PHONE, live.tailnet, "POST", path, &[], "{}").await;
    assert_eq!(reply.status, 404);
    let foreign = [("Origin", "http://evil.example")];
    let reply = exactly("127.0.0.1", live.local, "POST", path, &foreign, "{}").await;
    refused(&reply, "origin_refused", "Web pages");
    let renamed = [("Host", "evil.example")];
    let reply = exactly("127.0.0.1", live.local, "POST", path, &renamed, "{}").await;
    refused(&reply, "host_refused", "Host");
    let reply = exactly(STRANGER, live.tailnet, "POST", path, &[], "{}").await;
    assert_eq!(reply.status, 403);
    for (method, path) in [
        ("GET", path),
        ("PUT", path),
        ("POST", "/api/hooks/one"),
        ("POST", "/api/hooks/one/"),
        ("POST", "/api/hooks//secret"),
        ("POST", "/api/hooks/../echo"),
        ("POST", "/api/hooks/one/secret/more"),
        ("POST", "/api/hooksx/one/secret"),
    ] {
        let reply = exactly("127.0.0.1", live.local, method, path, &[], "").await;
        refused(&reply, "app_header_missing", APP_HEADER);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn large_requests_are_refused() {
    let live = live().await;
    let echo = "/echo";
    let small = exactly("127.0.0.1", live.local, "POST", echo, &[APP], "hello").await;
    assert_eq!((small.status, small.body.as_slice()), (200, &b"hello"[..]));
    let large = "x".repeat(1024 * 1024 + 1);
    let reply = exactly("127.0.0.1", live.local, "POST", echo, &[APP], &large).await;
    assert_eq!(reply.status, 413);

    let mut chunked = format!(
        "POST /echo HTTP/1.1\r\nHost: localhost\r\n{APP_HEADER}: test\r\nTransfer-Encoding: chunked\r\n\r\n"
    );
    for _ in 0..17 {
        chunked.push_str(&format!("10000\r\n{}\r\n", "x".repeat(0x10000)));
    }
    chunked.push_str("0\r\n\r\n");
    let answer = raw("127.0.0.1", live.local, chunked.as_bytes()).await;
    // The server may reset the connection while the client still sends.
    if !answer.is_empty() {
        assert_eq!(Reply::parse(&answer).status, 413);
    }

    let header = "x".repeat(32 * 1024);
    let request = format!("GET / HTTP/1.1\r\nHost: localhost\r\nX-Large: {header}\r\n\r\n");
    let answer = raw("127.0.0.1", live.local, request.as_bytes()).await;
    if !answer.is_empty() {
        assert_eq!(Reply::parse(&answer).status, 431);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn slow_requests_are_cut_off_and_idle_connections_kept() {
    let limits = Limits {
        header_timeout: Duration::from_millis(400),
        idle_timeout: Duration::from_secs(3),
        ..Limits::default()
    };
    let live = live_with(FakeTailscale::new("Running"), limits).await;

    // Nothing at all, and half a head.
    for first in ["", "GET / HTTP/1.1\r\nHo"] {
        let started = Instant::now();
        raw("127.0.0.1", live.local, first.as_bytes()).await;
        let took = started.elapsed();
        assert!(took < Duration::from_secs(2), "{first:?} took {took:?}");
    }

    // A head that trickles in does not restart its time.
    let mut stream = connect("127.0.0.1", live.local).await;
    let started = Instant::now();
    for byte in b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n" {
        if stream.write_all(&[*byte]).await.is_err() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        if started.elapsed() > Duration::from_secs(1) {
            break;
        }
    }
    let mut rest = Vec::new();
    let _ = tokio::time::timeout(Duration::from_millis(500), stream.read_to_end(&mut rest))
        .await
        .expect("still open");
    assert!(!rest.starts_with(b"HTTP/1.1 403"));

    // A kept-alive connection may wait longer than a head may take.
    let request = format!("GET /x HTTP/1.1\r\nHost: localhost\r\n{APP_HEADER}: test\r\n\r\n");
    let mut stream = connect("127.0.0.1", live.local).await;
    let mut buffer = [0; 1024];
    for _ in 0..2 {
        stream.write_all(request.as_bytes()).await.unwrap();
        let read = stream.read(&mut buffer).await.unwrap();
        assert!(buffer[..read].starts_with(b"HTTP/1.1 404"));
        tokio::time::sleep(Duration::from_millis(900)).await;
    }

    // A body that does not arrive.
    let request = format!(
        "POST /echo HTTP/1.1\r\nHost: localhost\r\n{APP_HEADER}: test\r\nContent-Length: 10\r\n\r\nabc"
    );
    let answer = raw("127.0.0.1", live.local, request.as_bytes()).await;
    assert_eq!(Reply::parse(&answer).status, 408);
}

#[tokio::test(flavor = "multi_thread")]
async fn connections_are_bounded_per_side() {
    let limits = Limits {
        max_connections: 2,
        ..Limits::default()
    };
    let live = live_with(FakeTailscale::new("Running"), limits).await;
    let _first = connect(PHONE, live.tailnet).await;
    let _second = connect(PHONE, live.tailnet).await;
    assert!(raw(PHONE, live.tailnet, b"").await.is_empty());
    // Others filling their side leave this PC's alone.
    assert_eq!(get("127.0.0.1", live.local, &[]).await.status, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_socket_checks_the_protocol_and_compresses_for_other_devices() {
    let live = live().await;
    let offer = ("Sec-WebSocket-Extensions", "permessage-deflate");
    let (reply, _) = websocket("127.0.0.1", live.local, "/ws", &[APP]).await;
    assert_eq!(reply.status, 426);
    assert_eq!(reply.json()["orchestrationProtocolVersion"], 2);
    assert_eq!(reply.json()["code"], "orchestration_protocol_incompatible");

    for (from, to, compressed) in [
        ("127.0.0.1", live.local, false),
        (PC, live.tailnet, false),
        (PHONE, live.tailnet, true),
    ] {
        let (reply, _) = websocket(from, to, SOCKET, &[APP, offer]).await;
        assert_eq!(reply.status, 101);
        assert_eq!(
            reply.header("sec-websocket-extensions").is_some(),
            compressed,
            "{from}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_follows_tailscale() {
    let tailscale = FakeTailscale::new("Stopped");
    let server = server(tailscale.clone(), Limits::default());
    let local = format!("127.0.0.1:{}", server.port()).parse().unwrap();
    let pc = format!("{PC}:{}", server.port()).parse().unwrap();
    // Stopped: only this PC.
    listening(&server, &[]).await;
    assert!(tokio::net::TcpStream::connect(pc).await.is_err());

    tailscale.change(|state| state.backend = "Running");
    listening(&server, &[PC]).await;
    let (reply, mut socket) = websocket(PHONE, pc, SOCKET, &[APP]).await;
    assert_eq!(reply.status, 101);

    // A new address: the old one is left, with its sockets.
    tailscale.change(|state| state.addresses = vec!["127.0.0.7"]);
    listening(&server, &["127.0.0.7"]).await;
    assert_eq!(close_code(&mut socket).await, 1001);
    assert!(tokio::net::TcpStream::connect(pc).await.is_err());

    tailscale.change(|state| state.backend = "Stopped");
    listening(&server, &[]).await;
    assert_eq!(get("127.0.0.1", local, &[]).await.status, 200);

    let (reply, mut socket) = websocket("127.0.0.1", local, SOCKET, &[APP]).await;
    assert_eq!(reply.status, 101);
    server.shutdown().await;
    assert_eq!(close_code(&mut socket).await, 1001);
    assert!(tokio::net::TcpStream::connect(local).await.is_err());
}
