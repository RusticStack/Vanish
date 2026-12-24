//! The server's behavior on one connection, with paused time.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test code, including its helpers, may panic"
)]

mod common;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use common::{Frame, Raw, Served, TestService, serve, serve_with};
use serde_json::{Value, json};
use tokio::io::DuplexStream;
use tokio::time::Instant;
use vanish_rpc::{PART_BYTES, ServeEnd, ServeOptions};

const PONG: &str = r#"{"_tag":"Pong"}"#;

fn request(id: u64, tag: &str, payload: Value) -> String {
    json!({ "_tag": "Request", "id": id, "tag": tag, "payload": payload, "headers": [] })
        .to_string()
}

fn ack(id: u64) -> String {
    format!(r#"{{"_tag":"Ack","requestId":{id}}}"#)
}

async fn message(raw: &mut Raw<DuplexStream>) -> Value {
    serde_json::from_str(&raw.text().await).expect("json")
}

/// Everything the server has to say until it waits for the client.
async fn drain(raw: &mut Raw<DuplexStream>) -> Vec<Value> {
    // Paused time only moves on once every task is idle.
    tokio::time::sleep(Duration::from_millis(1)).await;
    raw.send(r#"{"_tag":"Ping"}"#).await;
    let mut messages = Vec::new();
    loop {
        let text = raw.text().await;
        if text == PONG {
            return messages;
        }
        messages.push(serde_json::from_str(&text).expect("json"));
    }
}

/// Lets a second pass, as a slow reader does, which keeps a byte window at its first size.
async fn slow_ack(raw: &mut Raw<DuplexStream>) -> Vec<Value> {
    tokio::time::sleep(Duration::from_secs(1)).await;
    raw.send(&ack(1)).await;
    drain(raw).await
}

#[tokio::test(start_paused = true)]
async fn streams_wait_for_acks_within_their_window() {
    const KIB64: usize = 64 * 1024;
    // tag, bytes per chunk, ackWindow, chunks in flight, chunks released by one Ack
    let cases = [
        ("terminal.attach", 1, 1, 64, 1),
        ("terminal.attach", KIB64, 1, 1, 1),
        ("orchestration.subscribeThread", KIB64 / 8, 1, 8, 1),
        ("count", 1, 1, 1, 1),
        ("orchestration.subscribeThread", 1, 4, 8, 4),
        ("count", 1, 4, 8, 4),
        ("terminal.attach", 1, 4, 64, 1),
        ("terminal.attach", KIB64, 4, 1, 1),
        ("terminal.observe", KIB64, 4, 1, 1),
    ];
    for (tag, size, ack_window, limit, released) in cases {
        let mut served = serve(&format!("ackWindow={ack_window}")).await;
        let raw = &mut served.raw;
        let context = format!("{tag}, {size} bytes, ackWindow={ack_window}");
        // A byte window's first chunk is tiny, so the round trip it shows does not widen it.
        let payload = if tag.starts_with("terminal.") {
            let mut sizes = vec![size; 200];
            sizes[0] = 1;
            json!({ "sizes": sizes, "pause": 50 })
        } else {
            json!({ "n": 200, "size": size, "pause": 50 })
        };
        raw.send(&request(1, tag, payload)).await;
        assert_eq!(prompt_first_ack(raw).await.len(), limit, "{context}");
        for _ in 0..3 {
            assert_eq!(slow_ack(raw).await.len(), released, "{context}");
        }
        raw.send(r#"{"_tag":"Interrupt","requestId":1}"#).await;
        assert_eq!(drain(raw).await[0]["exit"]["_tag"], "Failure", "{context}");
        assert_eq!(served.service.counters.running.load(Ordering::SeqCst), 0);
    }
}

#[tokio::test(start_paused = true)]
async fn byte_windows_count_bytes_across_large_chunks() {
    const K: usize = 1024;
    for tag in ["terminal.attach", "terminal.observe"] {
        let mut served = serve("ackWindow=4").await;
        let raw = &mut served.raw;
        let sizes = [1, 40 * K, 40 * K, 40 * K, 40 * K, 32 * K, 64 * K, 32 * K];
        let payload = json!({ "sizes": sizes, "pause": 50 });
        raw.send(&request(1, tag, payload)).await;
        // Two 40 KiB chunks pass the 64 KiB budget; a slow reader gets one more per Ack.
        assert_eq!(prompt_first_ack(raw).await.len(), 2, "{tag}");
        for _ in 0..4 {
            assert_eq!(slow_ack(raw).await.len(), 1, "{tag}");
        }
        // 32 KiB and 64 KiB are in flight: acknowledging only the small one releases nothing.
        assert_eq!(slow_ack(raw).await.len(), 0, "{tag}");
        let last = slow_ack(raw).await;
        assert_eq!(last[0]["_tag"], "Chunk", "{tag}");
    }
}

/// Acknowledges the first chunk promptly, which shows the server a round trip of 10 ms, and
/// returns what the server then sends before it waits.
async fn prompt_first_ack(raw: &mut Raw<DuplexStream>) -> Vec<Value> {
    let first = message(raw).await;
    assert_eq!(first["_tag"], "Chunk", "{first}");
    tokio::time::sleep(Duration::from_millis(10)).await;
    raw.send(&ack(1)).await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    drain(raw).await
}

/// Reads heartbeats and replies, with when each arrived.
async fn next_at(raw: &mut Raw<DuplexStream>, start: Instant) -> (u64, String) {
    let text = raw.text().await;
    (start.elapsed().as_secs(), text)
}

#[tokio::test(start_paused = true)]
async fn sends_a_heartbeat_only_after_twenty_quiet_seconds() {
    let mut served = serve("").await;
    let raw = &mut served.raw;
    let start = Instant::now();
    assert_eq!(next_at(raw, start).await, (20, PONG.to_owned()));
    assert_eq!(next_at(raw, start).await, (40, PONG.to_owned()));
    // Any write puts the next heartbeat off.
    tokio::time::sleep(Duration::from_secs(15)).await;
    raw.send(&request(1, "echo", Value::Null)).await;
    assert_eq!(next_at(raw, start).await.0, 55);
    assert_eq!(next_at(raw, start).await, (75, PONG.to_owned()));
}

#[tokio::test(start_paused = true)]
async fn a_client_can_ask_for_rare_heartbeats_or_none() {
    let mut served = serve("heartbeatSeconds=600").await;
    let start = Instant::now();
    assert_eq!(
        next_at(&mut served.raw, start).await,
        (600, PONG.to_owned())
    );

    let mut silent = serve("heartbeatSeconds=0").await;
    let waited = tokio::time::timeout(Duration::from_secs(24 * 60 * 60), silent.raw.text()).await;
    assert!(waited.is_err(), "said {waited:?}");
    // It still answers.
    silent.raw.send(r#"{"_tag":"Ping"}"#).await;
    assert_eq!(silent.raw.text().await, PONG);
}

#[tokio::test(start_paused = true)]
async fn closing_cancels_every_request() {
    for (ending, code) in [("client", 1000), ("shutdown", 1001), ("revoked", 1000)] {
        let Served {
            mut raw,
            service,
            ended,
            shutdown,
        } = serve("").await;
        raw.send(&request(1, "forever", Value::Null)).await;
        raw.send(&request(2, "sleep", json!({ "ms": 60000 }))).await;
        assert_eq!(drain(&mut raw).await.len(), 1);
        assert_eq!(service.counters.running.load(Ordering::SeqCst), 2);
        let expected = if ending == "client" {
            raw.close(code).await;
            ServeEnd::Closed(Some(code))
        } else {
            shutdown.send(code).expect("serving");
            ServeEnd::Shutdown
        };
        assert_eq!(raw.recv().await, Frame::Close(Some(code)), "{ending}");
        if ending != "client" {
            raw.close(code).await;
        }
        assert_eq!(ended.await.expect("serve"), expected, "{ending}");
        assert_eq!(service.counters.running.load(Ordering::SeqCst), 0);
        assert_eq!(service.counters.interrupted.load(Ordering::SeqCst), 2);
    }
}

#[tokio::test(start_paused = true)]
async fn a_dropped_connection_cancels_every_request() {
    let Served {
        mut raw,
        service,
        ended,
        shutdown: _shutdown,
    } = serve("").await;
    raw.send(&request(1, "count", json!({ "n": 10 }))).await;
    assert_eq!(drain(&mut raw).await.len(), 1);
    drop(raw);
    assert!(matches!(ended.await.expect("serve"), ServeEnd::Lost(_)));
    assert_eq!(service.counters.running.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn a_panicking_handler_fails_only_its_request() {
    let mut served = serve("").await;
    served.raw.send(&request(1, "panic", Value::Null)).await;
    assert_eq!(
        message(&mut served.raw).await["exit"]["cause"][0],
        json!({ "_tag": "Die", "defect": "handler panicked" })
    );
    served.raw.send(&request(1, "echo", json!(2))).await;
    assert_eq!(message(&mut served.raw).await["exit"]["value"], 2);
}

#[tokio::test(start_paused = true)]
async fn limits_the_requests_that_run_at_once() {
    let options = ServeOptions {
        max_requests: 1,
        ..ServeOptions::default()
    };
    let mut served = serve_with(Arc::new(TestService::default()), options).await;
    served.raw.send(&request(1, "forever", Value::Null)).await;
    served.raw.send(&request(2, "echo", Value::Null)).await;
    let messages = drain(&mut served.raw).await;
    let refused = messages
        .iter()
        .find(|message| message["requestId"] == 2)
        .expect("reply");
    assert_eq!(refused["exit"]["cause"][0]["_tag"], "Die");
}

#[tokio::test(start_paused = true)]
async fn splits_long_messages_for_clients_that_ask() {
    let text = "\u{1f600}".repeat(PART_BYTES);
    let mut served = serve("frameParts=1").await;
    served.raw.send(&request(1, "echo", json!(text))).await;
    let mut joined = String::new();
    let mut parts = 0;
    loop {
        let part = served.raw.text().await;
        assert!(part.len() <= PART_BYTES + 1, "{}", part.len());
        parts += 1;
        match part.strip_prefix('\u{1e}') {
            Some(head) => joined.push_str(head),
            None => {
                joined.push_str(&part);
                break;
            }
        }
    }
    assert_eq!(parts, 5);
    let exit: Value = serde_json::from_str(&joined).expect("json");
    assert_eq!(exit["exit"]["value"], text);
}

#[tokio::test(start_paused = true)]
async fn closes_on_frames_that_break_the_protocol() {
    for (first, payload, code) in [(0x81, &[0xFF][..], 1007), (0x83, b"x", 1002)] {
        let mut served = serve("").await;
        served.raw.send_frame(first, payload).await;
        assert_eq!(served.raw.recv().await, Frame::Close(Some(code)));
        served.raw.close(code).await;
        assert!(matches!(
            served.ended.await.expect("serve"),
            ServeEnd::Refused { .. }
        ));
    }
}

/// Every letter typed into a terminal is a request of its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn requests_that_keep_their_order_get_their_turn_in_it() {
    let mut served = serve("").await;
    for n in 0..2000 {
        served.raw.send(&request(n, "note", json!(n))).await;
    }
    for _ in 0..2000 {
        served.raw.text().await;
    }
    assert!(
        served
            .service
            .noted
            .lock()
            .await
            .iter()
            .copied()
            .eq(0..2000)
    );
}
