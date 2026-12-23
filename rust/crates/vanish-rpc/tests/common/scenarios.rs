//! The client scenarios of `tests/peer/peer.mjs`, run with this crate's client, and the checks
//! both clients' results must pass.

use std::collections::BTreeMap;
use std::time::Duration;

use serde_json::{Value, json};
use vanish_rpc::{Acks, CallError, Cause, Client, ClientOptions, Json, Subscription};

pub const SLOW: u64 = 500;
pub const TERMINAL: u64 = 60;
const TERMINAL_SIZE: u64 = 30_000;
const LARGE: usize = 60_000;
const STALL: Duration = Duration::from_millis(300);

pub async fn connect(url: &str) -> Client {
    let options = ClientOptions {
        ack_window: 4,
        ..ClientOptions::default()
    };
    Client::connect(url, options).await.expect("connect")
}

pub fn value(json: &Json) -> Value {
    serde_json::from_str(json.get()).expect("json")
}

/// A result in the shape the TypeScript client prints.
pub fn describe(result: Result<Value, CallError>) -> Value {
    match result {
        Ok(value) => json!({ "ok": true, "value": value }),
        Err(CallError::Failed(causes)) => {
            let causes: Vec<Value> = causes
                .iter()
                .map(|cause| match cause {
                    Cause::Fail { error } => json!({ "tag": "Fail", "error": value(error) }),
                    Cause::Die { defect } => json!({ "tag": "Die", "defect": value(defect) }),
                    Cause::Interrupt { .. } => json!({ "tag": "Interrupt" }),
                })
                .collect();
            json!({ "ok": false, "causes": causes })
        }
        Err(CallError::Disconnected(_)) => json!({ "ok": false, "causes": [{ "tag": "Client" }] }),
        Err(other) => json!({ "ok": false, "error": other.to_string() }),
    }
}

async fn call(client: &Client, tag: &str, payload: Value) -> Value {
    let result = client.call(tag, &payload).await;
    describe(result.map(|json| value(&json)))
}

async fn ok(client: &Client, tag: &str, payload: Value) -> Value {
    value(&client.call(tag, &payload).await.expect(tag))
}

pub async fn subscribe(client: &Client, tag: &str, payload: impl serde::Serialize) -> Subscription {
    let acks = if tag == "terminal.attach" {
        Acks::Each
    } else {
        Acks::Batched
    };
    client
        .subscribe(tag, &payload, acks)
        .await
        .expect("subscribe")
}

/// Every value of a stream and how it ended.
pub async fn collect(mut stream: Subscription) -> Value {
    let mut values = Vec::new();
    loop {
        match stream.next().await {
            Some(Ok(item)) => values.push(value(&item)),
            Some(Err(error)) => {
                return json!({ "values": values, "exit": describe(Err(error)) });
            }
            None => {
                return json!({ "values": values, "exit": { "ok": true, "value": null } });
            }
        }
    }
}

async fn stat(client: &Client, name: &str) -> u64 {
    ok(client, "stats", Value::Null).await[name]
        .as_u64()
        .expect("counter")
}

async fn wait_for_interrupts(client: &Client, more_than: u64) -> u64 {
    for _ in 0..200 {
        let now = stat(client, "interrupted").await;
        if now > more_than {
            return now;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    more_than
}

/// Consumes a stream, stalling after the first value, and returns how far the source got while
/// stalled, the number of values and the bytes of their `data`.
async fn stall(client: &Client, tag: &str, payload: Value) -> (u64, u64, u64) {
    let before = stat(client, "produced").await;
    let mut stream = subscribe(client, tag, payload).await;
    let (mut stalled, mut seen, mut bytes) = (0, 0, 0);
    while let Some(item) = stream.next().await {
        let item = value(&item.expect("item"));
        seen += 1;
        bytes += item["data"].as_str().map_or(0, str::len) as u64;
        if seen == 1 {
            tokio::time::sleep(STALL).await;
            stalled = stat(client, "produced").await - before;
        }
    }
    (stalled, seen, bytes)
}

pub async fn run(url: &str) -> BTreeMap<String, Value> {
    let mut results = BTreeMap::new();
    let mut put = |name: &str, value: Value| {
        results.insert(name.to_owned(), value);
    };
    let client = connect(url).await;
    let text = "h\u{e9} \u{20ac} \u{1f600} \" \\ \n \u{1e}";
    put(
        "echo",
        call(
            &client,
            "echo",
            json!({ "text": text, "list": [1, -2.5, true, null], "o": {} }),
        )
        .await,
    );
    put("nothing", call(&client, "echo", Value::Null).await);
    put(
        "fail",
        call(&client, "fail", json!({ "reason": "nope", "code": 7 })).await,
    );
    put(
        "die",
        call(&client, "die", json!({ "message": "kaput" })).await,
    );
    put("unknown", call(&client, "missing", Value::Null).await);
    for (name, payload) in [
        ("stream", json!({ "n": 10, "batch": 1 })),
        ("batched", json!({ "n": 10, "batch": 3 })),
        ("empty", json!({ "n": 0 })),
        ("streamFail", json!({ "n": 10, "failAfter": 3 })),
        ("streamDie", json!({ "n": 10, "dieAfter": 2 })),
    ] {
        put(
            name,
            collect(subscribe(&client, "count", payload).await).await,
        );
    }

    let (stalled, seen, _) = stall(&client, "count", json!({ "n": SLOW })).await;
    put("slow", json!({ "stalledAt": stalled, "seen": seen }));

    let before = stat(&client, "interrupted").await;
    let mut forever = subscribe(&client, "forever", Value::Null).await;
    let first = value(&forever.next().await.expect("open").expect("value"));
    drop(forever);
    let after = wait_for_interrupts(&client, before).await;
    let sleep = json!({ "ms": 60000 });
    let timed_out = tokio::time::timeout(Duration::from_millis(100), client.call("sleep", &sleep))
        .await
        .is_err();
    let slept = wait_for_interrupts(&client, after).await;
    put(
        "interrupt",
        json!({
            "first": [first],
            "streamInterrupted": after - before,
            "unaryInterrupted": slept - after,
            "timedOut": timed_out,
            "alive": ok(&client, "echo", json!("alive")).await,
        }),
    );

    let payload = json!({ "n": TERMINAL, "size": TERMINAL_SIZE });
    let (stalled, seen, bytes) = stall(&client, "terminal.attach", payload).await;
    put(
        "terminal",
        json!({ "stalledAt": stalled, "seen": seen, "bytes": bytes }),
    );
    let thread = subscribe(
        &client,
        "orchestration.subscribeThread",
        json!({ "n": 20, "size": 3 }),
    )
    .await;
    put("thread", collect(thread).await);

    let text = "a\u{e9}\u{20ac}\u{1f600}".repeat(LARGE);
    let back = ok(&client, "echo", json!({ "text": text })).await;
    let back = back["text"].as_str().expect("text");
    let streamed = collect(subscribe(&client, "count", json!({ "n": 3, "size": LARGE * 8 })).await)
        .await["values"]
        .as_array()
        .expect("values")
        .iter()
        .map(|item| item["pad"].as_str().map_or(0, str::len))
        .collect::<Vec<_>>();
    put(
        "large",
        json!({
            "length": back.encode_utf16().count(),
            "equal": back == text,
            "streamed": streamed,
        }),
    );

    let calls: Vec<_> = (0..40)
        .map(|index| {
            let client = client.clone();
            tokio::spawn(async move { ok(&client, "echo", json!({ "index": index })).await })
        })
        .collect();
    let mut ordered = true;
    for (index, task) in calls.into_iter().enumerate() {
        ordered &= task.await.expect("call")["index"] == index;
    }
    put("concurrent", json!({ "count": 40, "ordered": ordered }));

    // The server cuts the connection; what was pending fails and a new connection works.
    let pending = {
        let client = client.clone();
        tokio::spawn(async move { call(&client, "sleep", json!({ "ms": 60000 })).await })
    };
    ok(&client, "echo", json!(1)).await;
    let _ = client.call("drop", &Value::Null).await;
    let dropped = pending.await.expect("pending");
    client.closed().await;
    let after_close = call(&client, "echo", json!(1)).await;
    assert_eq!(after_close["causes"][0]["tag"], "Client");
    let again = ok(&connect(url).await, "echo", json!("back")).await;
    put("drop", json!({ "dropped": dropped, "again": again }));
    results
}

fn items(count: u64, size: usize) -> Value {
    (0..count)
        .map(|i| json!({ "i": i, "pad": "x".repeat(size) }))
        .collect()
}

/// Asserts what every client must observe from every server.
pub fn check(results: &BTreeMap<String, Value>) {
    let done = json!({ "ok": true, "value": null });
    let echoed = json!({
        "text": "h\u{e9} \u{20ac} \u{1f600} \" \\ \n \u{1e}",
        "list": [1, -2.5, true, null],
        "o": {},
    });
    let expected = [
        ("echo", json!({ "ok": true, "value": echoed })),
        ("nothing", done.clone()),
        (
            "fail",
            json!({ "ok": false, "causes": [{ "tag": "Fail", "error": { "reason": "nope", "code": 7 } }] }),
        ),
        (
            "die",
            json!({ "ok": false, "causes": [{ "tag": "Die", "defect": { "name": "Error", "message": "kaput" } }] }),
        ),
        (
            "unknown",
            json!({ "ok": false, "causes": [{ "tag": "Die", "defect": "Unknown request tag: missing" }] }),
        ),
        ("stream", json!({ "values": items(10, 0), "exit": done })),
        ("batched", json!({ "values": items(10, 0), "exit": done })),
        ("empty", json!({ "values": [], "exit": done })),
        (
            "streamFail",
            json!({ "values": items(3, 0), "exit": { "ok": false, "causes": [{ "tag": "Fail", "error": { "reason": "stopped", "after": 3 } }] } }),
        ),
        (
            "streamDie",
            json!({ "values": items(2, 0), "exit": { "ok": false, "causes": [{ "tag": "Die", "defect": "boom" }] } }),
        ),
        (
            "interrupt",
            json!({ "first": ["started"], "streamInterrupted": 1, "unaryInterrupted": 1, "timedOut": true, "alive": "alive" }),
        ),
        ("thread", json!({ "values": items(20, 3), "exit": done })),
        (
            "large",
            json!({ "length": 5 * LARGE, "equal": true, "streamed": [8 * LARGE, 8 * LARGE, 8 * LARGE] }),
        ),
        ("concurrent", json!({ "count": 40, "ordered": true })),
    ];
    for (name, expected) in expected {
        assert_eq!(results[name], expected, "{name}");
    }

    // Back-pressure: the source waits for the consumer instead of running to the end.
    let slow = &results["slow"];
    assert_eq!(slow["seen"], SLOW);
    assert!(
        slow["stalledAt"]
            .as_u64()
            .is_some_and(|n| (1..=40).contains(&n)),
        "{slow}"
    );
    let terminal = &results["terminal"];
    assert_eq!(terminal["seen"], TERMINAL);
    assert_eq!(terminal["bytes"], TERMINAL * TERMINAL_SIZE);
    assert!(
        terminal["stalledAt"]
            .as_u64()
            .is_some_and(|n| (1..=40).contains(&n)),
        "{terminal}"
    );

    let dropped = &results["drop"];
    assert_eq!(
        dropped["dropped"]["causes"][0]["tag"], "Client",
        "{dropped}"
    );
    assert_eq!(dropped["again"], "back");
}
