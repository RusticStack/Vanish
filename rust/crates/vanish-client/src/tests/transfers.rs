//! Files of a server over plain HTTP.

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use vanish_contracts::AssetResource;

use super::*;
use crate::composer::{FileKind, Prepared, upload};
use crate::{CommandError, FeedEvent, Piece, SaveStep};

const REPORT: &[u8] = b"line one\nline two\n";

pub(super) fn answer(tag: &str) -> Option<Exit> {
    match tag {
        "assets.createUrl" => Some(Exit::success(&json!({
            "relativeUrl": "/api/assets/signed/report.txt", "expiresAt": 1_800_000_000_000_u64,
        }))),
        "attachments.createUploadUrl" => Some(Exit::success(&json!({
            "attachmentId": "file-2", "relativeUrl": "/api/attachments/upload/signed",
            "expiresAt": 1_800_000_000_000_u64,
        }))),
        _ => None,
    }
}

pub(super) async fn is_plain(stream: &TcpStream) -> bool {
    let mut start = [0; 28];
    while stream
        .peek(&mut start)
        .await
        .is_ok_and(|size| size < start.len())
    {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    let start = String::from_utf8_lossy(&start);
    [
        "GET /api/assets/",
        "GET /api/update/",
        "GET /api/preview-stream/down",
        "GET /api/device-stream/scree",
        "POST /api/",
    ]
    .iter()
    .any(|plain| start.starts_with(plain))
}

pub(super) async fn serve(mut stream: TcpStream) {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(stream.read_u8().await.unwrap());
    }
    let head = String::from_utf8(head).unwrap();
    assert!(head.contains("x-vanish-app: "), "every client names itself");
    if head.contains(" /api/preview-stream/") {
        return preview::serve_files(stream, &head).await;
    }
    if head.contains(" /api/device-stream/") {
        return device::serve_still(stream, &head).await;
    }
    if head.starts_with("POST ") {
        let mut body = vec![0; REPORT.len()];
        stream.read_exact(&mut body).await.unwrap();
        assert_eq!(body, REPORT);
        let reply = b"HTTP/1.1 204 No Content\r\n\r\n";
        return stream.write_all(reply).await.unwrap();
    }
    if head.starts_with("GET /api/update/none") {
        let reply = b"HTTP/1.1 404 Not Found\r\ncontent-length: 7\r\n\r\nNo file";
        return stream.write_all(reply).await.unwrap();
    }
    if head.contains("range: bytes=5-") {
        let left = &REPORT[5..];
        let head = format!(
            "HTTP/1.1 206 Partial Content\r\ncontent-length: {}\r\n\r\n",
            left.len()
        );
        return stream
            .write_all(&[head.as_bytes(), left].concat())
            .await
            .unwrap();
    }
    let head = format!(
        "HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n",
        REPORT.len()
    );
    let reply = [head.as_bytes(), REPORT].concat();
    stream.write_all(&reply).await.unwrap();
}

fn resource() -> AssetResource {
    vanish_contracts::json::from_str(
        r#"{"_tag":"attachment","threadId":"thread-1","attachmentId":"file-1"}"#,
    )
    .unwrap()
}

#[test]
fn a_file_comes_down_whole_or_not_at_all() {
    let fake = Arc::new(Fake::small());
    let host = host(&fake);
    let client = Client::start(Options::default()).unwrap();
    client.add_server(target(host.address));
    until("the connection", || {
        phase(&client) == Some(Phase::Connected)
    });
    let save = |to: &std::path::Path| {
        let mut feed = client.save_asset(server_key(), resource(), to.to_owned());
        let mut last = None;
        until("the end of the transfer", || {
            while let Some(event) = feed.try_next() {
                last = Some(event);
            }
            feed.is_over()
        });
        last
    };
    let address = client
        .asset_address(server_key(), resource())
        .wait()
        .unwrap();
    assert_eq!(
        address.url,
        format!("http://{}/api/assets/signed/report.txt", host.address)
    );

    let folder = tempfile::tempdir().unwrap();
    let to = folder.path().join("report.txt");
    std::fs::write(&to, "older").unwrap();
    assert_eq!(save(&to), Some(FeedEvent::Value(SaveStep::Saved)));
    assert_eq!(std::fs::read(&to).unwrap(), REPORT);
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);

    let nowhere = folder.path().join("missing").join("report.txt");
    assert!(matches!(save(&nowhere), Some(FeedEvent::Failed(_))));
}

#[test]
fn a_file_is_read_from_where_it_was_left() {
    let fake = Arc::new(Fake::small());
    let host = host(&fake);
    let client = Client::start(Options::default()).unwrap();
    client.add_server(target(host.address));
    let read = |path: &str, from| {
        let mut feed = client.read_path(server_key(), path.to_owned(), from);
        let mut events = Vec::new();
        until("the end of the file", || {
            while let Some(event) = feed.try_next() {
                events.push(event);
            }
            feed.is_over()
        });
        events
    };
    let total = Some(REPORT.len() as u64);
    for from in [0, 5] {
        let mut next = from;
        for event in read("/api/update/v1/file", from) {
            let FeedEvent::Value(Piece {
                at,
                bytes,
                total: said,
            }) = event
            else {
                panic!("{event:?}");
            };
            assert_eq!((at, said), (next, total));
            let start = usize::try_from(at).unwrap();
            assert_eq!(bytes, REPORT[start..start + bytes.len()]);
            next += bytes.len() as u64;
        }
        assert_eq!(Some(next), total);
    }
    let refused = CommandError::Refused {
        tag: None,
        message: "No file".to_owned(),
    };
    assert_eq!(
        read("/api/update/none/file", 0),
        [FeedEvent::Failed(refused)]
    );
}

#[test]
fn an_attached_file_goes_up() {
    let fake = Arc::new(Fake::small());
    let host = host(&fake);
    let client = Client::start(Options::default()).unwrap();
    client.add_server(target(host.address));
    until("the connection", || {
        phase(&client) == Some(Phase::Connected)
    });
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("report.txt");
    std::fs::write(&path, REPORT).unwrap();
    let prepared = Prepared {
        id: "local".to_owned(),
        name: "report.txt".to_owned(),
        kind: FileKind::File,
        mime: "text/plain".to_owned(),
        path,
        owned: false,
        size: REPORT.len() as u64,
        digest: None,
        window: None,
    };
    let going = upload(&client, server_key(), prepared);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let stored = runtime
        .block_on(async { tokio::time::timeout(Duration::from_secs(30), going.reply).await })
        .unwrap()
        .unwrap();
    let vanish_contracts::ChatAttachment::File(stored) = stored else {
        panic!("{stored:?}");
    };
    assert_eq!(&*stored.id, "file-2");
}
