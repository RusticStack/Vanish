//! The connection of a view that shows something live of a server, a page or a device: a WebSocket
//! of its own, so that pictures never hold up the chats. It ends with the view.

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::Instant;
use vanish_rpc::ws::{self, Compression, HandshakeError, WebSocket};

use crate::client::{Job, submit};
use crate::core::{Core, Task};
use crate::shell_sync::session_after;
use crate::{Client, ServerKey, ServerTarget, http};

const OPEN_TIMEOUT: Duration = Duration::from_secs(15);
const RETRY: Duration = Duration::from_millis(500);
const MAX_RETRY: Duration = Duration::from_secs(10);
/// Refused in a row until the user is told.
const REFUSALS: u32 = 3;

/// Why a connection ended.
pub(crate) enum End {
    /// There is nothing to connect to; the view says why.
    Over,
    /// Connect at once.
    Again,
    Refused,
    Lost,
}

/// What a view shows.
pub(crate) trait Viewed: Send + Sync + 'static {
    fn server(&self) -> &ServerKey;

    /// Waits until the view has a size, which decides how large the pictures are from the first
    /// one on. False when it never will.
    fn sized(&self) -> impl Future<Output = bool>;

    /// Connects and stays until the connection ends. `failures` counts the attempts since the last
    /// connection that worked, which this sets back.
    fn connect(
        &self,
        core: &Core,
        target: &ServerTarget,
        failures: &mut u32,
    ) -> impl Future<Output = End>;

    /// Nothing of a connection outlives it.
    fn disconnected(&self);

    /// The server is not among the app's any more.
    fn removed(&self);

    /// The server refused the connection several times.
    fn refused(&self);
}

/// Reaches the client thread for as long as the client runs.
pub(crate) struct Handle {
    jobs: mpsc::Sender<Job>,
    ids: Arc<AtomicU64>,
}

/// The connection; dropping this ends it.
pub(crate) struct Running {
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

    pub fn follow(&self, viewed: Arc<impl Viewed>) -> Running {
        let id = self.ids.fetch_add(1, Ordering::Relaxed) + 1;
        let server = viewed.server().clone();
        submit(
            &self.jobs,
            Box::new(move |core| {
                let task = Task::spawn(follow(core.clone(), viewed));
                core.with(|state| state.feeds.insert(id, (server, task)));
            }),
        );
        Running {
            id,
            jobs: self.jobs.clone(),
        }
    }
}

async fn follow(core: Rc<Core>, viewed: Arc<impl Viewed>) {
    let server = viewed.server();
    // The connection before this one may have said something after the view turned from it.
    viewed.disconnected();
    let Some(mut sessions) =
        core.with(|state| Some(state.servers.get(server)?.session.subscribe()))
    else {
        return viewed.removed();
    };
    let mut failures = 0;
    let mut refusals = 0;
    if !viewed.sized().await {
        return;
    }
    loop {
        // The server is away; its own connection hears first when it is back.
        let Some(session) = session_after(&mut sessions, 0).await else {
            return;
        };
        let generation = session.generation;
        drop(session);
        let Some(target) = core.with(|state| Some(state.servers.get(server)?.target.clone()))
        else {
            return;
        };
        let end = tokio::select! {
            end = viewed.connect(&core, &target, &mut failures) => end,
            gone = sessions.wait_for(|session| {
                session.as_ref().is_none_or(|session| session.generation != generation)
            }) => {
                if gone.is_err() {
                    return;
                }
                End::Again
            }
        };
        viewed.disconnected();
        match end {
            End::Over => return,
            End::Again => (failures, refusals) = (0, 0),
            End::Lost => refusals = 0,
            End::Refused => {
                refusals += 1;
                if refusals >= REFUSALS {
                    return viewed.refused();
                }
            }
        }
        if !matches!(end, End::Again) {
            tokio::time::sleep((RETRY * 2_u32.pow(failures.min(8))).min(MAX_RETRY)).await;
            failures += 1;
        }
    }
}

/// Opens the WebSocket at a path of the server.
pub(crate) async fn open(target: &ServerTarget, path: &str) -> Result<WebSocket<TcpStream>, End> {
    match tokio::time::timeout(OPEN_TIMEOUT, upgrade(target, path)).await {
        Ok(Ok(socket)) => Ok(socket),
        Ok(Err(HandshakeError::Refused { .. })) => Err(End::Refused),
        Ok(Err(_)) | Err(_) => Err(End::Lost),
    }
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

/// Never without a time.
pub(crate) async fn at(time: Option<Instant>) {
    match time {
        Some(time) => tokio::time::sleep_until(time).await,
        None => std::future::pending().await,
    }
}
