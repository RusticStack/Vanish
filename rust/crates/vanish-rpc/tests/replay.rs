//! Replays the exchanges recorded from the TypeScript client and server (`node
//! tests/peer/peer.mjs record tests/fixtures`), so this needs no Node: the Rust server must answer
//! the recorded client frames with the recorded server frames, and the Rust client must send the
//! recorded client frames and observe what the TypeScript client observed.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test code, including its helpers, may panic"
)]

mod common;

use std::collections::HashMap;
use std::time::Duration;

use common::scenarios::{collect, describe, subscribe, value};
use common::{Frame, Raw, serve};
use serde_json::value::RawValue;
use serde_json::{Value, json};
use tokio::io::DuplexStream;
use vanish_rpc::{Client, ClientOptions, ws};

const SESSIONS: [&str; 16] = [
    "echo",
    "nothing",
    "fail",
    "die",
    "unknown",
    "stream",
    "batched",
    "empty",
    "streamFail",
    "streamDie",
    "acks",
    "terminalAcks",
    "large",
    "cancelStream",
    "cancelCall",
    "idle",
];

struct Step {
    from_client: bool,
    text: String,
}

#[derive(serde::Deserialize)]
struct Recorded {
    tag: Option<String>,
    payload: Option<Box<RawValue>>,
}

fn session(name: &str) -> (Vec<Step>, Value) {
    let mut fixture = common::fixture(&format!("session-{name}.json"));
    let steps = fixture["frames"]
        .as_array()
        .expect("frames")
        .iter()
        .map(|frame| Step {
            from_client: frame["from"] == "client",
            text: frame["text"].as_str().expect("text").to_owned(),
        })
        .collect();
    (steps, fixture["observed"].take())
}

/// Effect numbers the fiber that interrupted; the number means nothing to a peer.
fn without_fiber_id(frame: &str) -> String {
    match frame.split_once("\"fiberId\":") {
        Some((head, tail)) => {
            let rest = tail.trim_start_matches(|c: char| c.is_ascii_digit());
            format!("{head}\"fiberId\":0{rest}")
        }
        None => frame.to_owned(),
    }
}

/// Nothing else is on its way: the next thing the server says is the answer to a ping.
async fn assert_quiet(raw: &mut Raw<DuplexStream>, context: &str) {
    tokio::time::sleep(Duration::from_millis(20)).await;
    raw.send(r#"{"_tag":"Ping"}"#).await;
    assert_eq!(raw.text().await, r#"{"_tag":"Pong"}"#, "{context}");
}

#[tokio::test]
async fn rust_server_answers_like_the_typescript_server() {
    for name in SESSIONS {
        let (steps, _) = session(name);
        let mut served = serve("ackWindow=4&frameParts=1").await;
        let mut waiting_on_client = false;
        for (index, step) in steps.iter().enumerate() {
            let context = format!("{name}, frame {index}");
            if step.from_client {
                // The TypeScript server sent nothing more before this frame reached it.
                if step.text.contains("\"Ack\"") && !waiting_on_client {
                    assert_quiet(&mut served.raw, &context).await;
                }
                served.raw.send(&step.text).await;
                waiting_on_client = false;
            } else {
                let got = tokio::time::timeout(Duration::from_secs(5), served.raw.text())
                    .await
                    .unwrap_or_else(|_| panic!("{context}: no frame"));
                let (got, expected) = (without_fiber_id(&got), without_fiber_id(&step.text));
                assert!(
                    got == expected,
                    "{context}:\n got {got:.300}\nwant {expected:.300}"
                );
                waiting_on_client = false;
            }
        }
        assert_quiet(&mut served.raw, name).await;
    }
}

#[tokio::test]
async fn rust_server_handles_misbehaving_clients_like_the_typescript_server() {
    let cases = common::fixture("misbehaviour.json");
    for (name, case) in cases.as_object().expect("cases") {
        let mut served = serve("").await;
        for step in case["steps"].as_array().expect("steps") {
            let text = step["text"].as_str().expect("text");
            if step["from"] == "client" {
                let opcode = if step["binary"] == true { 0x82 } else { 0x81 };
                served.raw.send_frame(opcode, text.as_bytes()).await;
                continue;
            }
            let got: Value = serde_json::from_str(&served.raw.text().await).expect("json");
            let expected: Value = serde_json::from_str(text).expect("json");
            if name == "notJson" && expected["_tag"] == "Defect" {
                // The parser's wording is V8's.
                assert_eq!(got["_tag"], "Defect");
                assert_eq!(got["defect"]["name"], expected["defect"]["name"]);
            } else {
                assert_eq!(got, expected, "{name}");
            }
        }
        match case["close"].as_u64() {
            Some(code) => {
                let got = served.raw.recv().await;
                assert_eq!(got, Frame::Close(Some(code as u16)), "{name}");
            }
            None => assert_quiet(&mut served.raw, name).await,
        }
    }
}

/// What the TypeScript client did to produce a recording, done with the Rust client. Returns what
/// it observed, in the recording's shape.
async fn act(client: &Client, name: &str, requests: &[(String, Box<RawValue>)]) -> Value {
    let (tag, payload) = requests[0].clone();
    let call = |tag: String, payload: Box<RawValue>| async move {
        let result = client.call(&tag, &payload).await;
        describe(result.map(|json| value(&json)))
    };
    match name {
        "cancelStream" => {
            let mut stream = subscribe(client, &tag, payload).await;
            let first = value(&stream.next().await.expect("open").expect("value"));
            json!([first])
        }
        "cancelCall" => {
            let timed_out =
                tokio::time::timeout(Duration::from_millis(100), client.call(&tag, &payload))
                    .await
                    .is_err();
            json!({ "timedOut": timed_out })
        }
        "idle" => {
            tokio::time::sleep(Duration::from_millis(5500)).await;
            call(tag, payload).await
        }
        "large" => {
            let text = call(tag, payload).await["value"]["text"]
                .as_str()
                .expect("text")
                .to_owned();
            let (tag, payload) = requests[1].clone();
            let streamed = collect(subscribe(client, &tag, payload).await).await;
            let lengths: Vec<usize> = streamed["values"]
                .as_array()
                .expect("values")
                .iter()
                .map(|item| item["pad"].as_str().expect("pad").len())
                .collect();
            json!({ "length": text.encode_utf16().count(), "equal": true, "streamed": lengths })
        }
        _ if ["count", "terminal.attach"].contains(&tag.as_str()) => {
            collect(subscribe(client, &tag, payload).await).await
        }
        _ => call(tag, payload).await,
    }
}

#[tokio::test(start_paused = true)]
async fn rust_client_behaves_like_the_typescript_client() {
    for name in SESSIONS {
        let (mut steps, observed) = session(name);
        // Acks the TypeScript client sent for a request that had already ended.
        let mut ended = Vec::new();
        steps.retain(|step| {
            let frame: Value = if step.text.starts_with('{') {
                serde_json::from_str(&step.text).unwrap_or_default()
            } else {
                Value::Null
            };
            if frame["_tag"] == "Exit" {
                ended.push(frame["requestId"].clone());
            }
            !(frame["_tag"] == "Ack" && ended.contains(&frame["requestId"]))
        });
        // Raw payloads keep their key order, so the frames can be compared byte for byte.
        let requests: Vec<(String, Box<RawValue>)> = steps
            .iter()
            .filter(|step| step.from_client)
            .filter_map(|step| serde_json::from_str::<Recorded>(&step.text).ok())
            .filter_map(|frame| {
                let null = || RawValue::from_string("null".to_owned()).expect("json");
                Some((frame.tag?, frame.payload.unwrap_or_else(null)))
            })
            .collect();

        let (near, far) = tokio::io::duplex(1024 * 1024);
        let options = ClientOptions {
            ack_window: 4,
            compression: ws::Compression::Off,
            ..ClientOptions::default()
        };
        let script = async {
            let (mut server, request_line) = Raw::server(far).await;
            assert_eq!(request_line, "GET /ws?frameParts=1&ackWindow=4 HTTP/1.1");
            // Recorded request ids to the ones this client chose.
            let mut ids: HashMap<String, String> = HashMap::new();
            for (index, step) in steps.iter().enumerate() {
                let renumbered = ids.iter().fold(step.text.clone(), |text, (from, to)| {
                    ["\"requestId\":", "\"id\":"]
                        .into_iter()
                        .fold(text, |text, key| {
                            text.replace(&format!("{key}{from},"), &format!("{key}@{to},"))
                                .replace(&format!("{key}{from}}}"), &format!("{key}@{to}}}"))
                        })
                });
                let renumbered = renumbered.replace("\"requestId\":@", "\"requestId\":");
                let renumbered = renumbered.replace("\"id\":@", "\"id\":");
                if !step.from_client {
                    server.send(&renumbered).await;
                    continue;
                }
                let got = server.text().await;
                let mut expected = renumbered;
                let sent: Value = serde_json::from_str(&got).expect("json");
                if sent["_tag"] == "Request" {
                    let recorded: Value = serde_json::from_str(&step.text).expect("json");
                    let (from, to) = (recorded["id"].to_string(), sent["id"].to_string());
                    expected =
                        step.text
                            .replacen(&format!("\"id\":{from},"), &format!("\"id\":{to},"), 1);
                    ids.insert(from, to);
                }
                assert!(
                    got == expected,
                    "{name}, frame {index}:\n got {got:.300}\nwant {expected:.300}"
                );
            }
            server
        };
        let client = async {
            let client = Client::connect_over(near, "ws://test/ws", options)
                .await
                .expect("connect");
            let result = act(&client, name, &requests).await;
            (client, result)
        };
        let (_server, (_client, result)) = tokio::join!(script, client);
        assert_eq!(result, observed, "{name}");
    }
}

#[test]
fn frames_split_where_the_typescript_server_splits_them() {
    let cases = common::fixture("frame-parts.json");
    for (index, case) in cases.as_array().expect("cases").iter().enumerate() {
        let frame: String = case["segments"]
            .as_array()
            .expect("segments")
            .iter()
            .map(|segment| {
                segment[0]
                    .as_str()
                    .expect("text")
                    .repeat(segment[1].as_u64().expect("count") as usize)
            })
            .collect();
        let parts: Vec<_> = vanish_rpc::split_frame(&frame).collect();
        let sizes: Vec<u64> = parts.iter().map(|part| part.len() as u64).collect();
        let expected: Vec<u64> = case["parts"]
            .as_array()
            .expect("parts")
            .iter()
            .map(|part| part["bytes"].as_u64().expect("bytes"))
            .collect();
        assert_eq!(sizes, expected, "case {index}");
        let joined: String = parts
            .iter()
            .enumerate()
            .map(|(at, part)| {
                if at + 1 == parts.len() {
                    part.as_ref()
                } else {
                    part.strip_prefix('\u{1e}').expect("part marker")
                }
            })
            .collect();
        assert_eq!(joined, frame, "case {index}");
    }
}

#[test]
fn compression_is_negotiated_like_the_ws_package_does() {
    let fixture = common::fixture("deflate.json");
    for answer in fixture["answers"].as_array().expect("answers") {
        let offer = answer["offer"].as_str().expect("offer");
        let upgrade = ws::Upgrade::accept(
            "dGhlIHNhbXBsZSBub25jZQ==",
            Some(offer),
            ws::Compression::Deflate,
        );
        if answer["status"] != 101 {
            assert!(upgrade.is_err(), "{offer}");
            continue;
        }
        let headers = upgrade.expect(offer).headers;
        let header = |name: &str| {
            headers
                .iter()
                .find_map(|(key, value)| (*key == name).then_some(value.as_str()))
        };
        assert_eq!(header("sec-websocket-accept"), answer["accept"].as_str());
        assert_eq!(
            header("sec-websocket-extensions"),
            answer["extensions"].as_str(),
            "{offer}"
        );
    }
}
