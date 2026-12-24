//! `POST /mcp`: the part of the Model Context Protocol the three programs use. The server keeps
//! nothing between two requests but the calls that run now, so a program may go on after the
//! server was started again.

use std::collections::HashMap;
use std::convert::Infallible;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use http::{HeaderMap, HeaderValue, Method, Request, Response, StatusCode, header};
use http_body::Frame;
use http_body_util::BodyExt as _;
use hyper::body::Incoming;
use serde::Serialize;
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};
use tokio::sync::{oneshot, watch};
use vanish_http::{Body, empty, full, json_response, read_body};

use crate::error::ToolError;
use crate::exposure::{self, Exposure};
use crate::gateway::relay;
use crate::token::Asker;
use crate::{Answer, Caller, Mcp};

pub const EXPOSURE_HEADER: &str = "x-vanish-tool-exposure";
pub const DIRECT_HEADER: &str = "x-vanish-direct-tools";
pub const PROXY_EXPOSURE: &str = "deferred-proxy";

/// What a web page cannot send. The door wants it from everybody.
const APP_HEADER: &str = "x-vanish-app";
pub const SESSION_HEADER: &str = "mcp-session-id";
const VERSION_HEADER: &str = "mcp-protocol-version";
/// The version with sessions, which every client falls back to.
const VERSION: &str = "2025-06-18";
/// The version in which every request stands alone.
const STATELESS: &str = "2026-07-28";

const PARSE_ERROR: i32 = -32700;
const INVALID_REQUEST: i32 = -32600;
const METHOD_NOT_FOUND: i32 = -32601;
const INVALID_PARAMS: i32 = -32602;
const INTERNAL: i32 = -32603;
const HEADER_MISMATCH: i32 = -32020;

/// A message to another chat may be 120,000 characters long.
const MAX_BODY: usize = 4 * 1024 * 1024;
const BODY_TIMEOUT: Duration = Duration::from_secs(60);
/// A call that takes longer is answered as a stream, which proves that it still runs.
const QUICK: Duration = Duration::from_secs(5);
const KEEP_ALIVE: Duration = Duration::from_secs(15);

/// Tells a call that nobody waits for its answer any more.
#[derive(Clone)]
pub struct Cancel(watch::Receiver<bool>);

impl Cancel {
    /// One that never comes, and what keeps it so.
    #[must_use]
    pub fn never() -> (watch::Sender<bool>, Self) {
        let (sender, receiver) = watch::channel(false);
        (sender, Self(receiver))
    }

    pub async fn cancelled(&self) {
        let mut receiver = self.0.clone();
        // An error means the sender is gone, and with it the client.
        let _ = receiver.wait_for(|cancelled| *cancelled).await;
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        *self.0.borrow() || self.0.has_changed().is_err()
    }
}

/// A running call, by its chat, its session and its request id.
type CallKey = (String, String, String);

/// The calls that run now, so that a client can cancel one.
#[derive(Default)]
pub(crate) struct Active(Mutex<HashMap<CallKey, watch::Sender<bool>>>);

impl Active {
    fn start(self: &Arc<Self>, key: CallKey) -> (Running, Cancel) {
        let (sender, receiver) = watch::channel(false);
        let mut calls = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        calls.insert(key.clone(), sender.clone());
        let running = Running {
            all: Arc::clone(self),
            key,
            sender,
        };
        (running, Cancel(receiver))
    }

    fn cancel(&self, key: &CallKey) {
        let calls = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(call) = calls.get(key) {
            call.send_replace(true);
        }
    }
}

/// Held by whoever waits for the answer. Dropped with the connection, it cancels the call.
struct Running {
    all: Arc<Active>,
    key: CallKey,
    sender: watch::Sender<bool>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.sender.send_replace(true);
        let mut calls = self.all.0.lock().unwrap_or_else(PoisonError::into_inner);
        if calls
            .get(&self.key)
            .is_some_and(|sender| sender.same_channel(&self.sender))
        {
            calls.remove(&self.key);
        }
    }
}

#[derive(Serialize)]
struct Success<'a, T> {
    jsonrpc: &'static str,
    id: &'a Value,
    result: T,
}

#[derive(Serialize)]
struct Tools<'a> {
    tools: Vec<&'a RawValue>,
    #[serde(flatten)]
    more: Map<String, Value>,
}

fn failure(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn json_text(text: String) -> Response<Body> {
    let mut response = Response::new(full(text));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    response
}

fn success(id: &Value, result: impl Serialize) -> Response<Body> {
    let answer = Success {
        jsonrpc: "2.0",
        id,
        result,
    };
    match serde_json::to_string(&answer) {
        Ok(text) => json_text(text),
        Err(error) => json_response(
            StatusCode::OK,
            &failure(id, INTERNAL, &format!("Internal error: {error}")),
        ),
    }
}

fn text_of<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}

pub(crate) fn bearer(headers: &HeaderMap) -> Option<&str> {
    let (scheme, token) = text_of(headers, "authorization")?.split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then_some(token.trim())
        .filter(|token| !token.is_empty())
}

pub(crate) fn refuse(presented: bool) -> Response<Body> {
    let mut response = json_response(
        StatusCode::UNAUTHORIZED,
        &json!({
            "error": "invalid_mcp_credential",
            "message": "A valid Vanish MCP credential is required.",
        }),
    );
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::WWW_AUTHENTICATE,
        HeaderValue::from_static(if presented {
            "Bearer error=\"invalid_token\""
        } else {
            "Bearer"
        }),
    );
    response
}

/// What the headers must say before the body is read.
fn check_headers(headers: &HeaderMap) -> Result<(), Box<Response<Body>>> {
    let json_body = text_of(headers, "content-type").is_some_and(|kind| {
        kind.split(';')
            .next()
            .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("application/json"))
    });
    if !json_body {
        return Err(Box::new(json_response(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            &failure(
                &Value::Null,
                INVALID_REQUEST,
                "Content-Type header must be application/json",
            ),
        )));
    }
    let accept = text_of(headers, "accept").unwrap_or("*/*").to_lowercase();
    let accepts = |kind: &str| accept.contains(kind) || accept.contains("*/*");
    if !accepts("application/json") || !accepts("text/event-stream") {
        return Err(Box::new(json_response(
            StatusCode::NOT_ACCEPTABLE,
            &failure(
                &Value::Null,
                INVALID_REQUEST,
                "Accept header must include both application/json and text/event-stream",
            ),
        )));
    }
    Ok(())
}

/// One JSON-RPC message with the headers it came with.
struct Message {
    /// Absent on a notification.
    id: Option<Value>,
    method: String,
    params: Map<String, Value>,
    session: String,
    exposure: Exposure,
    stateless: bool,
}

impl Message {
    fn read(headers: &HeaderMap, body: &[u8]) -> Result<Self, Box<Response<Body>>> {
        let refuse = |status, code, message: &str| {
            Box::new(json_response(status, &failure(&Value::Null, code, message)))
        };
        let mut message = match serde_json::from_slice(body) {
            Ok(Value::Object(message)) => message,
            Ok(Value::Array(_)) => {
                return Err(refuse(
                    StatusCode::BAD_REQUEST,
                    INVALID_REQUEST,
                    "JSON-RPC batches are not supported; send each message in its own POST request",
                ));
            }
            Ok(_) => {
                return Err(refuse(
                    StatusCode::BAD_REQUEST,
                    INVALID_REQUEST,
                    "Invalid request",
                ));
            }
            Err(_) => return Err(refuse(StatusCode::OK, PARSE_ERROR, "Parse error")),
        };
        let id = message.shift_remove("id").filter(|id| !id.is_null());
        // The answer to a request of the server, which sends none.
        let method = match message.shift_remove("method") {
            Some(Value::String(method)) => method,
            _ => String::new(),
        };
        let params = match message.shift_remove("params") {
            Some(Value::Object(params)) => params,
            _ => Map::new(),
        };
        let exposure = if text_of(headers, DIRECT_HEADER) == Some("1") {
            Exposure::Direct
        } else if text_of(headers, EXPOSURE_HEADER) == Some(PROXY_EXPOSURE) {
            Exposure::Proxy
        } else {
            Exposure::All
        };
        Ok(Self {
            id,
            method,
            params,
            session: text_of(headers, SESSION_HEADER)
                .unwrap_or_default()
                .to_owned(),
            exposure,
            stateless: text_of(headers, VERSION_HEADER) == Some(STATELESS),
        })
    }

    /// The headers of the version without sessions repeat the method and the tool.
    fn mismatch(&self, headers: &HeaderMap) -> Option<&'static str> {
        if !self.stateless {
            return None;
        }
        if text_of(headers, "mcp-method").is_some_and(|method| method != self.method) {
            return Some("Mcp-Method header does not match request method");
        }
        let name = self.params.get("name").and_then(Value::as_str);
        (self.method == "tools/call" && text_of(headers, "mcp-name") != name)
            .then_some("Mcp-Name header does not match request parameters")
    }

    fn key(&self, asker: &Asker, id: &Value) -> CallKey {
        let chat = asker.chat().map(|origin| origin.thread_id.to_string());
        (
            chat.unwrap_or_default(),
            self.session.clone(),
            id.to_string(),
        )
    }

    /// What the version without sessions wants in every result.
    fn extras(&self) -> Map<String, Value> {
        let mut extras = Map::new();
        if self.stateless {
            extras.insert(
                "_meta".to_owned(),
                json!({"io.modelcontextprotocol/serverInfo": server_info()}),
            );
            extras.insert("resultType".to_owned(), "complete".into());
        }
        extras
    }
}

fn server_info() -> Value {
    json!({"name": "Vanish", "version": env!("CARGO_PKG_VERSION")})
}

impl Mcp {
    /// Whose request it is. A wrong token is refused, one of an ended run too. Without any, it is
    /// a program the user connected themselves: the user's own programs may do what the user may.
    /// A web page in the user's browser is no such program.
    fn asker(&self, headers: &HeaderMap) -> Option<Asker> {
        if headers.contains_key(header::AUTHORIZATION) {
            return self.tokens.read(bearer(headers)?).map(Asker::Chat);
        }
        if !headers.contains_key(APP_HEADER) || headers.contains_key(header::ORIGIN) {
            return None;
        }
        // It becomes part of stored ids, so only one of the server's own form.
        let session = text_of(headers, SESSION_HEADER)
            .filter(|id| id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()));
        Some(Asker::Outside {
            session: session.unwrap_or_default().to_owned(),
        })
    }

    /// Answers a request to `/mcp` or below it. The door has checked where it comes from.
    pub async fn handle(self: Arc<Self>, request: Request<Incoming>) -> Response<Body> {
        if let Some(server) = request.uri().path().strip_prefix(relay::PREFIX) {
            let server = server.to_owned();
            return self.relay(&server, request).await;
        }
        let (head, body) = request.into_parts();
        let Some(asker) = self.asker(&head.headers) else {
            return refuse(bearer(&head.headers).is_some());
        };
        match head.method {
            Method::POST => {}
            // The end of a session, of which nothing is kept.
            Method::DELETE => return empty(StatusCode::OK),
            _ => {
                let mut response = empty(StatusCode::METHOD_NOT_ALLOWED);
                response
                    .headers_mut()
                    .insert(header::ALLOW, HeaderValue::from_static("POST, DELETE"));
                return response;
            }
        }
        if let Err(response) = check_headers(&head.headers) {
            return *response;
        }
        let body = match read_body(body, MAX_BODY, BODY_TIMEOUT).await {
            Ok(body) => body,
            Err(error) => return error.response(),
        };
        let message = match Message::read(&head.headers, &body) {
            Ok(message) => message,
            Err(response) => return *response,
        };
        let Some(id) = message.id.clone() else {
            if message.method == "notifications/cancelled"
                && let Some(id) = message.params.get("requestId")
            {
                self.active.cancel(&message.key(&asker, id));
            }
            return empty(StatusCode::ACCEPTED);
        };
        if let Some(why) = message.mismatch(&head.headers) {
            return json_response(StatusCode::BAD_REQUEST, &failure(&id, HEADER_MISMATCH, why));
        }
        self.answer(asker, message, &id).await
    }

    async fn answer(self: Arc<Self>, asker: Asker, message: Message, id: &Value) -> Response<Body> {
        match (message.method.as_str(), message.stateless) {
            ("initialize", false) => {
                let mut response = success(
                    id,
                    json!({
                        "protocolVersion": VERSION,
                        "capabilities": {"tools": {}},
                        "serverInfo": server_info(),
                    }),
                );
                let mut session = [0; 16];
                if getrandom::fill(&mut session).is_ok()
                    && let Ok(value) =
                        HeaderValue::from_str(&format!("{:032x}", u128::from_be_bytes(session)))
                {
                    response.headers_mut().insert(SESSION_HEADER, value);
                }
                response
            }
            ("ping", false) => success(id, json!({})),
            ("server/discover", true) => {
                let mut result = message.extras();
                result.insert("ttlMs".to_owned(), 0.into());
                result.insert("cacheScope".to_owned(), "private".into());
                result.insert("supportedVersions".to_owned(), json!([VERSION, STATELESS]));
                result.insert("capabilities".to_owned(), json!({"tools": {}}));
                success(id, result)
            }
            ("tools/list", _) => {
                let mut more = message.extras();
                if message.stateless {
                    more.insert("ttlMs".to_owned(), 0.into());
                    more.insert("cacheScope".to_owned(), "private".into());
                }
                let audience = self.audience(&asker).await;
                let tools = exposure::list(&self.catalog, message.exposure, audience);
                success(id, Tools { tools, more })
            }
            ("tools/call", _) => self.start_call(asker, message, id).await,
            (method, stateless) => json_response(
                if stateless {
                    StatusCode::NOT_FOUND
                } else {
                    StatusCode::OK
                },
                &failure(id, METHOD_NOT_FOUND, &format!("Method not found: {method}")),
            ),
        }
    }

    /// Runs the call apart from the request, so that a client that hangs up never stops it
    /// between two steps that belong together.
    async fn start_call(
        self: Arc<Self>,
        asker: Asker,
        mut message: Message,
        id: &Value,
    ) -> Response<Body> {
        let (running, cancel) = self.active.start(message.key(&asker, id));
        let extras = message.extras();
        let name = match message.params.shift_remove("name") {
            Some(Value::String(name)) => name,
            _ => {
                let answer = failure(id, INVALID_PARAMS, "Invalid method parameters");
                return json_response(StatusCode::OK, &answer);
            }
        };
        let arguments = match message.params.shift_remove("arguments") {
            Some(Value::Object(arguments)) => arguments,
            None | Some(Value::Null) => Map::new(),
            Some(_) => {
                let answer = failure(id, INVALID_PARAMS, "Invalid method parameters");
                return json_response(StatusCode::OK, &answer);
            }
        };
        let (sender, mut answer) = oneshot::channel();
        let caller = Caller { asker, cancel };
        let call_id = id.clone();
        tokio::spawn(async move {
            let outcome = self.call(&caller, &name, arguments).await;
            // Nobody is there to read it when the client hung up.
            let _ = sender.send(envelope(&call_id, outcome, extras).to_string());
        });
        if let Ok(answer) = tokio::time::timeout(QUICK, &mut answer).await {
            drop(running);
            return json_text(answer.unwrap_or_else(|_| internal(id)));
        }
        let mut response = Response::new(
            Stream {
                answer: Some(answer),
                keep_alive: tokio::time::interval_at(
                    tokio::time::Instant::now() + KEEP_ALIVE,
                    KEEP_ALIVE,
                ),
                id: id.clone(),
                _running: running,
            }
            .map_err(|never: Infallible| match never {})
            .boxed_unsync(),
        );
        let headers = response.headers_mut();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/event-stream"),
        );
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        response
    }
}

fn internal(id: &Value) -> String {
    failure(id, INTERNAL, "Internal error").to_string()
}

/// The answer to `tools/call`.
fn envelope(id: &Value, outcome: Result<Answer, ToolError>, extras: Map<String, Value>) -> Value {
    let text = |text: String| json!([{"type": "text", "text": text}]);
    let (content, structured, is_error) = match outcome {
        Err(ToolError::Arguments(message)) => return failure(id, INVALID_PARAMS, &message),
        Ok(Answer::Value(value)) => (text(value.to_string()), Some(value), false),
        Ok(Answer::Browser(answer)) => (answer.content.into(), answer.structured, answer.is_error),
        Err(ToolError::Text(message)) => (text(message), None, true),
        Err(ToolError::Json(value)) => (text(value.to_string()), None, true),
        Err(ToolError::Failure(failure)) => (text(failure.json().to_string()), None, true),
    };
    let mut result = extras;
    result.insert("content".to_owned(), content);
    if let Some(value) = structured.filter(Value::is_object) {
        result.insert("structuredContent".to_owned(), value);
    }
    result.insert("isError".to_owned(), is_error.into());
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

/// The answer as one server-sent event, after a comment every few seconds.
struct Stream {
    answer: Option<oneshot::Receiver<String>>,
    keep_alive: tokio::time::Interval,
    id: Value,
    _running: Running,
}

impl http_body::Body for Stream {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        let Some(answer) = self.answer.as_mut() else {
            return Poll::Ready(None);
        };
        if let Poll::Ready(answer) = Pin::new(answer).poll(context) {
            self.answer = None;
            let answer = answer.unwrap_or_else(|_| internal(&self.id));
            let event = format!("event: message\ndata: {answer}\n\n");
            return Poll::Ready(Some(Ok(Frame::data(event.into()))));
        }
        if self.keep_alive.poll_tick(context).is_ready() {
            let comment = Bytes::from_static(b": keepalive\n\n");
            return Poll::Ready(Some(Ok(Frame::data(comment))));
        }
        Poll::Pending
    }
}
