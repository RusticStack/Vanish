//! A move can commit just as the connection to the destination breaks.

use std::path::PathBuf;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::Duration;

use bytes::Bytes;
use http::{Request, Response, StatusCode, header};
use http_body_util::{BodyExt as _, Full};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use vanish_client::contracts::{OrchestrationV2ThreadHandoff as Handoff, methods as m};
use vanish_db::rusqlite::Connection;

use super::{World, git, scheduled::Watch};

#[derive(Clone)]
enum Interruption {
    LoseReplies {
        landed: SyncSender<Value>,
        withdrew: SyncSender<()>,
    },
    EditAfterUpload(PathBuf),
    ChangePrimaryAfterUpload(PathBuf),
}

/// Forward to the actual recipient, intervening only at the selected boundary.
async fn through(
    mut request: Request<Incoming>,
    port: u16,
    interruption: Interruption,
) -> Result<Response<Full<Bytes>>, Box<dyn std::error::Error + Send + Sync>> {
    let path = request.uri().path().to_owned();
    let upload = request.method() == http::Method::PUT;
    if path.ends_with("/status") && matches!(interruption, Interruption::LoseReplies { .. }) {
        // The last observation before the commit, so the sender asks to cancel.
        request.into_body().collect().await?;
        return Ok(Response::new(Full::new(Bytes::from_static(
            br#"{"state":"landing"}"#,
        ))));
    }
    let socket = TcpStream::connect(("127.0.0.1", port)).await?;
    let (mut client, connection) =
        hyper::client::conn::http1::handshake(TokioIo::new(socket)).await?;
    tokio::spawn(connection);
    request
        .headers_mut()
        .insert(header::HOST, format!("127.0.0.1:{port}").parse()?);
    let answer = client.send_request(request).await?;
    let code = answer.status();
    let bytes = answer.into_body().collect().await?.to_bytes();
    if upload && code.is_success() {
        match &interruption {
            Interruption::EditAfterUpload(file) => std::fs::write(file, "alt\n")?,
            Interruption::ChangePrimaryAfterUpload(project) => {
                let project = project.clone();
                tokio::task::spawn_blocking(move || {
                    git(&project, &["config", "vanish.primaryRemote", "other"]);
                })
                .await?;
            }
            Interruption::LoseReplies { .. } => {}
        }
    }
    if let Interruption::LoseReplies { landed, withdrew } = interruption
        && (path.ends_with("/land") || path.ends_with("/withdraw"))
    {
        let body: Value = serde_json::from_slice(&bytes)?;
        if body["state"] == "landed" {
            if path.ends_with("/withdraw") {
                let _ = withdrew.try_send(());
                return Err("lost the reply to cancellation".into());
            }
            let _ = landed.try_send(body["threadId"].clone());
            return Ok(Response::builder()
                .status(StatusCode::SERVICE_UNAVAILABLE)
                .body(Full::default())?);
        }
    }
    Ok(Response::builder().status(code).body(Full::new(bytes))?)
}

fn relay(world: &mut World, interruption: Interruption) -> tokio::runtime::Runtime {
    world.here.kill();
    let port = world.there.program.as_ref().unwrap().port;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let listener = runtime
        .block_on(TcpListener::bind(("127.0.0.1", 0)))
        .unwrap();
    let via = listener.local_addr().unwrap().port();
    runtime.spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let interruption = interruption.clone();
            let handle = service_fn(move |request| through(request, port, interruption.clone()));
            tokio::spawn(async move {
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(socket), handle)
                    .await;
            });
        }
    });
    let list = json!([{ "name": "other", "host": "127.0.0.1", "port": via }]);
    std::fs::write(world.here.folders.path("others.json"), list.to_string()).unwrap();
    world.here.start("Desk");
    runtime
}

#[test]
fn an_edit_between_upload_and_landing_keeps_the_chat_here() {
    let mut world = World::new();
    let file = world.here.folders.path("project").join("new.txt");
    let _runtime = relay(&mut world, Interruption::EditAfterUpload(file.clone()));
    let watch = Watch::new(&world.here);
    let peer = world.here.peer();
    let options = peer
        .call::<m::ThreadHandoffOptions>(json!({"threadId": "thread-one"}))
        .unwrap();
    let preview = &options["preview"];
    assert_eq!(preview["untracked"], json!(["new.txt"]));
    assert!(preview["estimatedBytes"].as_u64().unwrap() >= 12);
    let start = peer
        .call::<m::ThreadHandoffStart>(json!({
            "threadId": "thread-one", "environmentId": world.id,
            "target": options["options"][0]["targets"][0],
            "previewRevision": preview["revision"], "continuationPrompt": "Finish the notes."
        }))
        .unwrap();
    assert_eq!(start["continuationPrompt"], "Finish the notes.");
    let shell = watch.until("thread-one", |row| {
        matches!(row.handoff, Some(Handoff::Failed(_) | Handoff::Departed(_)))
    });
    let Some(Handoff::Failed(failure)) = &shell.handoff else {
        panic!("Moved a checkout that changed after upload");
    };
    assert!(
        failure.last_error.contains("checkout changed"),
        "{failure:?}"
    );
    assert_eq!(std::fs::read_to_string(file).unwrap(), "alt\n");
    let other = world.there.peer();
    assert!(
        other
            .client
            .server(&other.key)
            .unwrap()
            .chats
            .threads
            .is_empty()
    );
}

#[test]
fn a_new_source_primary_after_upload_keeps_the_chat_here() {
    let mut world = World::new();
    let project = world.here.folders.path("project");
    git(
        &project,
        &[
            "remote",
            "add",
            "other",
            "https://example.com/acme/other.git",
        ],
    );
    git(&project, &["config", "vanish.primaryRemote", "origin"]);
    let _runtime = relay(
        &mut world,
        Interruption::ChangePrimaryAfterUpload(project.clone()),
    );
    let watch = Watch::new(&world.here);
    world.here.start_move(&world.id);
    let shell = watch.until("thread-one", |row| {
        matches!(row.handoff, Some(Handoff::Failed(_) | Handoff::Departed(_)))
    });
    let Some(Handoff::Failed(failure)) = &shell.handoff else {
        panic!("Moved a chat after the source changed its primary repository");
    };
    assert!(
        failure.last_error.contains("source repository"),
        "{failure:?}"
    );
    assert_eq!(git(&project, &["config", "vanish.primaryRemote"]), "other");
    let other = world.there.peer();
    assert!(
        other
            .client
            .server(&other.key)
            .unwrap()
            .chats
            .threads
            .is_empty()
    );
}

#[test]
fn losing_the_landing_and_cancellation_replies_keeps_the_source_read_only() {
    let mut world = World::new();
    let (land, landed) = sync_channel(1);
    let (withdraw, withdrew) = sync_channel(1);
    let runtime = relay(
        &mut world,
        Interruption::LoseReplies {
            landed: land,
            withdrew: withdraw,
        },
    );
    let start = world.here.start_move(&world.id);
    let moved = landed.recv_timeout(Duration::from_secs(90)).unwrap();
    let cancel = json!({ "threadId": "thread-one", "handoffId": start["handoffId"] });
    let peer = world.here.peer();
    peer.call::<m::ThreadHandoffCancel>(cancel.clone()).unwrap();
    withdrew.recv_timeout(Duration::from_secs(30)).unwrap();
    let state = world.here.handoff();
    assert_eq!(state["state"], "departing", "{state}");
    assert_eq!(state["cancelRequested"], true, "{state}");
    assert!(
        peer.call::<m::DispatchCommand>(json!({
            "type": "message.dispatch", "commandId": "command:uncertain",
            "createdBy": "user", "creationSource": "web", "threadId": "thread-one",
            "messageId": "message-uncertain", "text": "Still here?", "attachments": [],
            "dispatchMode": { "type": "start_immediately" },
        }))
        .is_err()
    );
    world.here.kill();
    drop(runtime);
    world.there.wait_until_idle(moved.as_str().unwrap());
    world.there.kill();
    // Simulate an older server's 30-day receipt cleanup while both servers are stopped.
    let db = Connection::open(world.there.folders.path("data/userdata/statev2.sqlite")).unwrap();
    assert_eq!(
        db.execute(
            "DELETE FROM peer_moves WHERE id = ?1",
            [start["handoffId"].as_str().unwrap()]
        )
        .unwrap(),
        1
    );
    drop(db);
    world.there.start("Laptop");
    world.here.knows(&world.there);
    world.here.start("Desk");
    let already = world
        .here
        .peer()
        .call::<m::ThreadHandoffCancel>(cancel)
        .unwrap_err();
    assert!(already.to_string().contains("already arrived"), "{already}");
    let departed = world.here.handoff();
    assert_eq!(departed["state"], "departed", "{departed}");
    assert_eq!(departed["threadId"], moved);
    world.assert_arrived(&departed);
}
