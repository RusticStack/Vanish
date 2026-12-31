//! Asking a computer whether Vanish runs there.

use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Empty, Limited};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde::Deserialize;
use tokio::net::TcpStream;

/// The port a server uses unless told otherwise.
pub(crate) const PORT: u16 = 8264;
const TIMEOUT: Duration = Duration::from_secs(3);
const MAX_ANSWER: usize = 256 * 1024;

/// What a server says about itself to anybody who may connect.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Environment {
    pub label: String,
    #[serde(default)]
    pub environment_id: Option<String>,
    #[serde(default)]
    pub server_version: Option<String>,
}

/// None when nothing answers there, or something that is not Vanish.
pub(crate) async fn ask(host: &str, port: u16) -> Option<Environment> {
    tokio::time::timeout(TIMEOUT, get(host, port)).await.ok()?
}

async fn get(host: &str, port: u16) -> Option<Environment> {
    let authority = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let stream = TcpStream::connect((host, port)).await.ok()?;
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .ok()?;
    let request = Request::get("/.well-known/vanish/environment")
        .header("host", authority)
        .header("x-vanish-app", "vanish-client")
        .body(Empty::<Bytes>::new())
        .ok()?;
    let answer = async {
        let response = sender.send_request(request).await.ok()?;
        if !response.status().is_success() {
            return None;
        }
        let body = Limited::new(response.into_body(), MAX_ANSWER)
            .collect()
            .await
            .ok()?;
        serde_json::from_slice(&body.to_bytes()).ok()
    };
    tokio::select! {
        answer = answer => answer,
        // The connection only ends first when it breaks.
        _ = connection => None,
    }
}
