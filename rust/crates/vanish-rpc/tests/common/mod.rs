//! Shared by the integration tests.

#![allow(
    dead_code,
    unused_imports,
    reason = "each test binary uses its own part"
)]

pub mod raw;
pub mod scenarios;
pub mod service;

use std::path::PathBuf;
use std::sync::Arc;

use tokio::io::DuplexStream;
use tokio::task::JoinHandle;
use vanish_rpc::{ServeEnd, ServeOptions, ws};

pub use raw::{Frame, Raw};
pub use service::TestService;

pub fn fixture(name: &str) -> serde_json::Value {
    let path: PathBuf = [env!("CARGO_MANIFEST_DIR"), "tests", "fixtures", name]
        .iter()
        .collect();
    let text = std::fs::read_to_string(&path).expect("fixture");
    serde_json::from_str(&text).expect("fixture json")
}

/// Serves the test methods on 127.0.0.1 until dropped. The `drop` method cuts every connection.
pub async fn listen(service: Arc<TestService>) -> (String, tokio::task::JoinSet<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("ws://{}/ws", listener.local_addr().expect("address"));
    let mut server = tokio::task::JoinSet::new();
    server.spawn(async move {
        let mut connections = tokio::task::JoinSet::new();
        let mut drops = service.drop_connections.subscribe();
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let (stream, _) = accepted.expect("accept");
                    stream.set_nodelay(true).expect("nodelay");
                    let service = Arc::clone(&service);
                    connections.spawn(async move {
                        let (request, socket) = ws::accept(stream, ws::Compression::Deflate)
                            .await
                            .expect("upgrade");
                        let options = ServeOptions::from_query(request.query());
                        vanish_rpc::serve(socket, service, options, std::future::pending()).await;
                    });
                }
                Ok(()) = drops.changed() => connections.shutdown().await,
            }
        }
    });
    (url, server)
}

/// One server connection over an in-memory pipe.
pub struct Served {
    pub raw: Raw<DuplexStream>,
    pub service: Arc<TestService>,
    pub ended: JoinHandle<ServeEnd>,
    pub shutdown: tokio::sync::oneshot::Sender<u16>,
}

pub async fn serve(query: &str) -> Served {
    serve_with(Arc::default(), ServeOptions::from_query(query)).await
}

pub async fn serve_with(service: Arc<TestService>, options: ServeOptions) -> Served {
    let (client, server) = tokio::io::duplex(1024 * 1024);
    let (shutdown, stop) = tokio::sync::oneshot::channel();
    let served = Arc::clone(&service);
    let ended = tokio::spawn(async move {
        let (_, socket) = ws::accept(server, ws::Compression::Deflate)
            .await
            .expect("upgrade");
        vanish_rpc::serve(socket, served, options, async {
            match stop.await {
                Ok(code) => code,
                Err(_) => std::future::pending().await,
            }
        })
        .await
    });
    Served {
        raw: Raw::client(client, "/ws").await,
        service,
        ended,
        shutdown,
    }
}
