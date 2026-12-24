//! `/mcp/up/<name>`: what a chat's program sends to one of the user's servers that Vanish is signed
//! in to. Vanish passes it on with the token, which the program never sees.

use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use http::header::{ALLOW, AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE, ORIGIN};
use http::{HeaderMap, HeaderName, HeaderValue, Method, Request, Response, StatusCode};
use http_body::Frame;
use http_body_util::BodyExt as _;
use hyper::body::Incoming;
use serde_json::{Value, json};
use tokio::sync::{broadcast, mpsc};
use vanish_contracts::ThreadId;
use vanish_http::{Body, empty, json_response, read_body};

use super::Upstream;
use crate::Mcp;
use crate::protocol::{bearer, refuse};

/// Before the name of the server.
pub const PREFIX: &str = "/mcp/up/";

const MAX_BODY: usize = 8 * 1024 * 1024;
const BODY_TIMEOUT: Duration = Duration::from_secs(60);

fn is_protocol(name: &HeaderName) -> bool {
    name == CONTENT_TYPE || name.as_str().starts_with("mcp-")
}

fn problem(status: StatusCode, error: &str, message: &str) -> Response<Body> {
    let mut response = json_response(status, &json!({ "error": error, "message": message }));
    let headers = response.headers_mut();
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn unreachable() -> Response<Body> {
    problem(
        StatusCode::BAD_GATEWAY,
        "mcp_upstream_unreachable",
        "The MCP server couldn't be reached.",
    )
}

/// The messages a program opens a session with, before it calls anything.
fn is_handshake(body: &[u8]) -> bool {
    let message: Option<Value> = serde_json::from_slice(body).ok();
    let method = message
        .as_ref()
        .and_then(|message| message.get("method")?.as_str());
    matches!(method, Some("initialize" | "server/discover"))
}

/// What the server sends, as it comes. Ends when the program hangs up or the user signs out.
struct Passed(mpsc::Receiver<io::Result<Bytes>>);

impl http_body::Body for Passed {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<io::Result<Frame<Bytes>>>> {
        self.0
            .poll_recv(context)
            .map(|chunk| chunk.map(|chunk| chunk.map(Frame::data)))
    }
}

async fn signed_out(sign_outs: &mut broadcast::Receiver<String>, name: &str) {
    loop {
        match sign_outs.recv().await {
            Ok(ended) if ended == name => return,
            Ok(_) => {}
            // Too many at once to know which.
            Err(broadcast::error::RecvError::Lagged(_)) => return,
            Err(broadcast::error::RecvError::Closed) => std::future::pending().await,
        }
    }
}

fn pass_on(
    mut response: reqwest::Response,
    mut sign_outs: broadcast::Receiver<String>,
    name: String,
) -> Body {
    let (sender, receiver) = mpsc::channel(4);
    tokio::spawn(async move {
        loop {
            let chunk = tokio::select! {
                chunk = response.chunk() => chunk.transpose(),
                () = sender.closed() => return,
                () = signed_out(&mut sign_outs, &name) => return,
            };
            let Some(chunk) = chunk else { return };
            let broken = chunk.is_err();
            if sender.send(chunk.map_err(io::Error::other)).await.is_err() || broken {
                return;
            }
        }
    });
    Passed(receiver).boxed_unsync()
}

/// What goes to the server: its own headers of the settings and the protocol's of the program.
fn outgoing(server: &Upstream, from_program: &HeaderMap) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for variable in &server.http.headers {
        let name = HeaderName::from_bytes(variable.name.as_bytes());
        let value = HeaderValue::from_str(&variable.value);
        if let (Ok(name), Ok(mut value)) = (name, value)
            && name != AUTHORIZATION
        {
            value.set_sensitive(true);
            headers.insert(name, value);
        }
    }
    for (name, value) in from_program {
        if is_protocol(name) || name == "accept" || name == "last-event-id" {
            headers.insert(name.clone(), value.clone());
        }
    }
    headers
}

impl Mcp {
    pub(crate) async fn relay(
        self: &Arc<Self>,
        name: &str,
        request: Request<Incoming>,
    ) -> Response<Body> {
        let (head, body) = request.into_parts();
        if head.headers.contains_key(ORIGIN) {
            return empty(StatusCode::FORBIDDEN);
        }
        if name.is_empty() || name.contains('/') {
            return empty(StatusCode::NOT_FOUND);
        }
        if !matches!(head.method, Method::GET | Method::POST | Method::DELETE) {
            let mut response = empty(StatusCode::METHOD_NOT_ALLOWED);
            let allowed = HeaderValue::from_static("GET, POST, DELETE");
            response.headers_mut().insert(ALLOW, allowed);
            return response;
        }
        // Only a chat's own token: a program the user connected has its own way to the server.
        let token = bearer(&head.headers);
        let Some(origin) = token.and_then(|token| self.tokens.read(token)) else {
            return refuse(token.is_some());
        };
        // The settings of now decide, not those the session was opened with.
        let Some(server) = self.upstream(&origin.thread_id, name).await else {
            tracing::info!(thread_id = %origin.thread_id, server = name, "a request to an MCP server was refused");
            return empty(StatusCode::NOT_FOUND);
        };
        let body = if head.method == Method::POST {
            match read_body(body, MAX_BODY, BODY_TIMEOUT).await {
                Ok(body) => Some(body),
                Err(error) => return error.response(),
            }
        } else {
            None
        };
        let headers = outgoing(&server, &head.headers);
        let sign_outs = self.gateway.sign_outs.subscribe();
        let client = match self.gateway.client.get() {
            Ok(client) => client,
            Err(error) => {
                tracing::error!(%error, "the gateway cannot work");
                return unreachable();
            }
        };
        let send = async |token: &str| {
            let mut request = client
                .request(head.method.clone(), &server.http.url)
                .headers(headers.clone())
                .bearer_auth(token);
            if let Some(body) = &body {
                request = request.body(body.clone());
            }
            request.send().await
        };
        let answered = async {
            let Some(token) = self.gateway.sign_ins.token(&server, None).await else {
                return Ok(None);
            };
            let answer = send(&token).await?;
            if answer.status() != StatusCode::UNAUTHORIZED {
                return Ok(Some(answer));
            }
            // The server may have ended the token early: a new one, once.
            let renewed = self.gateway.sign_ins.token(&server, Some(&token)).await;
            let Some(renewed) = renewed.filter(|renewed| *renewed != token) else {
                return Ok(None);
            };
            let answer = send(&renewed).await?;
            Ok((answer.status() != StatusCode::UNAUTHORIZED).then_some(answer))
        };
        let answer = match answered.await {
            Ok(Some(answer)) => answer,
            Ok(None) => {
                // A server that is missing from the start shows in the settings. Only a call that
                // failed is worth a line in the chat.
                if body.as_deref().is_some_and(|body| !is_handshake(body)) {
                    self.ask_to_sign_in(&origin.thread_id, name).await;
                }
                return problem(
                    StatusCode::UNAUTHORIZED,
                    "mcp_sign_in_required",
                    &format!("Sign in to {name} in Vanish, then try again."),
                );
            }
            Err(error) => {
                // Its text holds the address, which can hold a key.
                let error: reqwest::Error = error;
                let error = error.without_url();
                tracing::warn!(server = name, %error, "an MCP server could not be reached");
                return unreachable();
            }
        };
        if answer.status().is_redirection() {
            return problem(
                StatusCode::BAD_GATEWAY,
                "mcp_upstream_redirect",
                &format!("{name} answered with a redirect."),
            );
        }
        let mut response = Response::builder().status(answer.status());
        if let Some(headers) = response.headers_mut() {
            let passed = answer
                .headers()
                .iter()
                .filter(|(name, _)| is_protocol(name));
            headers.extend(passed.map(|(name, value)| (name.clone(), value.clone())));
            // Events must arrive as they come.
            let fresh = HeaderValue::from_static("no-store, no-transform");
            headers.insert(CACHE_CONTROL, fresh);
        }
        response
            .body(pass_on(answer, sign_outs, name.to_owned()))
            .unwrap_or_else(|_| empty(StatusCode::BAD_GATEWAY))
    }

    /// The user's server of this name as the chat has it now, if Vanish may pass requests on.
    async fn upstream(&self, thread_id: &ThreadId, name: &str) -> Option<Upstream> {
        let settings = self.settings.get().ok()?;
        if !settings.mcp_gateway_enabled {
            return None;
        }
        let thread = self.live_thread(thread_id).await?;
        let tools = self.user_tools(&settings, &thread);
        let server = tools.servers.iter().find(|server| server.name == name)?;
        Upstream::of(&server.name, &server.transport)
    }
}
