//! An MCP server that wants a sign-in, with its sign-in server, invented and on this computer only.

use std::collections::HashMap;
use std::convert::Infallible;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use bytes::Bytes;
use http::{Request, Response, StatusCode};
use http_body_util::combinators::UnsyncBoxBody;
use http_body_util::{BodyExt as _, Full};
use hyper::body::{Body, Frame, Incoming};
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

type Reply = Response<UnsyncBoxBody<Bytes, io::Error>>;

/// What the server was asked, in order.
#[derive(Debug, Clone)]
pub struct Asked {
    pub path: String,
    pub method: String,
    pub headers: HashMap<String, String>,
    pub body: String,
}

#[derive(Default)]
struct State {
    asked: Vec<Asked>,
    challenge: Option<String>,
    /// Counts the tokens given; only the newest is good.
    tokens: u32,
    /// Refuses to renew.
    revoked: bool,
    /// Answers with this status instead of its own.
    broken: Option<u16>,
    /// A stream a test writes to.
    stream: Option<mpsc::Receiver<Bytes>>,
}

#[derive(Clone)]
pub struct Upstream {
    pub origin: String,
    state: Arc<Mutex<State>>,
}

struct Stream(mpsc::Receiver<Bytes>);

impl Body for Stream {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        mut self: std::pin::Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<io::Result<Frame<Bytes>>>> {
        self.0
            .poll_recv(context)
            .map(|chunk| chunk.map(|chunk| Ok(Frame::data(chunk))))
    }
}

fn reply(status: u16, body: &Value) -> Reply {
    Response::builder()
        .status(StatusCode::from_u16(status).unwrap())
        .header("content-type", "application/json")
        .header("mcp-session-id", "theirs")
        .header("set-cookie", "a=b")
        .body(
            Full::from(body.to_string())
                .map_err(|never| match never {})
                .boxed_unsync(),
        )
        .unwrap()
}

/// The value of a field of a form or a query.
pub fn field(query: &str, name: &str) -> Option<String> {
    let url = url(&format!("http://x/?{query}"));
    url.into_iter()
        .find(|(own, _)| own == name)
        .map(|(_, value)| value)
}

fn url(address: &str) -> Vec<(String, String)> {
    let url = reqwest::Url::parse(address).unwrap();
    url.query_pairs().into_owned().collect()
}

impl Upstream {
    pub async fn start() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let this = Self {
            origin: format!("http://{}", listener.local_addr().unwrap()),
            state: Arc::default(),
        };
        let server = this.clone();
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let server = server.clone();
                tokio::spawn(async move {
                    let service = service_fn(move |request| {
                        let server = server.clone();
                        async move { Ok::<_, Infallible>(server.answer(request).await) }
                    });
                    let _ = hyper::server::conn::http1::Builder::new()
                        .serve_connection(TokioIo::new(socket), service)
                        .await;
                });
            }
        });
        this
    }

    pub fn url(&self) -> String {
        format!("{}/mcp", self.origin)
    }

    pub fn asked(&self, path: &str) -> Vec<Asked> {
        let state = self.state.lock().unwrap();
        let asked = state.asked.iter().filter(|asked| asked.path == path);
        asked.cloned().collect()
    }

    /// The token given last is no longer good.
    pub fn end_token(&self) {
        self.state.lock().unwrap().tokens += 100;
    }

    pub fn revoke(&self) {
        self.end_token();
        self.state.lock().unwrap().revoked = true;
    }

    pub fn break_with(&self, status: Option<u16>) {
        self.state.lock().unwrap().broken = status;
    }

    /// The next message is answered with events as the test sends them.
    pub fn stream(&self) -> mpsc::Sender<Bytes> {
        let (sender, receiver) = mpsc::channel(1);
        self.state.lock().unwrap().stream = Some(receiver);
        sender
    }

    /// The user approves on the sign-in page: the address their browser is sent to.
    pub fn approve(&self, page: &str) -> String {
        let query = url(page);
        let named = |name: &str| {
            let found = query.iter().find(|(own, _)| own == name);
            found.map(|(_, value)| value.clone()).unwrap()
        };
        assert_eq!(named("code_challenge_method"), "S256");
        assert_eq!(named("resource"), self.url());
        self.state.lock().unwrap().challenge = Some(named("code_challenge"));
        format!(
            "{}?code=the-code&state={}",
            named("redirect_uri"),
            named("state")
        )
    }

    fn give_token(&self) -> Reply {
        let mut state = self.state.lock().unwrap();
        state.tokens += 1;
        let number = state.tokens;
        reply(
            200,
            &json!({
                "access_token": format!("access-{number}"),
                "refresh_token": format!("refresh-{number}"),
                "token_type": "Bearer",
                "expires_in": 3600,
            }),
        )
    }

    async fn answer(&self, request: Request<Incoming>) -> Reply {
        let (head, body) = request.into_parts();
        let body = body.collect().await.unwrap().to_bytes();
        let body = String::from_utf8(body.to_vec()).unwrap();
        let headers = head.headers.iter();
        let headers =
            headers.map(|(name, value)| (name.to_string(), value.to_str().unwrap().to_owned()));
        let path = head.uri.path().to_owned();
        let asked = Asked {
            path: path.clone(),
            method: head.method.to_string(),
            headers: headers.collect(),
            body: body.clone(),
        };
        let bearer = asked.headers.get("authorization").cloned();
        self.state.lock().unwrap().asked.push(asked);
        let origin = &self.origin;
        match path.as_str() {
            "/.well-known/oauth-protected-resource"
            | "/.well-known/oauth-protected-resource/mcp" => reply(
                200,
                &json!({ "resource": self.url(), "authorization_servers": [origin] }),
            ),
            "/.well-known/oauth-authorization-server" => reply(
                200,
                &json!({
                    "issuer": origin,
                    "authorization_endpoint": format!("{origin}/authorize"),
                    "token_endpoint": format!("{origin}/token"),
                    "registration_endpoint": format!("{origin}/register"),
                    "response_types_supported": ["code"],
                    "code_challenge_methods_supported": ["S256"],
                    "authorization_response_iss_parameter_supported": false,
                }),
            ),
            "/register" => {
                let mut client: Value = serde_json::from_str(&body).unwrap();
                client["client_id"] = json!("registered");
                reply(201, &client)
            }
            "/token" => {
                let good = match field(&body, "grant_type").as_deref() {
                    Some("authorization_code") => {
                        let verifier = field(&body, "code_verifier").unwrap_or_default();
                        let hash = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier));
                        field(&body, "code").as_deref() == Some("the-code")
                            && self.state.lock().unwrap().challenge.take() == Some(hash)
                    }
                    Some("refresh_token") => !self.state.lock().unwrap().revoked,
                    _ => false,
                };
                if good {
                    self.give_token()
                } else {
                    reply(400, &json!({ "error": "invalid_grant" }))
                }
            }
            "/mcp" => {
                let (number, broken) = {
                    let state = self.state.lock().unwrap();
                    (state.tokens, state.broken)
                };
                if let Some(status) = broken {
                    let mut reply = reply(status, &json!({ "broken": true }));
                    let place = "https://elsewhere.example/".parse().unwrap();
                    reply.headers_mut().insert("location", place);
                    return reply;
                }
                if number == 0 || bearer != Some(format!("Bearer access-{number}")) {
                    let mut reply = reply(401, &json!({ "error": "unauthorized" }));
                    let page = format!("{origin}/.well-known/oauth-protected-resource");
                    let header = format!("Bearer resource_metadata=\"{page}\"");
                    reply
                        .headers_mut()
                        .insert("www-authenticate", header.parse().unwrap());
                    return reply;
                }
                let stream = self.state.lock().unwrap().stream.take();
                match stream {
                    Some(stream) => Response::builder()
                        .header("content-type", "text/event-stream")
                        .body(Stream(stream).boxed_unsync())
                        .unwrap(),
                    None => reply(200, &json!({ "jsonrpc": "2.0", "id": 1, "result": {} })),
                }
            }
            _ => reply(404, &Value::Null),
        }
    }
}

/// Longer than anything here takes.
pub const PATIENCE: Duration = Duration::from_secs(60);
