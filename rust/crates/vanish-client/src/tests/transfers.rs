//! Files up and down over plain HTTP.

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use vanish_contracts::AssetResource;

use super::*;
use crate::{CommandError, Feed, FeedEvent, SaveStep, Source, Upload, UploadStep};

const REPORT: &[u8] = b"line one\nline two\n";

/// What was posted, by the name in the address.
#[derive(Default)]
pub(super) struct Files(Mutex<Vec<(String, String, Vec<u8>)>>);

pub(super) fn answer(tag: &str, payload: &Value) -> Option<Exit> {
    Some(match tag {
        "attachments.createUploadUrl" => Exit::success(&json!({
            "attachmentId": "file-1", "expiresAt": 1_800_000_000_000_u64,
            "relativeUrl": format!("/api/attachments/upload/{}", payload["name"].as_str()?),
        })),
        "attachments.delete" => Exit::void(),
        "assets.createUrl" => Exit::success(&json!({
            "relativeUrl": "/api/assets/signed/report.txt", "expiresAt": 1_800_000_000_000_u64,
        })),
        _ => return None,
    })
}

pub(super) async fn is_plain(stream: &TcpStream) -> bool {
    let mut start = [0; 12];
    while stream
        .peek(&mut start)
        .await
        .is_ok_and(|size| size < start.len())
    {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    start.starts_with(b"POST") || start.starts_with(b"GET /api/ass")
}

pub(super) async fn serve(mut stream: TcpStream, files: &Files) {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(stream.read_u8().await.unwrap());
    }
    let head = String::from_utf8(head).unwrap();
    let header = |name: &str| {
        head.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(": "))
            .unwrap_or_default()
    };
    assert!(
        !header("x-vanish-app").is_empty(),
        "every client names itself"
    );
    let path = head.split(' ').nth(1).unwrap();
    let reply = if path == "/api/attachments/upload/huge.bin" {
        // Never reads: the sender is stuck until it gives up.
        std::future::pending::<Vec<u8>>().await
    } else if path == "/api/attachments/upload/refused.bin" {
        let reason = "This file is too large.";
        format!(
            "HTTP/1.1 413 Too Large\r\ncontent-length: {}\r\n\r\n{reason}",
            reason.len()
        )
        .into_bytes()
    } else if path.starts_with("/api/assets/") {
        let head = format!(
            "HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n",
            REPORT.len()
        );
        [head.as_bytes(), REPORT].concat()
    } else {
        let mut body = vec![0; header("content-length").parse().unwrap()];
        stream.read_exact(&mut body).await.unwrap();
        let kind = header("content-type").to_owned();
        files.0.lock().unwrap().push((path.to_owned(), kind, body));
        b"HTTP/1.1 204 No Content\r\n\r\n".to_vec()
    };
    stream.write_all(&reply).await.unwrap();
}

fn connected(fake: &Arc<Fake>) -> (Host, Client) {
    let host = host(fake);
    let client = Client::start(Options::default()).unwrap();
    client.add_server(target(host.address));
    until("the connection", || {
        phase(&client) == Some(Phase::Connected)
    });
    (host, client)
}

fn file(name: &str, source: Source) -> Upload {
    Upload {
        name: name.to_owned(),
        mime_type: "application/octet-stream".to_owned(),
        image: false,
        source,
    }
}

/// Everything the feed says until it is over.
fn all<T>(mut feed: Feed<T>) -> Vec<FeedEvent<T>> {
    let mut events = Vec::new();
    until("the end of the transfer", || {
        while let Some(event) = feed.try_next() {
            events.push(event);
        }
        feed.is_over()
    });
    events
}

#[test]
fn a_file_goes_up_with_its_progress_and_a_refusal_says_why() {
    let fake = Arc::new(Fake::small());
    let (_host, client) = connected(&fake);
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("data.bin");
    let bytes: Vec<u8> = (0..300_000_u32)
        .map(|index| index.to_le_bytes()[0])
        .collect();
    std::fs::write(&path, &bytes).unwrap();

    let events = all(client.upload(server_key(), file("data.bin", Source::Path(path))));
    let Some(FeedEvent::Value(UploadStep::Stored(stored))) = events.last() else {
        panic!("it is stored: {events:?}");
    };
    let stored = serde_json::to_value(stored).unwrap();
    assert_eq!(
        (&stored["id"], &stored["sizeBytes"]),
        (&json!("file-1"), &json!(300_000))
    );
    assert!(matches!(
        events[0],
        FeedEvent::Value(UploadStep::Sent { total: 300_000, .. })
    ));
    let files = std::mem::take(&mut *fake.files.0.lock().unwrap());
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].1, "application/octet-stream");
    assert!(files[0].2 == bytes, "the bytes arrive as they were");

    let refused = Source::Bytes(bytes::Bytes::from_static(b"x"));
    let events = all(client.upload(server_key(), file("refused.bin", refused)));
    let Some(FeedEvent::Failed(CommandError::Refused { message, .. })) = events.last() else {
        panic!("it is refused: {events:?}");
    };
    assert_eq!(message, "This file is too large.");
    until("the refused file to be given up", || deleted(&fake));
}

fn deleted(fake: &Fake) -> bool {
    let asked = fake.requests();
    asked.iter().any(|(tag, _)| tag == "attachments.delete")
}

#[test]
fn an_upload_nobody_waits_for_is_given_up() {
    let fake = Arc::new(Fake::small());
    let (_host, client) = connected(&fake);
    let huge = Source::Bytes(vec![0; 32 * 1024 * 1024].into());
    let mut feed = client.upload(server_key(), file("huge.bin", huge));
    until("the first bytes", || feed.try_next().is_some());
    assert!(!deleted(&fake));
    drop(feed);
    until("the server to hear of it", || deleted(&fake));
}

#[test]
fn a_file_comes_down_whole_or_not_at_all() {
    let fake = Arc::new(Fake::small());
    let (host, client) = connected(&fake);
    let resource: AssetResource = vanish_contracts::json::from_str(
        r#"{"_tag":"attachment","threadId":"thread-1","attachmentId":"file-1"}"#,
    )
    .unwrap();
    let address = client
        .asset_address(server_key(), resource.clone())
        .wait()
        .unwrap();
    assert_eq!(
        address.url,
        format!("http://{}/api/assets/signed/report.txt", host.address)
    );

    let folder = tempfile::tempdir().unwrap();
    let to = folder.path().join("report.txt");
    std::fs::write(&to, "older").unwrap();
    let events = all(client.save_asset(server_key(), resource.clone(), to.clone()));
    assert_eq!(events.last(), Some(&FeedEvent::Value(SaveStep::Saved)));
    assert_eq!(std::fs::read(&to).unwrap(), REPORT);
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);

    let nowhere = folder.path().join("missing").join("report.txt");
    let events = all(client.save_asset(server_key(), resource, nowhere));
    assert!(matches!(events.last(), Some(FeedEvent::Failed(_))));
}
