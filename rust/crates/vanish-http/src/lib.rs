//! The door of the server: where it listens, who is let in, and the limits on what they send.
//!
//! There is no sign-in. The server listens on 127.0.0.1 and on this PC's Tailscale address, or,
//! when it is reached over SSH, on one Unix socket instead. Another device is let in when Tailscale says it belongs to the same user as this PC, and web
//! pages are kept out by the `Host`, `Origin` and [`APP_HEADER`] checks.

mod conditional;
mod mcp_secrets;
pub mod secrets;
mod server;
pub mod settings_secrets;
mod socket;
mod tailscale;
#[cfg(feature = "ts-client")]
mod ts_client;
#[cfg(unix)]
mod unix;
mod watch;

use std::convert::Infallible;
use std::future::Future;
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use http::{HeaderValue, Request, Response, StatusCode, header};
use http_body_util::combinators::UnsyncBoxBody;
use http_body_util::{BodyExt as _, Full};
use hyper::body::Incoming;
use serde_json::Value;

pub use conditional::{matches_conditional_headers, matches_if_none_match, weak_file_etag};
pub use server::{ListenError, OnTailnet, Server, ServerOptions};
pub use socket::websocket;
pub use tailscale::{Cli, Run, Tailscale};

/// The header every request must carry, with any value, except reads below [`ASSETS`]. A web page cannot add it to a request
/// to another origin without asking first, and no such asking is ever answered.
pub const APP_HEADER: &str = "x-vanish-app";

/// Files read by a signed, expiring address. Whoever answers these paths must check the
/// signature: the door lets them in without [`APP_HEADER`].
pub const ASSETS: &str = "/api/assets/";
/// Where webhooks are called: `/api/hooks/<id>/<secret>`.
pub const HOOKS: &str = "/api/hooks/";

/// The orchestration protocol a socket must ask for.
pub const ORCHESTRATION_PROTOCOL: u32 = 2;

pub type Body = UnsyncBoxBody<Bytes, std::io::Error>;

/// What the rest of the server adds to the door.
pub trait App: Send + Sync + 'static {
    type Rpc: vanish_rpc::Service;

    /// `ExecutionEnvironmentDescriptor`. The protocol fields are filled in here.
    fn environment(&self) -> Value;

    /// The RPC methods for one socket.
    fn rpc(&self) -> std::sync::Arc<Self::Rpc>;

    /// Any path the door does not answer itself. The request has passed every check.
    fn route(&self, request: Request<Incoming>) -> impl Future<Output = Response<Body>> + Send {
        let _ = request;
        async { empty(StatusCode::NOT_FOUND) }
    }
}

/// Among the extensions of a request that a program on this PC sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FromThisPc;

/// Among the extensions of every request: who sent it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerAddress(pub std::net::IpAddr);

/// The defaults are those of the TypeScript server unless the README says otherwise.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// For a request's head, from the connection or from its first byte.
    pub header_timeout: Duration,
    /// For a kept-alive connection waiting for its next request.
    pub idle_timeout: Duration,
    pub body_timeout: Duration,
    pub max_head_bytes: usize,
    pub max_body_bytes: usize,
    /// Counted apart for this PC and for Tailscale, so that others cannot use up this PC's.
    pub max_connections: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            header_timeout: Duration::from_secs(60),
            idle_timeout: Duration::from_secs(95),
            body_timeout: Duration::from_secs(300),
            max_head_bytes: 16 * 1024,
            max_body_bytes: 1024 * 1024,
            max_connections: 1024,
        }
    }
}

#[must_use]
pub fn full(body: impl Into<Bytes>) -> Body {
    Full::new(body.into())
        .map_err(|never: Infallible| match never {})
        .boxed_unsync()
}

#[must_use]
pub fn empty(status: StatusCode) -> Response<Body> {
    let mut response = Response::new(full(Bytes::new()));
    *response.status_mut() = status;
    response
}

#[must_use]
pub fn json_response(status: StatusCode, value: &Value) -> Response<Body> {
    let mut response = Response::new(full(value.to_string()));
    *response.status_mut() = status;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    response
}

/// Closes the connection after the response.
fn closing(mut response: Response<Body>) -> Response<Body> {
    response
        .headers_mut()
        .insert(header::CONNECTION, HeaderValue::from_static("close"));
    response
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyError {
    TooLarge,
    TooSlow,
    Broken,
}

impl BodyError {
    #[must_use]
    pub fn response(self) -> Response<Body> {
        closing(empty(match self {
            Self::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::TooSlow => StatusCode::REQUEST_TIMEOUT,
            Self::Broken => StatusCode::BAD_REQUEST,
        }))
    }
}

/// How many times its limit a refused body may be and still be read to the end. A client that
/// is still sending when the connection closes may never see why it was refused.
const DISCARD: usize = 8;

/// Reads a whole request body of at most `limit` bytes within `timeout`.
pub async fn read_body(
    mut body: Incoming,
    limit: usize,
    timeout: Duration,
) -> Result<Bytes, BodyError> {
    use hyper::body::Body as _;
    let discard = limit.saturating_mul(DISCARD);
    if body.size_hint().lower() > discard as u64 {
        return Err(BodyError::TooLarge);
    }
    let read = async {
        let mut kept = BytesMut::new();
        let mut total = 0_usize;
        while let Some(frame) = body.frame().await {
            let Ok(data) = frame.map_err(|_| BodyError::Broken)?.into_data() else {
                continue;
            };
            total = total.saturating_add(data.len());
            if total <= limit {
                kept.extend_from_slice(&data);
            } else if total > discard {
                break;
            } else {
                kept = BytesMut::new();
            }
        }
        if total > limit {
            Err(BodyError::TooLarge)
        } else {
            Ok(kept.freeze())
        }
    };
    tokio::time::timeout(timeout, read)
        .await
        .unwrap_or(Err(BodyError::TooSlow))
}
