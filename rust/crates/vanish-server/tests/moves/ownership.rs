//! A move can commit just as the connection to the destination breaks.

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
use vanish_client::contracts::methods as m;
use vanish_db::rusqlite::Connection;

use super::World;

/// Forward to the actual recipient. After it commits, lose both answers.
async fn through(
    mut request: Request<Incoming>,
    port: u16,
    landed: SyncSender<Value>,
    withdrew: SyncSender<()>,
) -> Result<Response<Full<Bytes>>, Box<dyn std::error::Error + Send + Sync>> {
    let path = request.uri().path().to_owned();
    if path.ends_with("/status") {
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
    if path.ends_with("/land") || path.ends_with("/withdraw") {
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

#[test]
fn losing_the_landing_and_cancellation_replies_keeps_the_source_read_only() {
    let mut world = World::new();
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
    let (land, landed) = sync_channel(1);
    let (withdraw, withdrew) = sync_channel(1);
    runtime.spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let (land, withdraw) = (land.clone(), withdraw.clone());
            let handle =
                service_fn(move |request| through(request, port, land.clone(), withdraw.clone()));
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
