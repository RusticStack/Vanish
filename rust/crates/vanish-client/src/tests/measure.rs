//! Numbers, not checks. The fake server runs as a process of its own, so what is measured is the
//! client: `cargo test --release -p vanish-client -- --ignored measure --nocapture`.

use std::io::{BufRead as _, BufReader};
use std::process::{Command, Stdio};

use crate::ChatChanges;
use crate::chat::{ChatData, TurnItem, apply};
use crate::files::{
    document::{Document, Read},
    text,
};
use vanish_contracts::{
    OrchestrationV2ThreadProjection as Projection, OrchestrationV2ThreadStreamItem as Delta,
};

use super::*;

const SERVE: &str = "VANISH_MEASURE_SERVE";
const THREADS: usize = 1000;
const MESSAGES: usize = 2000;
const PER_SECOND: u64 = 200;
const STREAM_SECONDS: u64 = 20;

/// The recorded chat, grown to many messages.
fn long_projection() -> Value {
    let mut projection = fixture(include_str!("../../tests/fixtures/thread-projection.json"));
    let message = projection["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message["role"] == "assistant")
        .unwrap()
        .clone();
    let item = projection["turnItems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["type"] == "assistant_message")
        .unwrap()
        .clone();
    let thread = projection["thread"]["id"].clone();
    let text = "Some words of an answer, with `code` and a list:\n- one\n- two\n".repeat(6);
    let (mut messages, mut items, mut visible) = (Vec::new(), Vec::new(), Vec::new());
    for index in 0..MESSAGES {
        let mut message = message.clone();
        message["id"] = format!("message-{index}").into();
        message["text"] = text.clone().into();
        messages.push(message);
        let mut item = item.clone();
        item["id"] = format!("item-{index}").into();
        item["messageId"] = format!("message-{index}").into();
        item["ordinal"] = index.into();
        item["text"] = text.clone().into();
        visible.push(json!({
            "position": index, "visibility": "local", "sourceThreadId": thread,
            "sourceItemId": item["id"], "item": item,
        }));
        items.push(item);
    }
    // The last answer is still being written.
    for list in [&mut messages, &mut items] {
        list[MESSAGES - 1]["streaming"] = true.into();
    }
    items[MESSAGES - 1]["status"] = "running".into();
    visible[MESSAGES - 1]["item"] = items[MESSAGES - 1].clone();
    projection["messages"] = messages.into();
    projection["turnItems"] = items.into();
    projection["visibleTurnItems"] = visible.into();
    projection
}

fn p95(samples: &mut [Duration]) -> Duration {
    samples.sort_unstable();
    samples[(samples.len() * 95).div_ceil(100) - 1]
}

/// Replays the reducer with and without a reader retaining the last publication.
/// The clock of the input is virtual. Timings cover just the local work of a frame.
#[test]
#[ignore = "a measurement, run by hand"]
fn profile_publications() {
    let input: Projection = serde_json::from_value(long_projection()).unwrap();
    let last = MESSAGES - 1;
    let message = input.messages[last].id.as_str();
    let item = input.visible_turn_items[last].source_item_id.as_str();
    let mut offset = input.messages[last].text.encode_utf16().count();
    let chunk = "word ";
    let deltas: Vec<Delta> = (0..PER_SECOND * STREAM_SECONDS)
        .map(|index| {
            let delta = serde_json::from_value(json!({
                "kind": "text-delta", "sequence": 101 + index, "target": "message",
                "id": message, "mirrorItemId": item, "offset": offset,
                "chunk": chunk, "occurredAt": input.updated_at,
            }))
            .unwrap();
            offset += chunk.len();
            delta
        })
        .collect();
    // Rebuild from the complete answer independently of the incremental reducer.
    let mut expected = input.clone();
    expected.messages[last]
        .text
        .push_str(&chunk.repeat(deltas.len()));
    expected.messages[last].updated_at = input.updated_at;
    let TurnItem::AssistantMessage(answer) = &mut expected.turn_items[last] else {
        panic!("last item is an assistant answer")
    };
    answer.text.clone_from(&expected.messages[last].text);
    answer.updated_at = input.updated_at;
    expected.visible_turn_items[last].item = expected.turn_items[last].clone();

    let frame_ms = usize::try_from(Options::default().frame.as_millis()).unwrap();
    let rate = usize::try_from(PER_SECOND).unwrap();
    for streams in [1, 3] {
        for shared in [false, true] {
            let mut chats: Vec<_> = (0..streams)
                .map(|_| {
                    (
                        Arc::new(ChatData::from_projection(input.clone())),
                        apply::Lengths::default(),
                    )
                })
                .collect();
            let mut samples = Vec::new();
            let (mut entries, mut text_bytes, mut start) = (0, 0, 0);
            while start < deltas.len() {
                let end = ((samples.len() + 1) * frame_ms * rate)
                    .div_ceil(1000)
                    .min(deltas.len());
                let now = Instant::now();
                for (chat, lengths) in &mut chats {
                    let published = shared.then(|| Arc::clone(chat));
                    let mut changes = ChatChanges::default();
                    for delta in &deltas[start..end] {
                        apply::delta(
                            Arc::make_mut(chat),
                            delta,
                            lengths,
                            Default::default(),
                            &mut changes,
                        )
                        .unwrap();
                    }
                    if let Some(old) = published {
                        if !Arc::ptr_eq(&old.messages, &chat.messages) {
                            entries += old.messages.len();
                        }
                        if !Arc::ptr_eq(&old.turn_items, &chat.turn_items) {
                            entries += old.turn_items.len();
                        }
                        if !Arc::ptr_eq(&old.messages[message], &chat.messages[message]) {
                            text_bytes += old.messages[message].text.len();
                        }
                        if !Arc::ptr_eq(&old.turn_items[item], &chat.turn_items[item])
                            && let TurnItem::AssistantMessage(answer) = &*old.turn_items[item]
                        {
                            text_bytes += answer.text.len();
                        }
                    }
                }
                samples.push(now.elapsed());
                start = end;
            }
            for (chat, _) in chats {
                assert!(
                    chat.to_projection() == expected,
                    "replay differed from the full projection"
                );
            }
            let publications = streams * samples.len();
            println!(
                "{streams} chats x {rate} deltas/s, held={shared}, {publications} publications: \
                {} index entries and {} text bytes copied per publication, total reducer {:?}, p95 frame {:?}",
                entries / publications,
                text_bytes / publications,
                samples.iter().sum::<Duration>(),
                p95(&mut samples)
            );
        }
    }

    for bytes in [1_024, 1_000_000] {
        let mut buffer = "0123456789abcde\n".repeat(bytes / 16);
        let mut document = Document::default();
        document.read(Read {
            text: buffer.clone(),
            ..Read::default()
        });
        let (mut full, mut edits, mut sent) = (Vec::new(), Vec::new(), 0);
        for i in 0..60 {
            let at = [0, buffer.len() / 2, buffer.len()][i % 3];
            buffer.insert(at, if i % 7 == 0 { '\n' } else { 'x' });
            let value = buffer.clone();
            sent += value.len();
            let now = Instant::now();
            let lines = text::count(&buffer);
            full.push(now.elapsed());
            let now = Instant::now();
            document.edit(value);
            edits.push(now.elapsed());
            assert_eq!(document.lines(), lines);
        }
        println!(
            "{bytes} byte file, {} keys, {sent} UTF-8 input bytes: p95 full count {:?}, p95 document edit {:?}",
            edits.len(),
            p95(&mut full),
            p95(&mut edits)
        );
    }
}

/// The server half: prints its address, then streams text into the last message when a chat is
/// open and a line arrives on stdin.
fn serve() {
    let fake = Arc::new(Fake::new(THREADS, long_projection()));
    let host = host(&fake);
    println!("address {}", host.address);
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).unwrap();
    let message = format!("message-{}", MESSAGES - 1);
    let mut offset = fake.projection["messages"][MESSAGES - 1]["text"]
        .as_str()
        .unwrap()
        .encode_utf16()
        .count();
    let chunk = "word ";
    let started = Instant::now();
    for index in 0..PER_SECOND * STREAM_SECONDS {
        let due = started + Duration::from_micros(index * 1_000_000 / PER_SECOND);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        let _ = fake.push.send(Push::Thread(json!({
            "kind": "text-delta", "sequence": 101 + index, "target": "message", "id": message,
            "mirrorItemId": format!("item-{}", MESSAGES - 1), "offset": offset, "chunk": chunk,
            "occurredAt": "2026-12-23T12:00:00.000Z",
        })));
        offset += chunk.len();
    }
    // Until the parent is done with us.
    line.clear();
    let _ = std::io::stdin().read_line(&mut line);
}

/// (working set MB, private MB, CPU seconds) of this process.
fn usage() -> (f64, f64, f64) {
    let id = std::process::id();
    let script = format!(
        "$p = Get-Process -Id {id}; \"$($p.WorkingSet64) $($p.PrivateMemorySize64) \
         $($p.TotalProcessorTime.TotalSeconds)\""
    );
    let output = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout).replace(',', ".");
    let numbers: Vec<f64> = text
        .split_whitespace()
        .filter_map(|n| n.parse().ok())
        .collect();
    (numbers[0] / 1e6, numbers[1] / 1e6, numbers[2])
}

#[test]
#[ignore = "a measurement, run by hand"]
fn measure() {
    if std::env::var_os(SERVE).is_some() {
        return serve();
    }
    let mut server = Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            "tests::measure::measure",
            "--nocapture",
        ])
        .env(SERVE, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut output = BufReader::new(server.stdout.take().unwrap()).lines();
    let address: SocketAddr = output
        .by_ref()
        .map(Result::unwrap)
        .find_map(|line| line.split("address ").nth(1).map(|a| a.parse().unwrap()))
        .unwrap();
    // The child's test harness writes there too, and dies if nobody reads.
    std::thread::spawn(move || output.for_each(drop));

    let before = usage();
    let client = Client::start(Options::default()).unwrap();
    let started = Instant::now();
    client.add_server(target(address));
    until("the list", || {
        client.server(&server_key()).is_some_and(|server| {
            server.chats.status == SyncStatus::Live && server.chats.threads.len() == THREADS
        })
    });
    println!(
        "connect to a usable list of {THREADS}: {:?}",
        started.elapsed()
    );
    let listed = usage();
    let thread = long_projection()["thread"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let chat = ChatKey::new(server_key(), thread);
    let started = Instant::now();
    client.open_chat(chat.clone());
    until("the chat", || {
        client.chat(&chat).is_some_and(|chat| {
            chat.status == SyncStatus::Live
                && chat.data.as_ref().is_some_and(|d| d.rows.len() == MESSAGES)
        })
    });
    println!(
        "open a chat of {MESSAGES} messages: {:?}",
        started.elapsed()
    );
    let opened = usage();
    println!(
        "private MB: start {:.1}, list {:.1}, chat open {:.1}; working set {:.1} / {:.1} / {:.1}",
        before.1, listed.1, opened.1, before.0, listed.0, opened.0
    );

    std::thread::sleep(Duration::from_secs(1));
    let idle = usage().2;
    std::thread::sleep(Duration::from_secs(5));
    println!("idle CPU over 5 s: {:.3} s", usage().2 - idle);

    use std::io::Write as _;
    let last: crate::Id = format!("message-{}", MESSAGES - 1).into();
    let start = client.chat(&chat).unwrap().data.as_ref().unwrap().messages[&last]
        .text
        .len();
    let wanted = start + 5 * usize::try_from(PER_SECOND * STREAM_SECONDS).unwrap();
    let cpu = usage().2;
    writeln!(server.stdin.as_mut().unwrap(), "go").unwrap();
    let started = Instant::now();
    let (mut notices, mut appended) = (0_usize, 0_usize);
    // The UI takes changes and reads the snapshot, as a screen would.
    loop {
        let changes = client.take_changes();
        if let Some(changes) = changes.chats.get(&chat) {
            notices += 1;
            appended += changes
                .appended
                .iter()
                .map(|a| a.range.len())
                .sum::<usize>();
        }
        let length = client.chat(&chat).unwrap().data.as_ref().unwrap().messages[&last]
            .text
            .len();
        if length >= wanted {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(STREAM_SECONDS * 3),
            "{} of {wanted} bytes, {notices} notices, {appended} appended, {:?}",
            length,
            client
                .chat(&chat)
                .map(|chat| (chat.status, chat.error.clone()))
        );
        std::thread::sleep(Duration::from_millis(16));
    }
    let elapsed = started.elapsed().as_secs_f64();
    let after = usage();
    println!(
        "streaming {PER_SECOND}/s: {elapsed:.1} s, CPU {:.2} s = {:.1} % of one core, {notices} \
         notices, {appended} bytes appended, private {:.1} MB",
        after.2 - cpu,
        (after.2 - cpu) / elapsed * 100.0,
        after.1
    );
    let _ = server.kill();
    let _ = server.wait();
}
