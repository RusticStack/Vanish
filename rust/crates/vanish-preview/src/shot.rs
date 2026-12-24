//! Pictures of pages that agents write into a chat. They are drawn by a browser apart from the
//! tabs, whose requests all go through a proxy that reaches public addresses only.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Value, json};
use tokio::sync::{Semaphore, oneshot};

use crate::browsers::{BrowserError, Browsers};
use crate::cdp::{CdpError, Connection, Events, Ignored, Session};
use crate::launch::Process;
use crate::proxy::{self, Proxy};
use crate::text::graphemes;

const AT_ONCE: usize = 2;
const IDLE: Duration = Duration::from_secs(30);
const VIEWPORT_HEIGHT: u32 = 800;
const LONGEST: u32 = 4_000;
const WIDEST: u32 = 4_000;
const MESSAGES: usize = 20;
const MESSAGE_LENGTH: usize = 500;

/// A name that only the browser itself resolves, and one it trusts as it does https: some of what a
/// page can use needs that. The page is given to the browser when it asks for this address.
const ORIGIN: &str = "http://vanish-page.localhost/";
const PAGE: &str = "http://vanish-page.localhost/page.html";
const PAGE_NAME: &str = "page.html";

/// Beside those of every browser. A page has no use for WebRTC, which would go around the proxy,
/// nor for windows. The first proxy is for what belongs to no page: it leads nowhere.
const SWITCHES: [&str; 4] = [
    "--proxy-server=socks5://127.0.0.1:9",
    "--proxy-bypass-list=<-loopback>",
    "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
    "--block-new-web-contents",
];
const NO_WEBRTC: &str = "delete window.RTCPeerConnection; delete window.webkitRTCPeerConnection;";

/// Fonts, and two frames for a layout that comes late.
const SETTLED: &str = "document.fonts.ready.then(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve(true)))))";
/// For a page that was stopped while it loaded: the promise of its fonts may never come true.
const STOPPED: &str = "new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve(document.fonts.status === 'loading' ? document.fonts.ready.then(() => true) : true))))";
/// `scrollHeight` is at least the height of the window; a shorter page has the box of its root.
const HEIGHT: &str = "(() => { const root = document.documentElement; return root.scrollHeight > root.clientHeight ? root.scrollHeight : root.getBoundingClientRect().height; })()";

/// What to draw.
#[derive(Debug, Clone)]
pub struct PageShot {
    pub html: String,
    /// In CSS pixels, like every size here.
    pub width: u32,
    /// Pixels of the picture for each CSS pixel.
    pub scale: f64,
    /// The rest of a longer page is left out. At most 4,000.
    pub max_height: u32,
    /// Without the white that lies behind every page.
    pub transparent: bool,
    /// What the page finds after the `#` of its address.
    pub fragment: String,
    /// How long it may take, with the wait for other pictures and without an installation.
    pub limit: Duration,
    /// Whether to install the browser when it is not there yet.
    pub install: bool,
}

#[derive(Debug, Clone)]
pub struct PagePicture {
    pub png: Vec<u8>,
    pub width: u32,
    pub content_height: u32,
    pub captured_height: u32,
    pub console: Vec<PageMessage>,
}

/// What a page wrote to its console, or an error it did not catch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageMessage {
    /// `log`, `info`, `warning` or `error`.
    pub level: &'static str,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PictureError {
    #[error("The browser is not installed yet.")]
    NotInstalled,
    #[error(transparent)]
    Browser(#[from] BrowserError),
    #[error("The browser could not draw the page: {0}")]
    Page(String),
    #[error("The page did not finish loading within {} seconds.", .0.as_secs())]
    Late(Duration),
}

impl From<CdpError> for PictureError {
    fn from(error: CdpError) -> Self {
        Self::Page(error.to_string())
    }
}

pub(crate) struct Shots {
    turns: Semaphore,
    /// Held while the process starts and ends.
    process: tokio::sync::Mutex<Option<Process>>,
    /// Counts the pictures, so that an old timer ends nothing.
    uses: AtomicU64,
    idle: Duration,
}

impl Shots {
    pub(crate) fn new(idle: Option<Duration>) -> Arc<Self> {
        Arc::new(Self {
            turns: Semaphore::new(AT_ONCE),
            process: tokio::sync::Mutex::default(),
            uses: AtomicU64::new(0),
            idle: idle.unwrap_or(IDLE),
        })
    }

    pub(crate) async fn picture(
        self: &Arc<Self>,
        browsers: &Browsers,
        shot: &PageShot,
    ) -> Result<PagePicture, PictureError> {
        if shot.install {
            let executable = browsers.install().executable().await;
            executable.map_err(BrowserError::from)?;
        } else if browsers.install().installed().is_none() {
            return Err(PictureError::NotInstalled);
        }
        let work = async {
            let _turn = self
                .turns
                .acquire()
                .await
                .map_err(|_| BrowserError::Closed)?;
            self.uses.fetch_add(1, Ordering::AcqRel);
            let connection = self.running(browsers).await?;
            draw(&connection, shot).await
        };
        let outcome = tokio::time::timeout(shot.limit, work).await;
        self.rest_later();
        outcome.unwrap_or(Err(PictureError::Late(shot.limit)))
    }

    /// The browser, started when there is none. A start goes on when a picture stops waiting for
    /// it: the next one finds it ready.
    async fn running(self: &Arc<Self>, browsers: &Browsers) -> Result<Connection, BrowserError> {
        let (shots, browsers) = (Arc::clone(self), browsers.clone());
        let started = tokio::spawn(async move {
            let mut kept = shots.process.lock().await;
            if let Some(process) = &*kept
                && !process.connection.is_closed()
            {
                return Ok(process.connection.clone());
            }
            if let Some(ended) = kept.take() {
                ended.close().await;
            }
            let process = browsers.apart(&SWITCHES).await?;
            let connection = process.connection.clone();
            *kept = Some(process);
            Ok(connection)
        });
        started.await.unwrap_or(Err(BrowserError::Closed))
    }

    fn rest_later(self: &Arc<Self>) {
        let shots = Arc::clone(self);
        let uses = self.uses.load(Ordering::Acquire);
        tokio::spawn(async move {
            tokio::time::sleep(shots.idle).await;
            let mut kept = shots.process.lock().await;
            let unused = shots.turns.available_permits() == AT_ONCE
                && shots.uses.load(Ordering::Acquire) == uses;
            if unused && let Some(process) = kept.take() {
                process.close().await;
            }
        });
    }

    pub(crate) fn pid(&self) -> Option<u32> {
        self.process.try_lock().ok()?.as_ref()?.pid()
    }

    /// Ends the browser. No other picture is drawn.
    pub(crate) async fn close(&self) {
        self.turns.close();
        if let Some(process) = self.process.lock().await.take() {
            process.close().await;
        }
    }
}

/// A context for one picture. Its page ends with it, however the picture ends.
struct Context {
    root: Session,
    id: String,
    page: Option<Session>,
    frames: Sessions,
    proxy: Proxy,
}

impl Drop for Context {
    fn drop(&mut self) {
        if let Some(page) = &self.page {
            page.end(&CdpError::Closed);
        }
        for frame in lock(&self.frames).drain(..) {
            frame.end(&CdpError::Closed);
        }
        self.root.post(
            "Target.disposeBrowserContext",
            json!({ "browserContextId": self.id }),
        );
    }
}

impl Context {
    async fn new(connection: &Connection) -> Result<Self, PictureError> {
        #[derive(Deserialize)]
        struct Created {
            #[serde(rename = "browserContextId")]
            id: String,
        }
        let proxy = Proxy::start(proxy::is_public)
            .await
            .map_err(|error| PictureError::Page(error.to_string()))?;
        let root = connection.root();
        let created: Created = root
            .call(
                "Target.createBrowserContext",
                json!({
                    "disposeOnDetach": true,
                    "proxyServer": format!("socks5://127.0.0.1:{}", proxy.port()),
                    // This computer's own addresses would go around it.
                    "proxyBypassList": "<-loopback>",
                }),
            )
            .await?;
        let context = Self {
            root,
            id: created.id,
            page: None,
            frames: Sessions::default(),
            proxy,
        };
        let refused = json!({ "behavior": "deny", "browserContextId": context.id });
        let downloads = context
            .root
            .call::<Ignored>("Browser.setDownloadBehavior", refused);
        downloads.await?;
        Ok(context)
    }

    /// Opens an empty page. Its first frame has its id.
    async fn page(&mut self) -> Result<(Session, String), PictureError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Target {
            target_id: String,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Attached {
            session_id: String,
        }
        let blank = json!({ "url": "about:blank", "browserContextId": self.id });
        let target: Target = self.root.call("Target.createTarget", blank).await?;
        let attach = json!({ "targetId": target.target_id, "flatten": true });
        let attached: Attached = self.root.call("Target.attachToTarget", attach).await?;
        let page = self.root.connection().session(&attached.session_id);
        self.page = Some(page.clone());
        Ok((page, target.target_id))
    }
}

async fn draw(connection: &Connection, shot: &PageShot) -> Result<PagePicture, PictureError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Opened {
        error_text: Option<String>,
    }
    #[derive(Deserialize)]
    struct Evaluated {
        result: Measured,
    }
    #[derive(Deserialize)]
    struct Measured {
        value: f64,
    }
    #[derive(Deserialize)]
    struct Drawn {
        data: String,
    }
    let width = shot.width.clamp(1, WIDEST);
    let mut context = Context::new(connection).await?;
    let (page, frame) = context.page().await?;
    let (loaded, loading) = oneshot::channel();
    let watcher = Arc::new(Watcher {
        page: page.clone(),
        frame,
        body: BASE64_STANDARD.encode(&shot.html),
        given: AtomicBool::new(false),
        refused: AtomicBool::new(false),
        loaded: Mutex::new(Some(loaded)),
        console: Mutex::default(),
        frames: Frames {
            session: page.clone(),
            all: Arc::clone(&context.frames),
        },
    });
    page.listen(Arc::clone(&watcher) as Arc<dyn Events>);

    let mut ready = Vec::new();
    let mut prepare = |method, params| ready.push(page.call::<Ignored>(method, params));
    prepare("Page.enable", json!({}));
    prepare("Runtime.enable", json!({}));
    prepare("Log.enable", json!({}));
    prepare(
        "Emulation.setEmulatedMedia",
        json!({ "features": [{ "name": "prefers-color-scheme", "value": "dark" }] }),
    );
    prepare(
        "Page.addScriptToEvaluateOnNewDocument",
        json!({ "source": NO_WEBRTC, "runImmediately": true }),
    );
    prepare("Target.setAutoAttach", auto_attach());
    // The page itself, and every document: the first frame stays on the page.
    prepare(
        "Fetch.enable",
        json!({ "patterns": [
            { "urlPattern": format!("{ORIGIN}*") },
            { "urlPattern": "*", "resourceType": "Document" },
        ] }),
    );
    prepare(
        "Emulation.setDeviceMetricsOverride",
        json!({
            "width": width,
            "height": VIEWPORT_HEIGHT,
            "deviceScaleFactor": shot.scale.clamp(0.5, 4.0),
            "mobile": false,
        }),
    );
    if shot.transparent {
        prepare(
            "Emulation.setDefaultBackgroundColorOverride",
            json!({ "color": { "r": 0, "g": 0, "b": 0, "a": 0 } }),
        );
    }
    for answer in ready {
        answer.await?;
    }

    let address = match shot.fragment.trim_start_matches('#') {
        "" => Cow::Borrowed(PAGE),
        fragment => format!("{PAGE}#{fragment}").into(),
    };
    let opened: Opened = page
        .call("Page.navigate", json!({ "url": address }))
        .await?;
    if let Some(error) = opened.error_text {
        return Err(PictureError::Page(error));
    }
    loading.await.map_err(|_| CdpError::Crashed)?;
    let stopped = watcher.refused.load(Ordering::Relaxed);
    let settled = if stopped { STOPPED } else { SETTLED };
    let settled = json!({ "expression": settled, "awaitPromise": true });
    page.call::<Ignored>("Runtime.evaluate", settled).await?;
    let height = json!({ "expression": HEIGHT, "returnByValue": true });
    let height: Evaluated = page.call("Runtime.evaluate", height).await?;
    // A page has no negative height and none that a number of 32 bits cannot hold.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let content_height = height.result.value.ceil() as u32;
    let captured_height = content_height.clamp(1, shot.max_height.clamp(1, LONGEST));
    let drawn: Drawn = page
        .call(
            "Page.captureScreenshot",
            json!({
                "format": "png",
                "captureBeyondViewport": true,
                "clip": { "x": 0, "y": 0, "width": width, "height": captured_height, "scale": 1 },
            }),
        )
        .await?;
    let png = BASE64_STANDARD
        .decode(drawn.data)
        .map_err(|error| PictureError::Page(error.to_string()))?;
    let mut console = watcher.console().finish();
    for (host, address) in context.proxy.fake_hosts() {
        console.push(PageMessage {
            level: "warning",
            text: clipped(&format!("DNS returned blocked 198.18.0.0/15 addresses, which may come from Clash or Mihomo fake-IP DNS. Inline the resource, add its host to fake-ip-filter, or switch DNS to redir-host. Affected host: {host} ({address})")),
        });
    }
    Ok(PagePicture {
        png,
        width,
        content_height,
        captured_height,
        console,
    })
}

/// Gives the page to the browser and hears what happens in it.
struct Watcher {
    page: Session,
    frame: String,
    body: String,
    /// The browser has the page. What loaded before was the empty one.
    given: AtomicBool,
    /// It wanted to leave before it was loaded, and then no longer tells that it is.
    refused: AtomicBool,
    loaded: Mutex<Option<oneshot::Sender<()>>>,
    console: Mutex<Console>,
    frames: Frames,
}

type Sessions = Arc<Mutex<Vec<Session>>>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn auto_attach() -> Value {
    json!({ "autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true })
}

/// Takes WebRTC from the frames that have a process of their own, before their first script.
struct Frames {
    session: Session,
    /// Those of the whole page.
    all: Sessions,
}

impl Events for Frames {
    fn event(&self, method: &str, params: &RawValue) {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Attached {
            session_id: String,
            target_info: Target,
        }
        #[derive(Deserialize)]
        struct Target {
            #[serde(rename = "type")]
            kind: String,
        }
        if method != "Target.attachedToTarget" {
            return;
        }
        let attached: Attached = match serde_json::from_str(params.get()) {
            Ok(attached) => attached,
            Err(error) => {
                tracing::warn!(%error, "a frame of a page's picture is unreadable");
                return;
            }
        };
        let session = self.session.connection().session(&attached.session_id);
        if attached.target_info.kind == "iframe" {
            session.listen(Arc::new(Self {
                session: session.clone(),
                all: Arc::clone(&self.all),
            }));
            lock(&self.all).push(session.clone());
            session.post("Page.enable", json!({}));
            session.post(
                "Page.addScriptToEvaluateOnNewDocument",
                json!({ "source": NO_WEBRTC, "runImmediately": true }),
            );
            session.post("Target.setAutoAttach", auto_attach());
        }
        session.post("Runtime.runIfWaitingForDebugger", json!({}));
    }
}

#[derive(Default)]
struct Console {
    messages: Vec<PageMessage>,
    left_out: usize,
}

impl Console {
    fn push(&mut self, level: &'static str, text: &str) {
        if self.messages.len() >= MESSAGES {
            self.left_out += 1;
            return;
        }
        let text = clipped(&text.replace(PAGE, PAGE_NAME));
        self.messages.push(PageMessage { level, text });
    }

    fn finish(&mut self) -> Vec<PageMessage> {
        let mut messages = std::mem::take(&mut self.messages);
        if self.left_out > 0 {
            messages.push(PageMessage {
                level: "warning",
                text: format!("{} more console messages were omitted.", self.left_out),
            });
        }
        messages
    }
}

fn clipped(text: &str) -> String {
    let start = graphemes(text, MESSAGE_LENGTH);
    if start.len() == text.len() {
        text.to_owned()
    } else {
        format!("{start}…")
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Paused {
    request_id: String,
    request: Request,
    frame_id: Option<String>,
    resource_type: Option<String>,
}

#[derive(Deserialize)]
struct Request {
    url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stopped {
    frame_id: String,
}

#[derive(Deserialize)]
struct Logged {
    #[serde(rename = "type")]
    kind: String,
    args: Vec<Remote>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Thrown {
    exception_details: Details,
}

#[derive(Deserialize)]
struct Details {
    text: String,
    exception: Option<Remote>,
}

#[derive(Deserialize)]
struct Entered {
    entry: Entry,
}

#[derive(Deserialize)]
struct Entry {
    level: String,
    text: String,
    url: Option<String>,
}

/// A value of the page as the browser describes it.
#[derive(Deserialize)]
struct Remote {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    value: Option<Value>,
    description: Option<String>,
}

impl Remote {
    fn text(&self) -> String {
        match (&self.value, &self.description) {
            (Some(Value::String(text)), _) | (_, Some(text)) => text.clone(),
            (Some(value), None) => value.to_string(),
            // `null` comes as an object with nothing.
            (None, None) if self.kind == "object" => "null".to_owned(),
            (None, None) => self.kind.clone(),
        }
    }
}

impl Watcher {
    fn console(&self) -> MutexGuard<'_, Console> {
        lock(&self.console)
    }

    fn loaded(&self) -> Option<oneshot::Sender<()>> {
        lock(&self.loaded).take()
    }

    fn is_loaded(&self) {
        if let Some(loaded) = self.loaded() {
            // The picture may have been given up.
            let _ = loaded.send(());
        }
    }

    fn paused(&self, paused: &Paused) {
        let url = paused.request.url.split('#').next().unwrap_or_default();
        let document = paused.resource_type.as_deref() == Some("Document");
        let first = document && paused.frame_id.as_deref() == Some(&self.frame);
        // Once: a page that asks for itself again and again would fill the memory.
        if first && url == PAGE && !self.given.swap(true, Ordering::Relaxed) {
            self.page.post(
                "Fetch.fulfillRequest",
                json!({
                    "requestId": paused.request_id,
                    "responseCode": 200,
                    "responseHeaders": [
                        { "name": "Content-Type", "value": "text/html; charset=utf-8" },
                    ],
                    "body": self.body,
                }),
            );
            return;
        }
        // Other sites may be shown in frames of the page.
        if document && !first && !url.starts_with(ORIGIN) {
            let go_on = json!({ "requestId": paused.request_id });
            self.page.post("Fetch.continueRequest", go_on);
        } else {
            // The first frame stays on the page; any other reason would show it an error page.
            let reason = if first {
                self.refused.store(true, Ordering::Relaxed);
                self.console().push(
                    "warning",
                    &format!("The page stays where it is. It wanted to go to {url}"),
                );
                "Aborted"
            } else {
                "AccessDenied"
            };
            self.page.post(
                "Fetch.failRequest",
                json!({ "requestId": paused.request_id, "errorReason": reason }),
            );
        }
    }
}

impl Events for Watcher {
    fn event(&self, method: &str, given: &RawValue) {
        let params = given.get();
        let read = match method {
            "Page.loadEventFired" => {
                if self.given.load(Ordering::Relaxed) {
                    self.is_loaded();
                }
                Ok(())
            }
            "Page.frameStoppedLoading" => serde_json::from_str(params).map(|stopped: Stopped| {
                if stopped.frame_id == self.frame && self.refused.load(Ordering::Relaxed) {
                    self.is_loaded();
                }
            }),
            "Inspector.targetCrashed" => {
                self.page.end(&CdpError::Crashed);
                drop(self.loaded());
                Ok(())
            }
            "Target.attachedToTarget" => {
                self.frames.event(method, given);
                Ok(())
            }
            "Fetch.requestPaused" => {
                serde_json::from_str(params).map(|paused| self.paused(&paused))
            }
            "Runtime.consoleAPICalled" => serde_json::from_str(params).map(|logged: Logged| {
                if let Some(level) = level(&logged.kind) {
                    // `console.dir` shows a value as it is, never as a format.
                    let text = if logged.kind == "dir" {
                        joined(logged.args.iter().map(Remote::text))
                    } else {
                        formatted(&logged.args)
                    };
                    self.console().push(level, &text);
                }
            }),
            "Runtime.exceptionThrown" => serde_json::from_str(params).map(|thrown: Thrown| {
                let Details { text, exception } = thrown.exception_details;
                let text = match exception {
                    Some(Remote {
                        description: Some(description),
                        ..
                    }) => description,
                    // A thrown text or number has no description.
                    Some(value) => format!("{text} {}", value.text()),
                    None => text,
                };
                self.console().push("error", &text);
            }),
            "Log.entryAdded" => serde_json::from_str(params).map(|Entered { entry }| {
                let level = match entry.level.as_str() {
                    "error" => "error",
                    "warning" => "warning",
                    _ => return,
                };
                let text = joined([entry.text].into_iter().chain(entry.url));
                self.console().push(level, &text);
            }),
            _ => Ok(()),
        };
        if let Err(error) = read {
            tracing::warn!(method, %error, "an event of a page's picture is unreadable");
        }
    }
}

fn level(kind: &str) -> Option<&'static str> {
    Some(match kind {
        // A label comes with its count or time already in it.
        "log" | "debug" | "dir" | "dirxml" | "table" | "trace" | "count" | "timeEnd" => "log",
        "info" => "info",
        "warning" => "warning",
        "error" | "assert" => "error",
        _ => return None,
    })
}

fn joined(texts: impl IntoIterator<Item = String>) -> String {
    texts.into_iter().collect::<Vec<_>>().join(" ")
}

enum Piece {
    Text(String),
    Placeholder(char),
}

fn pieces(format: &str) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut rest = format;
    let mut from = 0;
    while let Some(at) = rest.get(from..).and_then(|rest| rest.find('%')) {
        let at = from + at;
        let after = rest.get(at + 1..).unwrap_or_default();
        let Some(code) = after
            .chars()
            .next()
            .filter(|code| "%sdifoOc".contains(*code))
        else {
            from = at + 1;
            continue;
        };
        pieces.push(Piece::Text(rest.get(..at).unwrap_or_default().to_owned()));
        pieces.push(Piece::Placeholder(code));
        rest = after.get(1..).unwrap_or_default();
        from = 0;
    }
    pieces.push(Piece::Text(rest.to_owned()));
    pieces
}

/// The browser sends a format and its values apart. `%c` only colors the text.
fn formatted(args: &[Remote]) -> String {
    let Some((first, values)) = args
        .split_first()
        .filter(|(first, _)| first.kind == "string")
    else {
        return joined(args.iter().map(Remote::text));
    };
    let mut values = values.iter();
    let mut text = String::new();
    let mut left: VecDeque<Piece> = pieces(&first.text()).into();
    while let Some(piece) = left.pop_front() {
        let code = match piece {
            Piece::Text(piece) => {
                text.push_str(&piece);
                continue;
            }
            Piece::Placeholder('%') => {
                text.push('%');
                continue;
            }
            Piece::Placeholder(code) => code,
        };
        match (code, values.next()) {
            (code, None) => {
                text.push('%');
                text.push(code);
            }
            ('c', Some(_)) => {}
            // A text can have placeholders of its own.
            ('s', Some(value)) => {
                for nested in pieces(&value.text()).into_iter().rev() {
                    left.push_front(nested);
                }
            }
            (_, Some(value)) => text.push_str(&value.text()),
        }
    }
    joined([text].into_iter().chain(values.map(Remote::text)))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn logged(args: Value) -> String {
        formatted(&serde_json::from_value::<Vec<Remote>>(args).unwrap())
    }

    #[test]
    fn the_console_reads_as_in_a_browser() {
        let text = |text: &str| json!({ "type": "string", "value": text });
        let one = json!({ "type": "number", "value": 1, "description": "1" });
        assert_eq!(
            logged(json!([
                text("%cred%c %s of 100%%, %d left"),
                text("color: red"),
                text(""),
                text("50"),
                one,
                text("more")
            ])),
            "red 50 of 100%, 1 left more"
        );
        assert_eq!(logged(json!([text("%s"), text("a %d"), one])), "a 1");
        assert_eq!(logged(json!([text("%s and %s"), text("a")])), "a and %s");
        assert_eq!(logged(json!([one, text("%s")])), "1 %s");
        assert_eq!(logged(json!([text("%x 5% %d%"), one])), "%x 5% 1%");
        assert_eq!(
            logged(
                json!([{ "type": "undefined" }, { "type": "object", "subtype": "null", "value": null }, { "type": "object", "description": "Object" }])
            ),
            "undefined null Object"
        );
    }

    #[test]
    fn a_console_that_never_stops_is_cut() {
        let mut console = Console::default();
        for _ in 0..MESSAGES + 3 {
            console.push("log", &format!("at {PAGE}:1 {}", "x".repeat(600)));
        }
        let messages = console.finish();
        assert_eq!(messages.len(), MESSAGES + 1);
        assert!(messages[0].text.starts_with("at page.html:1 x"));
        assert_eq!(messages[0].text.chars().count(), MESSAGE_LENGTH + 1);
        assert_eq!(
            messages[MESSAGES].text,
            "3 more console messages were omitted."
        );
    }
}
