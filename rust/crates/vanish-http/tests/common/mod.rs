#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpSocket, TcpStream};
use tokio::sync::watch;
use vanish_http::{APP_HEADER, App, Limits, Run, Server, ServerOptions, Tailscale};
use vanish_rpc::{Exit, Pacing, Request, Service, Sink};

pub struct Echo;

impl Service for Echo {
    fn pacing(&self, _tag: &str) -> Pacing {
        Pacing::default()
    }

    async fn call(self: Arc<Self>, request: Request, _sink: Sink) -> Exit {
        if request.tag == "terminal.write" {
            return Exit::void();
        }
        Exit::Success {
            value: request.payload,
        }
    }
}

pub struct TestApp;

impl App for TestApp {
    type Rpc = Echo;

    fn environment(&self) -> Value {
        json!({
            "environmentId": "test-environment",
            "label": "Test",
            "platform": { "os": "windows", "arch": "x64" },
            "serverVersion": "0.0.0",
            "capabilities": { "repositoryIdentity": true },
        })
    }

    fn rpc(&self) -> Arc<Echo> {
        Arc::new(Echo)
    }

    async fn route(
        &self,
        request: http::Request<hyper::body::Incoming>,
    ) -> http::Response<vanish_http::Body> {
        if request.uri().path() != "/echo" {
            return vanish_http::empty(http::StatusCode::NOT_FOUND);
        }
        let limits = Limits::default();
        let timeout = Duration::from_millis(400);
        match vanish_http::read_body(request.into_body(), limits.max_body_bytes, timeout).await {
            Ok(body) => http::Response::new(vanish_http::full(body)),
            Err(error) => error.response(),
        }
    }
}

/// Stands in for Tailscale. This PC is 127.0.0.2, so that a test can be another device by
/// connecting from another 127.0.0.x address.
pub const PC: &str = "127.0.0.2";
pub const PHONE: &str = "127.0.0.3";
pub const STRANGER: &str = "127.0.0.4";
pub const TAGGED: &str = "127.0.0.5";
pub const UNHEARD_OF: &str = "127.0.0.6";

pub struct State {
    pub backend: &'static str,
    pub addresses: Vec<&'static str>,
    pub tagged_pc: bool,
    pub asked: HashMap<IpAddr, usize>,
}

pub struct FakeTailscale {
    pub state: Mutex<State>,
    changed: watch::Sender<()>,
}

impl FakeTailscale {
    pub fn new(backend: &'static str) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                backend,
                addresses: vec![PC],
                tagged_pc: false,
                asked: HashMap::new(),
            }),
            changed: watch::channel(()).0,
        })
    }

    /// Changes what Tailscale says, and reports an address change as the system would.
    pub fn change(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.state.lock().unwrap());
        self.changed.send(()).unwrap();
    }

    pub fn asked(&self, address: &str) -> usize {
        let address = address.parse().unwrap();
        let state = self.state.lock().unwrap();
        state.asked.get(&address).copied().unwrap_or(0)
    }
}

impl Tailscale for FakeTailscale {
    fn status(&self) -> Run<'_> {
        let state = self.state.lock().unwrap();
        let tags = state.tagged_pc.then(|| vec!["tag:server"]);
        let status = json!({
            "BackendState": state.backend,
            "Self": {
                "TailscaleIPs": state.addresses,
                "DNSName": "study-pc.tail1234.ts.net.",
                "HostName": "Study-PC",
                "UserID": 7,
                "Tags": tags,
            },
        });
        Box::pin(async move { Ok(status.to_string()) })
    }

    fn whois(&self, address: IpAddr) -> Run<'_> {
        *self.state.lock().unwrap().asked.entry(address).or_default() += 1;
        let node = match address.to_string().as_str() {
            PHONE => Some(json!({ "User": 7 })),
            STRANGER => Some(json!({ "User": 8 })),
            TAGGED => Some(json!({ "User": 7, "Tags": ["tag:ci"] })),
            _ => None,
        };
        Box::pin(async move {
            let node = node.ok_or_else(|| io::Error::other("peer not found"))?;
            Ok(json!({ "Node": node, "UserProfile": {} }).to_string())
        })
    }

    fn changes(&self) -> watch::Receiver<()> {
        self.changed.subscribe()
    }
}

pub struct Live {
    pub server: Server,
    pub tailscale: Arc<FakeTailscale>,
    /// The listener on 127.0.0.1.
    pub local: SocketAddr,
    /// The listener on the fake Tailscale address.
    pub tailnet: SocketAddr,
}

/// Waits until the server listens on exactly these addresses.
pub async fn listening(server: &Server, addresses: &[&str]) {
    let wanted: Vec<SocketAddr> = std::iter::once("127.0.0.1")
        .chain(addresses.iter().copied())
        .map(|address| SocketAddr::new(address.parse().unwrap(), server.port()))
        .collect();
    let mut listening = server.listening();
    tokio::time::timeout(
        Duration::from_secs(60),
        listening.wait_for(|listening| *listening == wanted),
    )
    .await
    .expect("the listeners did not follow")
    .unwrap();
}

pub fn server(tailscale: Arc<FakeTailscale>, limits: Limits) -> Server {
    let options = ServerOptions {
        port: 0,
        tailscale,
        limits,
    };
    Server::bind(Arc::new(TestApp), options).unwrap()
}

pub async fn live_with(tailscale: Arc<FakeTailscale>, limits: Limits) -> Live {
    let server = server(Arc::clone(&tailscale), limits);
    listening(&server, &[PC]).await;
    let port = server.port();
    Live {
        local: format!("127.0.0.1:{port}").parse().unwrap(),
        tailnet: format!("{PC}:{port}").parse().unwrap(),
        server,
        tailscale,
    }
}

pub async fn live() -> Live {
    live_with(FakeTailscale::new("Running"), Limits::default()).await
}

#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }

    pub fn parse(bytes: &[u8]) -> Self {
        let split = bytes
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .unwrap_or_else(|| panic!("no response head: {:?}", String::from_utf8_lossy(bytes)));
        let head = String::from_utf8_lossy(&bytes[..split]).into_owned();
        let mut lines = head.split("\r\n");
        let status = lines
            .next()
            .and_then(|line| line.split(' ').nth(1))
            .and_then(|status| status.parse().ok())
            .unwrap();
        let headers = lines
            .filter_map(|line| line.split_once(':'))
            .map(|(key, value)| (key.to_owned(), value.trim().to_owned()))
            .collect();
        Self {
            status,
            headers,
            body: bytes[split + 4..].to_vec(),
        }
    }
}

/// Connects to `to` as the device at `from`.
pub async fn connect(from: &str, to: SocketAddr) -> TcpStream {
    let socket = TcpSocket::new_v4().unwrap();
    socket.bind(format!("{from}:0").parse().unwrap()).unwrap();
    socket.connect(to).await.unwrap()
}

/// Sends `request` as written and reads until the server closes.
pub async fn raw(from: &str, to: SocketAddr, request: &[u8]) -> Vec<u8> {
    let mut stream = connect(from, to).await;
    // The server may answer and close before it has read everything.
    let _ = stream.write_all(request).await;
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer).await;
    answer
}

/// A request with exactly these headers, plus `Host` naming the address unless one is given.
pub async fn exactly(
    from: &str,
    to: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Reply {
    let mut request = format!("{method} {path} HTTP/1.1\r\nConnection: close\r\n");
    if !headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("host"))
    {
        request.push_str(&format!("Host: {to}\r\n"));
    }
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str(&format!("Content-Length: {}\r\n\r\n{body}", body.len()));
    Reply::parse(&raw(from, to, request.as_bytes()).await)
}

/// The app's request for the descriptor, with these headers added.
pub async fn get(from: &str, to: SocketAddr, headers: &[(&str, &str)]) -> Reply {
    let mut headers = headers.to_vec();
    headers.push((APP_HEADER, "test"));
    exactly(
        from,
        to,
        "GET",
        "/.well-known/vanish/environment",
        &headers,
        "",
    )
    .await
}

/// An upgraded socket, or the refusal.
pub async fn websocket(
    from: &str,
    to: SocketAddr,
    target: &str,
    headers: &[(&str, &str)],
) -> (Reply, TcpStream) {
    let mut request = format!(
        "GET {target} HTTP/1.1\r\nHost: {to}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n"
    );
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("\r\n");
    let mut stream = connect(from, to).await;
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut byte = [0];
        stream.read_exact(&mut byte).await.unwrap();
        head.push(byte[0]);
    }
    let mut reply = Reply::parse(&head);
    if reply.status != 101 {
        let length = reply.header("content-length").and_then(|v| v.parse().ok());
        reply.body = vec![0; length.unwrap_or(0)];
        stream.read_exact(&mut reply.body).await.unwrap();
    }
    (reply, stream)
}

/// The status code of the close frame that ends the socket.
pub async fn close_code(stream: &mut TcpStream) -> u16 {
    let wait = Duration::from_secs(5);
    tokio::time::timeout(wait, async {
        loop {
            let mut head = [0; 2];
            stream.read_exact(&mut head).await.unwrap();
            let length = usize::from(head[1] & 0x7f);
            assert!(length < 126, "unexpected long frame");
            let mut payload = vec![0; length];
            stream.read_exact(&mut payload).await.unwrap();
            if head[0] & 0x0f == 8 {
                return u16::from_be_bytes([payload[0], payload[1]]);
            }
        }
    })
    .await
    .expect("the socket was not closed")
}
