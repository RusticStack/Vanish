//! The Unix socket a server reached over SSH listens on.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::{Reply, TestApp};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::UnixStream;
use vanish_http::{APP_HEADER, Limits, ListenError, Server};

fn bind(path: &Path) -> Result<Server, ListenError> {
    Server::bind_socket(Arc::new(TestApp), path, Limits::default())
}

fn folder() -> (tempfile::TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("server.sock");
    (folder, path)
}

async fn send(path: &Path, request: &str) -> Reply {
    let mut stream = UnixStream::connect(path).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = vec![0; 1024];
    let mut length = 0;
    // An upgraded socket stays open, so stop at the head of a 101.
    loop {
        let read = stream.read(&mut answer[length..]).await.unwrap();
        length += read;
        let text = &answer[..length];
        if read == 0 || text.starts_with(b"HTTP/1.1 101") && text.ends_with(b"\r\n\r\n") {
            return Reply::parse(text);
        }
    }
}

/// The descriptor, asked with `Host` and these header lines.
async fn get(path: &Path, host: &str, headers: &str) -> Reply {
    let request = format!(
        "GET /.well-known/vanish/environment HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n{headers}\r\n"
    );
    send(path, &request).await
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_socket_listens_and_every_request_is_checked_as_on_this_pc() {
    let (_folder, path) = folder();
    let server = bind(&path).unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    assert_eq!(server.port(), 0);
    assert!(server.listening().borrow().is_empty());

    let app = format!("{APP_HEADER}: test\r\n");
    // Through an SSH forward the `Host` names the client's end of it.
    for host in ["127.0.0.1:50123", "localhost"] {
        assert_eq!(get(&path, host, &app).await.status, 200, "{host}");
    }
    for (host, headers, code) in [
        ("rebound.example", app.clone(), "host_refused"),
        (
            "127.0.0.1:1",
            format!("{app}Origin: http://evil.example\r\n"),
            "origin_refused",
        ),
        #[cfg(not(feature = "ts-client"))]
        ("127.0.0.1:1", String::new(), "app_header_missing"),
    ] {
        let reply = get(&path, host, &headers).await;
        assert_eq!(reply.status, 403);
        assert_eq!(reply.json()["code"], code);
    }
    let upgrade = format!(
        "GET /ws?orchestrationProtocol=2 HTTP/1.1\r\nHost: 127.0.0.1:1\r\nUpgrade: websocket\r\n\
         Connection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n{app}\r\n"
    );
    assert_eq!(send(&path, &upgrade).await.status, 101);
    server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_file_is_removed_at_the_end_and_only_a_stale_one_is_replaced() {
    let (folder, path) = folder();
    let server = bind(&path).unwrap();
    assert!(matches!(bind(&path), Err(ListenError::SocketInUse { .. })));
    server.shutdown().await;
    assert!(!path.exists());
    drop(bind(&path).unwrap());
    assert!(!path.exists());

    // Left behind by a server that was killed: nobody listens.
    drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
    assert!(path.exists());
    let server = bind(&path).unwrap();
    assert_eq!(
        get(&path, "localhost", "x-vanish-app: t\r\n").await.status,
        200
    );
    server.shutdown().await;

    // Somebody else's socket, still served, without our lock.
    let other = std::os::unix::net::UnixListener::bind(&path).unwrap();
    assert!(matches!(bind(&path), Err(ListenError::SocketInUse { .. })));
    assert!(path.exists());
    drop(other);

    let file = folder.path().join("notes");
    std::fs::write(&file, "keep me").unwrap();
    assert!(matches!(bind(&file), Err(ListenError::Socket { .. })));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "keep me");

    let long = folder.path().join("x".repeat(108));
    let error = bind(&long).err().unwrap().to_string();
    assert!(error.contains("107 bytes"), "{error}");
}

/// Needs root, which can act as another account.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs root and python3"]
async fn another_account_cannot_connect() {
    let (folder, path) = folder();
    // The folder is left open, so that the socket's own mode is what keeps the other account out.
    std::fs::set_permissions(folder.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    let server = bind(&path).unwrap();
    let connect = "import socket,sys; socket.socket(socket.AF_UNIX).connect(sys.argv[1])";
    let run = |uid: Option<u32>| {
        let mut command = std::process::Command::new("python3");
        command.args(["-c", connect]).arg(&path);
        if let Some(uid) = uid {
            command.uid(uid).gid(uid);
        }
        command.output().unwrap()
    };
    let own = run(None);
    assert!(own.status.success(), "{own:?}");
    let other = run(Some(65_534));
    assert!(!other.status.success());
    let error = String::from_utf8_lossy(&other.stderr).into_owned();
    assert!(error.contains("PermissionError"), "{error}");
    server.shutdown().await;
}
