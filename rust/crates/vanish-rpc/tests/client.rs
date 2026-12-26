//! The client's behavior against a scripted server, with paused time: the liveness rules,
//! cancellation, and every way a connection ends.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test code, including its helpers, may panic"
)]

mod common;

use std::time::Duration;

use common::{Frame, Raw};
use serde_json::{Value, json};
use tokio::io::DuplexStream;
use tokio::time::Instant;
use vanish_rpc::{Acks, CallError, Client, ClientOptions, ConnectError, Disconnect, PingGroup, ws};

const PING: &str = r#"{"_tag":"Ping"}"#;
const PONG: &str = r#"{"_tag":"Pong"}"#;

async fn connect_with(options: ClientOptions) -> (Client, Raw<DuplexStream>) {
    let (near, far) = tokio::io::duplex(1024 * 1024);
    let options = ClientOptions {
        compression: ws::Compression::Off,
        ..options
    };
    let (client, (server, _)) = tokio::join!(
        Client::connect_over(near, "ws://test/ws", options),
        Raw::server(far)
    );
    (client.expect("connect"), server)
}

async fn connect() -> (Client, Raw<DuplexStream>) {
    connect_with(ClientOptions::default()).await
}

async fn message(server: &mut Raw<DuplexStream>) -> Value {
    serde_json::from_str(&server.text().await).expect("json")
}

fn chunk(id: u64, value: u64) -> String {
    format!(r#"{{"_tag":"Chunk","requestId":{id},"values":[{value}]}}"#)
}

fn exit(id: u64) -> String {
    format!(r#"{{"_tag":"Exit","requestId":{id},"exit":{{"_tag":"Success","value":{id}}}}}"#)
}

fn spawn_call(client: &Client) -> tokio::task::JoinHandle<Result<String, CallError>> {
    let client = client.clone();
    tokio::spawn(async move {
        let value = client.call("m", &Value::Null).await?;
        Ok(value.get().to_owned())
    })
}

#[tokio::test(start_paused = true)]
async fn pings_an_idle_socket_and_gives_it_up_without_an_answer() {
    let start = Instant::now();
    let (client, mut server) = connect().await;
    let call = spawn_call(&client);
    assert_eq!(message(&mut server).await["_tag"], "Request");
    for at in [5, 10] {
        assert_eq!(server.text().await, PING);
        assert_eq!(start.elapsed().as_secs(), at);
        server.send(PONG).await;
    }
    // Silence from here: the last message was at 10 s.
    assert_eq!(client.closed().await, Disconnect::PingTimeout);
    assert_eq!(start.elapsed().as_secs(), 25);
    let failed = call.await.expect("task");
    assert!(
        matches!(
            failed,
            Err(CallError::Disconnected(Disconnect::PingTimeout))
        ),
        "{failed:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn does_not_ping_while_messages_arrive_and_counts_parts() {
    let (client, mut server) = connect().await;
    let call = spawn_call(&client);
    server.text().await;
    // One long message arriving part by part, far longer than the ping timeout.
    let text = "x".repeat(20);
    let reply =
        format!(r#"{{"_tag":"Exit","requestId":0,"exit":{{"_tag":"Success","value":"{text}"}}}}"#);
    let (head, last) = reply.split_at(reply.len() - 10);
    for part in head.as_bytes().chunks(8) {
        tokio::time::sleep(Duration::from_secs(4)).await;
        let part = std::str::from_utf8(part).expect("ascii");
        server.send(&format!("\u{1e}{part}")).await;
    }
    server.send(last).await;
    assert_eq!(
        call.await.expect("task").expect("reply"),
        format!("\"{text}\"")
    );
    assert!(client.inbound_messages() > 10);
    // Quiet again, so the next thing sent is a ping: none went out in between.
    let quiet = Instant::now();
    assert_eq!(server.text().await, PING);
    assert_eq!(quiet.elapsed().as_secs(), 4 + 1);
}

#[tokio::test(start_paused = true)]
async fn connections_of_a_group_ping_together() {
    let options = ClientOptions {
        ping_group: Some(PingGroup::default()),
        ..ClientOptions::default()
    };
    let (_first, mut first) = connect_with(options.clone()).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let (_second, mut second) = connect_with(options).await;
    let start = Instant::now();
    assert_eq!(first.text().await, PING);
    assert_eq!(second.text().await, PING);
    // The second was not due for another two seconds.
    assert_eq!(start.elapsed().as_secs(), 3);
}

#[tokio::test(start_paused = true)]
async fn reports_whether_a_request_awaits_a_reply() {
    let (client, mut server) = connect().await;
    let mut awaiting = client.awaiting_reply();
    assert!(!*awaiting.borrow());
    let call = spawn_call(&client);
    awaiting.wait_for(|waiting| *waiting).await.expect("open");
    server.text().await;
    server.send(&exit(0)).await;
    awaiting.wait_for(|waiting| !*waiting).await.expect("open");
    call.await.expect("task").expect("reply");
}

#[tokio::test(start_paused = true)]
async fn dropping_a_request_interrupts_it() {
    let (client, mut server) = connect().await;
    let stream = client
        .subscribe("m", &Value::Null, Acks::Batched)
        .await
        .expect("subscribe");
    server.text().await;
    drop(stream);
    assert_eq!(
        message(&mut server).await,
        json!({ "_tag": "Interrupt", "requestId": 0 })
    );
    let call = spawn_call(&client);
    server.text().await;
    call.abort();
    assert_eq!(
        message(&mut server).await,
        json!({ "_tag": "Interrupt", "requestId": 1 })
    );
    // What still arrives for them is ignored.
    server.send(&chunk(0, 1)).await;
    server.send(&exit(1)).await;
    let call = spawn_call(&client);
    server.text().await;
    server.send(&exit(2)).await;
    assert_eq!(call.await.expect("task").expect("reply"), "2");
}

#[tokio::test(start_paused = true)]
async fn acknowledges_taken_chunks_by_the_window_in_force() {
    let (client, mut server) = connect().await;
    let mut stream = client
        .subscribe("m", &Value::Null, Acks::Batched)
        .await
        .expect("subscribe");
    server.text().await;
    for value in 0..5 {
        server.send(&chunk(0, value)).await;
    }
    stream.next().await.expect("open").expect("value");
    assert_eq!(message(&mut server).await["_tag"], "Ack");
    // A server that advertises a larger window after connecting.
    client.set_ack_window(4);
    for _ in 1..5 {
        stream.next().await.expect("open").expect("value");
    }
    assert_eq!(message(&mut server).await["_tag"], "Ack");
    server.send(&exit(0)).await;
    assert!(stream.next().await.is_none());
}

#[tokio::test(start_paused = true)]
async fn refuses_a_stream_that_ignores_the_window() {
    let (client, mut server) = connect().await;
    let mut stream = client
        .subscribe("m", &Value::Null, Acks::Batched)
        .await
        .expect("subscribe");
    server.text().await;
    for value in 0..200 {
        server.send(&chunk(0, value)).await;
    }
    // Nothing was taken, so no Ack was sent: the next frame gives up on the stream.
    assert_eq!(message(&mut server).await["_tag"], "Interrupt");
    let mut taken = 0;
    let error = loop {
        match stream.next().await.expect("an error ends it") {
            Ok(_) => taken += 1,
            Err(error) => break error,
        }
    };
    assert_eq!(taken, 128);
    assert!(matches!(error, CallError::Protocol(_)), "{error:?}");
}

#[tokio::test(start_paused = true)]
async fn a_batch_of_replies_is_checked_before_any_reply_takes_effect() {
    let (client, mut server) = connect().await;
    let call = spawn_call(&client);
    server.text().await;
    server.send(&format!("[{}, {{}}]", exit(0))).await;
    assert!(matches!(
        call.await.expect("task"),
        Err(CallError::Protocol(_))
    ));

    let next = spawn_call(&client);
    server.text().await;
    server.send(&format!(" [{PONG}, {}] ", exit(1))).await;
    assert_eq!(next.await.expect("task").expect("reply"), "1");
}

#[tokio::test(start_paused = true)]
async fn a_server_defect_fails_everything_pending() {
    let (client, mut server) = connect().await;
    let calls = [spawn_call(&client), spawn_call(&client)];
    server.text().await;
    server.text().await;
    server.send(r#"{"_tag":"Defect","defect":"broken"}"#).await;
    for call in calls {
        let failed = call.await.expect("task");
        assert!(
            matches!(&failed, Err(CallError::Defect(defect)) if defect.get() == "\"broken\""),
            "{failed:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn every_way_a_connection_ends_fails_what_is_pending() {
    for ending in ["server", "lost", "client"] {
        let (client, mut server) = connect().await;
        let call = spawn_call(&client);
        server.text().await;
        let expected = match ending {
            "server" => {
                server.close(1001).await;
                assert_eq!(server.recv().await, Frame::Close(Some(1001)));
                Disconnect::Closed {
                    code: Some(1001),
                    reason: String::new(),
                }
            }
            "lost" => {
                drop(server);
                client.closed().await
            }
            _ => {
                client.close();
                assert_eq!(server.recv().await, Frame::Close(Some(1000)));
                server.close(1000).await;
                Disconnect::ClosedByClient
            }
        };
        assert_eq!(client.closed().await, expected, "{ending}");
        if ending == "lost" {
            assert!(matches!(expected, Disconnect::Lost(_)), "{expected:?}");
        }
        let failed = call.await.expect("task");
        assert!(
            matches!(&failed, Err(CallError::Disconnected(reason)) if *reason == expected),
            "{ending}: {failed:?}"
        );
        let refused = client.call("m", &Value::Null).await;
        assert!(matches!(refused, Err(CallError::Disconnected(_))));
    }
}

#[tokio::test(start_paused = true)]
async fn closes_when_the_last_handle_is_dropped() {
    let (client, mut server) = connect().await;
    let stream = client
        .subscribe("m", &Value::Null, Acks::Batched)
        .await
        .expect("subscribe");
    server.text().await;
    drop(client);
    server.send(&chunk(0, 1)).await;
    drop(stream);
    assert_eq!(message(&mut server).await["_tag"], "Interrupt");
    assert_eq!(server.recv().await, Frame::Close(Some(1000)));
}

#[tokio::test(start_paused = true)]
async fn gives_up_on_an_upgrade_that_is_never_answered() {
    let (near, _far) = tokio::io::duplex(1024);
    let start = Instant::now();
    let refused = Client::connect_over(near, "ws://test/ws", ClientOptions::default()).await;
    assert!(matches!(refused, Err(ConnectError::Timeout)));
    assert_eq!(start.elapsed().as_secs(), 15);
}
