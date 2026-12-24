//! A small web server with invented pages, and the browser under test.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{
    AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader, DuplexStream, ReadHalf,
    WriteHalf,
};
use tokio::net::{TcpListener, TcpStream};
use vanish_contracts::{EnvironmentId, PreviewSessionSnapshot, ThreadId};
use vanish_preview::browsers::BrowsersOptions;
use vanish_preview::install::Install;
use vanish_preview::{Preview, PreviewOptions, ToolAnswer, ToolCaller, ToolContent};
use vanish_preview_wire::stream::{FromServer, FromViewer, Open};
use vanish_rpc::ws::{self, Compression, Message, Reader, Writer};

/// The path of the pinned headless shell; see the README.
pub fn executable() -> PathBuf {
    std::env::var_os("VANISH_TEST_BROWSER")
        .map(PathBuf::from)
        .expect("VANISH_TEST_BROWSER names the headless shell")
}

pub struct Running {
    pub preview: Preview,
    pub folder: tempfile::TempDir,
}

/// A server's browser with the browser under test, in a folder of its own.
pub fn preview() -> Running {
    preview_with(None, None)
}

/// With a time after which a browser without tabs ends, and one after which a page nobody looks at
/// stops drawing.
pub fn preview_with(idle: Option<Duration>, unwatched: Option<Duration>) -> Running {
    let folder = tempfile::tempdir().unwrap();
    let preview = Preview::new(PreviewOptions {
        browsers: BrowsersOptions {
            folder: folder.path().join("server-browser"),
            // {base}/tools/chrome-headless-shell/{platform}/{version}/{program}
            install: Install::new(executable().ancestors().nth(5).unwrap()),
            setup_command: "vanish browser-setup".to_owned(),
            launcher: None,
            scripts: Vec::new(),
            idle,
        },
        attachments: folder.path().join("attachments"),
        screenshots: folder.path().join("browser-artifacts"),
        unwatched,
        runtime: tokio::runtime::Handle::current(),
    });
    Running { preview, folder }
}

/// Ends a process this test started, as a crash would.
pub fn end(pid: u32) {
    let pid = pid.to_string();
    let ended = if cfg!(windows) {
        std::process::Command::new("taskkill")
            .args(["/F", "/PID", &pid])
            .output()
    } else {
        std::process::Command::new("kill")
            .args(["-9", &pid])
            .output()
    };
    assert!(ended.unwrap().status.success());
}

pub fn caller(session: &str) -> ToolCaller {
    ToolCaller {
        environment_id: EnvironmentId::new("environment-1").unwrap(),
        thread_id: ThreadId::new("thread-1").unwrap(),
        session: session.to_owned(),
        attachments: "thread-1".to_owned(),
    }
}

impl Running {
    /// Calls a tool as the agent of the session.
    pub async fn call(&self, session: &str, tool: &str, input: Value) -> Result<Value, String> {
        let answer = self.preview.tool(&caller(session), tool, input).await;
        let ToolContent::Text(text) = answer.content.last().unwrap() else {
            panic!("{tool} answered with a picture");
        };
        if answer.is_error {
            return Err(text.clone());
        }
        Ok(answer.structured.unwrap_or_else(|| text.clone().into()))
    }

    pub async fn snapshot(&self, session: &str, image: bool) -> ToolAnswer {
        let input = json!({ "includeImage": image });
        self.preview
            .tool(&caller(session), "preview_snapshot", input)
            .await
    }

    /// The value of an expression in the agent's tab.
    pub async fn value(&self, session: &str, expression: &str) -> Value {
        let input = json!({ "expression": expression });
        self.call(session, "preview_evaluate", input).await.unwrap()["value"].clone()
    }

    /// Opens a tab as the user does.
    pub fn open(&self, url: &str) -> PreviewSessionSnapshot {
        let input = json!({ "threadId": "thread-1", "url": url });
        self.preview
            .open(serde_json::from_value(input).unwrap())
            .unwrap()
    }
}

/// The user's side of a tab's stream. It draws every picture at once, unless told to be slow.
pub struct Viewer {
    reader: Reader<ReadHalf<DuplexStream>>,
    writer: Writer<WriteHalf<DuplexStream>>,
    pub said: Vec<FromServer>,
    pub pictures: Vec<Vec<u8>>,
    pub slow: bool,
    pub closed: Option<(u16, String)>,
}

impl Viewer {
    pub async fn new(preview: &Preview, tab: &str) -> Self {
        Self::with(preview, tab, |_| ()).await
    }

    pub async fn with(preview: &Preview, tab: &str, change: impl FnOnce(&mut Open)) -> Self {
        let mut open = Open::parse(&format!("threadId=thread-1&tabId={tab}")).unwrap();
        change(&mut open);
        let (near, far) = tokio::io::duplex(8 * 1024 * 1024);
        let preview = preview.clone();
        tokio::spawn(async move {
            let (_, socket) = ws::accept(far, Compression::Off).await.unwrap();
            preview.watch(&open, socket, std::future::pending()).await;
        });
        let socket = ws::connect(near, "localhost", "/", &[], Compression::Off)
            .await
            .unwrap();
        let (reader, writer) = socket.split();
        Self {
            reader,
            writer,
            said: Vec::new(),
            pictures: Vec::new(),
            slow: false,
            closed: None,
        }
    }

    pub async fn say(&mut self, message: &FromViewer) {
        let text = serde_json::to_string(message).unwrap();
        self.writer.push_text(&text, Compression::Off).unwrap();
        self.writer.flush().await.unwrap();
    }

    /// Takes one message; false when nothing came in time or the stream has ended.
    pub async fn step(&mut self, patience: Duration) -> bool {
        let Ok(next) = tokio::time::timeout(patience, self.reader.next()).await else {
            return false;
        };
        match next {
            Ok(Message::Binary(picture)) => {
                if !picture.is_empty() {
                    self.pictures.push(picture);
                }
                if !self.slow {
                    self.say(&FromViewer::Ack).await;
                }
            }
            Ok(Message::Text(text)) => self.said.push(serde_json::from_str(&text).unwrap()),
            Ok(Message::Close(reason)) => {
                self.closed = reason;
                return false;
            }
            Ok(_) => {}
            Err(_) => return false,
        }
        true
    }

    /// Follows the stream for a while and counts its pictures.
    pub async fn follow(&mut self, time: Duration) -> usize {
        let before = self.pictures.len();
        let end = tokio::time::Instant::now() + time;
        while self
            .step(end.saturating_duration_since(tokio::time::Instant::now()))
            .await
        {}
        self.pictures.len() - before
    }

    /// Waits for a message, one of those that came before too.
    pub async fn until<T>(&mut self, find: impl Fn(&FromServer) -> Option<T>) -> T {
        let mut seen = 0;
        loop {
            if let Some(found) = self.said[seen..].iter().find_map(&find) {
                return found;
            }
            seen = self.said.len();
            assert!(
                self.step(Duration::from_secs(20)).await,
                "the message never came: {:?} {:?}",
                self.said,
                self.closed
            );
        }
    }

    /// Waits for the next picture.
    pub async fn picture(&mut self) -> Vec<u8> {
        let before = self.pictures.len();
        while self.pictures.len() == before {
            assert!(self.step(Duration::from_secs(20)).await, "no picture came");
        }
        self.pictures.last().unwrap().clone()
    }
}

#[derive(Clone)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub delay: Duration,
    /// The body never ends.
    pub endless: bool,
}

impl Reply {
    pub fn html(body: &str) -> Self {
        Self::of("text/html; charset=utf-8", body.as_bytes())
    }

    pub fn of(kind: &str, body: &[u8]) -> Self {
        Self {
            status: 200,
            headers: vec![("content-type".to_owned(), kind.to_owned())],
            body: body.to_vec(),
            delay: Duration::ZERO,
            endless: false,
        }
    }

    pub fn endless(mut self) -> Self {
        self.endless = true;
        self
    }

    pub fn status(mut self, status: u16) -> Self {
        self.status = status;
        self
    }

    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }

    pub fn after(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }
}

pub struct Asked {
    pub method: String,
    pub path: String,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

type Answer = Arc<dyn Fn(&Asked) -> Reply + Send + Sync>;

pub struct Site {
    pub port: u16,
    /// The paths, and `gave up {path}` when the browser left before the end.
    pub asked: Arc<Mutex<Vec<String>>>,
}

impl Site {
    pub async fn new(answer: impl Fn(&Asked) -> Reply + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&asked);
        let answer: Answer = Arc::new(answer);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve(stream, Arc::clone(&answer), Arc::clone(&log)));
            }
        });
        Self { port, asked }
    }

    pub async fn pages(pages: &[(&'static str, &'static str)]) -> Self {
        let pages: HashMap<&str, &str> = pages.iter().copied().collect();
        Self::new(move |asked| match pages.get(asked.path.as_str()) {
            Some(body) => Reply::html(body),
            None => Reply::html("nothing here").status(404),
        })
        .await
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    /// The same server under another name, which is another site to the browser.
    pub fn other(&self, path: &str) -> String {
        format!("http://localhost:{}{path}", self.port)
    }
}

async fn serve(stream: TcpStream, answer: Answer, log: Arc<Mutex<Vec<String>>>) -> Option<()> {
    let mut stream = BufReader::new(stream);
    loop {
        let mut line = String::new();
        if stream.read_line(&mut line).await.ok()? == 0 {
            return None;
        }
        let mut words = line.split_whitespace();
        let method = words.next()?.to_owned();
        let path = words.next()?.to_owned();
        let mut headers = HashMap::new();
        loop {
            let mut line = String::new();
            stream.read_line(&mut line).await.ok()?;
            let Some((name, value)) = line.trim().split_once(':') else {
                break;
            };
            headers.insert(name.to_lowercase(), value.trim().to_owned());
        }
        let length = headers
            .get("content-length")
            .and_then(|length| length.parse().ok())
            .unwrap_or(0);
        let mut body = vec![0; length];
        stream.read_exact(&mut body).await.ok()?;
        let asked = Asked {
            method,
            path,
            headers,
            body,
        };
        log.lock().unwrap().push(asked.path.clone());
        let reply = answer(&asked);
        tokio::time::sleep(reply.delay).await;
        let reason = match reply.status {
            302 => "Found",
            404 => "Not Found",
            500 => "Internal Server Error",
            _ => "OK",
        };
        let mut head = format!("HTTP/1.1 {} {reason}\r\n", reply.status);
        for (name, value) in &reply.headers {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        if reply.endless {
            head.push_str("connection: close\r\n\r\n");
            stream.write_all(head.as_bytes()).await.ok()?;
            while stream.write_all(&reply.body).await.is_ok() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            log.lock().unwrap().push(format!("gave up {}", asked.path));
            return None;
        }
        head.push_str(&format!("content-length: {}\r\n\r\n", reply.body.len()));
        stream.write_all(head.as_bytes()).await.ok()?;
        stream.write_all(&reply.body).await.ok()?;
    }
}
