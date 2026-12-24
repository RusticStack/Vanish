//! The connection of a shown tab: a WebSocket of its own, so that pictures never hold up the
//! chats. It ends with the view.

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use vanish_contracts::PreviewStreamHostSetup;
use vanish_preview_wire::stream::{
    CLOSE_GONE, CLOSE_HOST_SETUP, CLOSE_RECONNECT, CLOSE_UNAVAILABLE, FromServer, FromViewer, Open,
};
use vanish_rpc::ws::{self, Compression, HandshakeError, Message, Reader, WebSocket, Writer};

use super::decode::{Picture, decode};
use super::tab::{Layout, Link, Shared};
use crate::client::{Job, submit};
use crate::core::{Core, Task};
use crate::mode::Mode;
use crate::shell_sync::session_after;
use crate::{Client, ServerTarget, http};

const OPEN_TIMEOUT: Duration = Duration::from_secs(15);
const QUALITY: u32 = 70;
const RETRY: Duration = Duration::from_millis(500);
const MAX_RETRY: Duration = Duration::from_secs(10);
/// Refused in a row until the user is told.
const REFUSALS: u32 = 3;
/// Larger than any picture of the server.
const MAX_MESSAGE: usize = 64 * 1024 * 1024;
/// Moves and wheel turns within this time go out as one.
const INPUT_EVERY: Duration = Duration::from_millis(8);
/// The page follows a view that is dragged larger at this pace.
const RESIZE_EVERY: Duration = Duration::from_millis(150);
/// More or fewer pixels restart the pictures, so they wait until the size stays.
const CAP_SETTLES: Duration = Duration::from_millis(300);
/// A view that became only a little smaller keeps its pixels.
const CAP_SHRINKS: f64 = 0.85;
/// A new viewer gets a picture within seconds; after this the browser does not draw.
const NO_PICTURE: Duration = Duration::from_secs(10);

/// Reaches the client thread for as long as the client runs.
pub(super) struct Handle {
    jobs: mpsc::Sender<Job>,
    ids: Arc<AtomicU64>,
}

/// The connection; dropping this ends it.
pub(super) struct Running {
    id: u64,
    jobs: mpsc::Sender<Job>,
}

impl Drop for Running {
    fn drop(&mut self) {
        let id = self.id;
        submit(
            &self.jobs,
            Box::new(move |core| {
                core.with(|state| state.feeds.remove(&id));
            }),
        );
    }
}

impl Handle {
    pub fn new(client: &Client) -> Self {
        Self {
            jobs: client.jobs(),
            ids: client.feed_ids(),
        }
    }

    pub fn follow(&self, shared: Arc<Shared>) -> Running {
        let id = self.ids.fetch_add(1, Ordering::Relaxed) + 1;
        let server = shared.server.clone();
        submit(
            &self.jobs,
            Box::new(move |core| {
                let task = Task::spawn(follow(core.clone(), shared));
                core.with(|state| state.feeds.insert(id, (server, task)));
            }),
        );
        Running {
            id,
            jobs: self.jobs.clone(),
        }
    }
}

enum End {
    /// There is nothing to connect to; the link says why.
    Over(Link),
    /// The page was replaced: connect at once.
    Again,
    Refused,
    Lost,
}

async fn follow(core: Rc<Core>, shared: Arc<Shared>) {
    // The connection before this one may have said something after the view turned from it.
    shared.disconnected();
    let Some(mut sessions) =
        core.with(|state| Some(state.servers.get(&shared.server)?.session.subscribe()))
    else {
        shared.change(|inner| inner.state.link = Link::Gone);
        return;
    };
    let mut layout = shared.layout.subscribe();
    let mut failures = 0;
    let mut refusals = 0;
    // The size of the view decides how large the pictures are from the first one on.
    if layout.wait_for(Option::is_some).await.is_err() {
        return;
    }
    loop {
        // The server is away; its own connection hears first when it is back.
        let Some(session) = session_after(&mut sessions, 0).await else {
            return;
        };
        let generation = session.generation;
        drop(session);
        let Some(target) =
            core.with(|state| Some(state.servers.get(&shared.server)?.target.clone()))
        else {
            return;
        };
        let end = tokio::select! {
            end = connect(&core, &shared, &target, &mut failures) => end,
            gone = sessions.wait_for(|session| {
                session.as_ref().is_none_or(|session| session.generation != generation)
            }) => {
                if gone.is_err() {
                    return;
                }
                End::Again
            }
        };
        match end {
            End::Over(link) => {
                shared.disconnected();
                shared.change(|inner| inner.state.link = link);
                return;
            }
            End::Again => (failures, refusals) = (0, 0),
            End::Lost => refusals = 0,
            End::Refused => {
                refusals += 1;
                if refusals >= REFUSALS {
                    let told = "The server refused the connection to its browser.";
                    shared.disconnected();
                    shared.change(|inner| inner.state.link = Link::Unavailable(told.to_owned()));
                    return;
                }
            }
        }
        shared.disconnected();
        if !matches!(end, End::Again) {
            tokio::time::sleep((RETRY * 2_u32.pow(failures.min(8))).min(MAX_RETRY)).await;
            failures += 1;
        }
    }
}

fn wanted(core: &Core) -> bool {
    core.mode.borrow().is_foreground()
}

async fn connect(core: &Core, shared: &Shared, target: &ServerTarget, failures: &mut u32) -> End {
    let Some(layout) = *shared.layout.borrow() else {
        return End::Lost;
    };
    let paused = !wanted(core);
    let open = Open {
        thread_id: shared.thread.to_string(),
        tab_id: shared.tab.clone(),
        max_width: layout.cap.0,
        max_height: layout.cap.1,
        quality: QUALITY,
        interactive: true,
        paused,
    };
    let opened = tokio::time::timeout(OPEN_TIMEOUT, upgrade(target, &open.path())).await;
    let socket = match opened {
        Ok(Ok(socket)) => socket,
        Ok(Err(HandshakeError::Refused { .. })) => return End::Refused,
        Ok(Err(_)) | Err(_) => return End::Lost,
    };
    let (reader, writer) = socket.max_message_bytes(MAX_MESSAGE).split();
    shared.change(|inner| inner.state.link = Link::Live);
    Viewer {
        shared,
        writer,
        paused,
        cap: layout.cap,
        size: None,
        caps: false,
        decoding: None,
        waiting: None,
        setup: None,
        unavailable: None,
        resize_at: None,
        cap_at: None,
        input_waits: false,
        input_at: Instant::now(),
        picture_by: None,
        failures,
    }
    .run(reader, core.mode.subscribe())
    .await
}

async fn upgrade(
    target: &ServerTarget,
    path: &str,
) -> Result<WebSocket<TcpStream>, HandshakeError> {
    let authority = http::authority(&target.url).ok_or(HandshakeError::Invalid(
        "the server's address is not understood",
    ))?;
    let stream = crate::reach::connect(authority, target.reach).await?;
    stream.set_nodelay(true)?;
    let (name, value) = crate::connection::APP_HEADER;
    let mut headers = target.credential_headers();
    headers.push((name.to_owned(), value.to_owned()));
    ws::connect(stream, authority, path, &headers, Compression::Off).await
}

struct Viewer<'a, W> {
    shared: &'a Shared,
    writer: Writer<W>,
    /// The server sends no pictures: nobody sees them.
    paused: bool,
    /// The most pixels the server was told.
    cap: (u32, u32),
    /// The size of the view the page was told.
    size: Option<(f64, f64)>,
    /// The server takes another `cap` without a new connection.
    caps: bool,
    decoding: Option<JoinHandle<Option<Picture>>>,
    /// The picture after the one that is decoded; an older one is not worth it.
    waiting: Option<Vec<u8>>,
    setup: Option<PreviewStreamHostSetup>,
    unavailable: Option<String>,
    resize_at: Option<Instant>,
    cap_at: Option<Instant>,
    /// Input waits to go out, which it may from `input_at` on.
    input_waits: bool,
    input_at: Instant,
    /// Without a picture until then the browser does not draw.
    picture_by: Option<Instant>,
    /// Attempts since the last connection that worked.
    failures: &'a mut u32,
}

async fn at(time: Option<Instant>) {
    match time {
        Some(time) => tokio::time::sleep_until(time).await,
        None => std::future::pending().await,
    }
}

impl<W: AsyncWrite + Unpin> Viewer<'_, W> {
    async fn run<R: AsyncRead + Unpin>(
        mut self,
        mut reader: Reader<R>,
        mut mode: watch::Receiver<Mode>,
    ) -> End {
        let mut layout = self.shared.layout.subscribe();
        self.expect_picture();
        loop {
            let sent = tokio::select! {
                message = reader.next() => match message {
                    Ok(message) => match self.receive(message).await {
                        Ok(None) => Ok(()),
                        Ok(Some(end)) => return end,
                        Err(error) => Err(error),
                    },
                    Err(_) => return End::Lost,
                },
                () = self.shared.out.notified(), if !self.input_waits => {
                    self.input_waits = true;
                    Ok(())
                }
                () = tokio::time::sleep_until(self.input_at), if self.input_waits => {
                    self.send_input().await
                }
                picture = decoded(&mut self.decoding) => self.show(picture).await,
                changed = mode.changed() => {
                    if changed.is_err() {
                        return End::Lost;
                    }
                    let paused = !mode.borrow_and_update().is_foreground();
                    self.pause(paused).await
                }
                changed = layout.changed() => {
                    if changed.is_err() {
                        return End::Lost;
                    }
                    layout.borrow_and_update();
                    let now = Instant::now();
                    self.resize_at.get_or_insert(now + RESIZE_EVERY);
                    self.cap_at = Some(now + CAP_SETTLES);
                    Ok(())
                }
                () = at(self.resize_at) => {
                    self.resize_at = None;
                    self.send_size().await
                }
                () = at(self.cap_at) => {
                    self.cap_at = None;
                    match self.send_cap().await {
                        Ok(true) => Ok(()),
                        Ok(false) => return End::Again,
                        Err(error) => Err(error),
                    }
                }
                () = at(self.picture_by) => {
                    self.picture_by = None;
                    self.shared.change(|inner| inner.state.stalled = true);
                    Ok(())
                }
            };
            if sent.is_err() {
                return End::Lost;
            }
        }
    }

    fn expect_picture(&mut self) {
        let drawn = self.shared.lock().picture.is_some();
        self.picture_by = (!self.paused && !drawn).then(|| Instant::now() + NO_PICTURE);
    }

    async fn send(&mut self, message: &FromViewer) -> std::io::Result<()> {
        let text = serde_json::to_string(message)?;
        self.writer.push_text(&text, Compression::Off)?;
        self.writer.flush().await
    }

    async fn send_input(&mut self) -> std::io::Result<()> {
        let waiting = std::mem::take(&mut self.shared.lock().outgoing);
        for message in &waiting {
            let text = serde_json::to_string(message)?;
            self.writer.push_text(&text, Compression::Off)?;
        }
        self.input_waits = false;
        self.input_at = Instant::now() + INPUT_EVERY;
        self.writer.flush().await
    }

    async fn pause(&mut self, paused: bool) -> std::io::Result<()> {
        if paused == self.paused {
            return Ok(());
        }
        self.paused = paused;
        self.expect_picture();
        self.send(if paused {
            &FromViewer::Pause
        } else {
            &FromViewer::Resume
        })
        .await
    }

    fn layout(&self) -> Option<Layout> {
        *self.shared.layout.borrow()
    }

    async fn send_size(&mut self) -> std::io::Result<()> {
        let Some(layout) = self.layout() else {
            return Ok(());
        };
        let follows = self.shared.follow_size.load(Ordering::Relaxed);
        if !follows || self.size == Some(layout.size) || !self.shared.lock().state.is_ours() {
            return Ok(());
        }
        self.size = Some(layout.size);
        let (width, height) = layout.size;
        self.send(&FromViewer::Resize { width, height }).await
    }

    /// False when the server needs a new connection for it.
    async fn send_cap(&mut self) -> std::io::Result<bool> {
        let Some(layout) = self.layout() else {
            return Ok(true);
        };
        let side = |now: u32, wanted: u32| {
            let keeps = wanted <= now && f64::from(wanted) > f64::from(now) * CAP_SHRINKS;
            if keeps { now } else { wanted }
        };
        let cap = (
            side(self.cap.0, layout.cap.0),
            side(self.cap.1, layout.cap.1),
        );
        if cap == self.cap {
            return Ok(true);
        }
        self.cap = cap;
        if !self.caps {
            return Ok(false);
        }
        let message = FromViewer::FrameCap {
            max_width: cap.0.into(),
            max_height: cap.1.into(),
        };
        self.send(&message).await?;
        Ok(true)
    }

    async fn receive(&mut self, message: Message) -> std::io::Result<Option<End>> {
        match message {
            Message::Binary(jpeg) if jpeg.is_empty() => self.send(&FromViewer::Ack).await?,
            Message::Binary(jpeg) => {
                *self.failures = 0;
                if self.decoding.is_some() {
                    if self.waiting.replace(jpeg).is_some() {
                        self.send(&FromViewer::Ack).await?;
                    }
                } else {
                    self.decode(jpeg);
                }
            }
            Message::Text(text) => {
                // What cannot be read is of a newer server, and this app does without it.
                if let Ok(message) = serde_json::from_str(&text) {
                    self.take(message).await?;
                }
            }
            Message::Ping(payload) => {
                self.writer.push_pong(&payload)?;
                self.writer.flush().await?;
            }
            Message::Pong => {}
            Message::Close(close) => {
                let (code, reason) = close.unwrap_or_default();
                return Ok(Some(match code {
                    CLOSE_GONE => End::Over(Link::Gone),
                    CLOSE_HOST_SETUP => match self.setup.take() {
                        Some(setup) => End::Over(Link::HostSetup(setup)),
                        None => End::Over(Link::Unavailable(reason)),
                    },
                    CLOSE_UNAVAILABLE => {
                        End::Over(Link::Unavailable(self.unavailable.take().unwrap_or(reason)))
                    }
                    CLOSE_RECONNECT => End::Again,
                    _ => End::Lost,
                }));
            }
        }
        Ok(None)
    }

    async fn take(&mut self, message: FromServer) -> std::io::Result<()> {
        match message {
            FromServer::FrameCapSupported => self.caps = true,
            FromServer::HostSetup { need, command } => {
                self.setup = Some(PreviewStreamHostSetup { need, command });
            }
            FromServer::Unavailable { message } => self.unavailable = Some(message),
            message => {
                *self.failures = 0;
                let mut ours = false;
                self.shared.change(|inner| ours = inner.receive(message));
                if ours {
                    // Whoever had the page before gave it the size of another view.
                    self.size = None;
                    self.send_size().await?;
                }
            }
        }
        Ok(())
    }

    fn decode(&mut self, jpeg: Vec<u8>) {
        let number = {
            let mut inner = self.shared.lock();
            inner.pictures += 1;
            inner.pictures
        };
        let pool = self.shared.pool.clone();
        self.decoding = Some(tokio::task::spawn_blocking(move || {
            decode(&jpeg, number, &pool)
        }));
    }

    /// Shows a decoded picture, and only then asks for more: a slow computer sets the pace.
    async fn show(&mut self, picture: Option<Picture>) -> std::io::Result<()> {
        self.decoding = None;
        if let Some(picture) = picture {
            self.picture_by = None;
            let old = {
                let mut inner = self.shared.lock();
                inner.state.stalled = false;
                inner.picture.replace(Arc::new(picture))
            };
            drop(old);
            self.shared.wake();
        }
        if let Some(jpeg) = self.waiting.take() {
            self.decode(jpeg);
        }
        self.send(&FromViewer::Ack).await
    }
}

async fn decoded(running: &mut Option<JoinHandle<Option<Picture>>>) -> Option<Picture> {
    match running {
        // It fails only when the client ends.
        Some(running) => running.await.unwrap_or_default(),
        None => std::future::pending().await,
    }
}
