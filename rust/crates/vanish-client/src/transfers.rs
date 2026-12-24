//! Files on their way to and from a server, over plain HTTP so that they do not hold up the
//! connection. Each is a [`Feed`]: it says how far it is, then what came of it. Dropping the feed
//! stops the transfer.

use std::io::Read;
use std::path::PathBuf;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use http_body_util::BodyExt;
use hyper::body::{Body, Frame, SizeHint};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::time::Instant;
use vanish_contracts::{AssetCreateUrlResult, AssetResource, ChatAttachment, methods};

use crate::ServerKey;
use crate::commands::{current_session, request};
use crate::core::{Core, Session};
use crate::errors::CommandError;
use crate::feed::FeedEvent;
use crate::http::{Answer, HttpError};
use crate::shell_sync::session_after;

/// How much of a file is read at once.
const PIECE: usize = 64 * 1024;
/// How often a transfer says how far it is.
const REPORT: Duration = Duration::from_millis(100);
/// Silence after which a transfer has failed.
const STALL: Duration = Duration::from_secs(5 * 60);
/// Longest text of a refusal that is shown.
const REASON: usize = 300;

/// Where the bytes of an upload come from.
#[derive(Debug, Clone)]
pub enum Source {
    Path(PathBuf),
    Bytes(Bytes),
}

/// A file for a message, stored on the server before the message is sent.
#[derive(Debug, Clone)]
pub struct Upload {
    pub name: String,
    pub mime_type: String,
    /// Whether the agent gets it as an image; otherwise as a file.
    pub image: bool,
    pub source: Source,
}

#[derive(Debug, Clone, PartialEq)]
pub enum UploadStep {
    /// So many of all bytes are sent.
    Sent { bytes: u64, total: u64 },
    /// The last step: goes into [`crate::SendMessage`] as [`crate::Attachment::Stored`]. One that
    /// is not sent after all is given up with [`crate::Client::discard_attachment`].
    Stored(ChatAttachment),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveStep {
    /// So many bytes arrived; `total` when the server says it.
    Received { bytes: u64, total: Option<u64> },
    /// The last step: the whole file is where it was asked for.
    Saved,
}

type Out<T> = mpsc::Sender<FeedEvent<T>>;

fn unreadable(error: impl std::fmt::Display) -> CommandError {
    CommandError::Unreadable(error.to_string())
}

/// Tells the feed; only the last step is worth waiting for room.
struct Steps<'a, T> {
    core: &'a Core,
    id: u64,
    out: &'a Out<T>,
    next: Instant,
}

impl<'a, T> Steps<'a, T> {
    fn new(core: &'a Core, id: u64, out: &'a Out<T>) -> Self {
        Self {
            core,
            id,
            out,
            next: Instant::now(),
        }
    }

    fn wake(&self) {
        self.core.with(|state| {
            state.changes.feeds.insert(self.id);
        });
    }

    fn progress(&mut self, step: T) {
        if Instant::now() < self.next {
            return;
        }
        self.next = Instant::now() + REPORT;
        if self.out.try_send(FeedEvent::Value(step)).is_ok() {
            self.wake();
        }
    }

    async fn end(&self, result: Result<T, CommandError>) {
        let event = match result {
            Ok(step) => FeedEvent::Value(step),
            Err(error) => FeedEvent::Failed(error),
        };
        // Nobody waits for it any more when this fails.
        if self.out.send(event).await.is_ok() {
            self.wake();
        }
    }
}

/// A body read piece by piece as the connection takes it.
struct Pieces {
    pieces: mpsc::Receiver<std::io::Result<Bytes>>,
    left: u64,
    taken: mpsc::UnboundedSender<u64>,
}

impl Body for Pieces {
    type Data = Bytes;
    type Error = std::io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        let piece = std::task::ready!(self.pieces.poll_recv(cx));
        Poll::Ready(piece.map(|piece| {
            let piece = piece?;
            let size = piece.len() as u64;
            self.left = self.left.saturating_sub(size);
            // Nobody counts once the request is given up.
            let _ = self.taken.send(size);
            Ok(Frame::data(piece))
        }))
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.left)
    }
}

/// The size of the source, before any of it is read.
async fn size_of(source: &Source) -> Result<u64, CommandError> {
    match source {
        Source::Bytes(bytes) => Ok(bytes.len() as u64),
        Source::Path(path) => {
            let path = path.clone();
            tokio::task::spawn_blocking(move || std::fs::metadata(path))
                .await
                .map_err(unreadable)?
                .map(|data| data.len())
                .map_err(|error| unreadable(format!("The file cannot be read: {error}")))
        }
    }
}

fn read_pieces(source: Source, out: mpsc::Sender<std::io::Result<Bytes>>) {
    // The thread ends with the file, or when the request is given up.
    tokio::task::spawn_blocking(move || match source {
        Source::Bytes(mut bytes) => {
            while !bytes.is_empty() {
                let piece = bytes.split_to(bytes.len().min(PIECE));
                if out.blocking_send(Ok(piece)).is_err() {
                    return;
                }
            }
        }
        Source::Path(path) => {
            let mut file = match std::fs::File::open(path) {
                Ok(file) => file,
                Err(error) => {
                    let _ = out.blocking_send(Err(error));
                    return;
                }
            };
            loop {
                let mut piece = vec![0; PIECE];
                let read = match file.read(&mut piece) {
                    Ok(0) => return,
                    Ok(read) => Ok(read),
                    Err(error) => Err(error),
                };
                let failed = read.is_err();
                let piece = read.map(|read| {
                    piece.truncate(read);
                    Bytes::from(piece)
                });
                if out.blocking_send(piece).is_err() || failed {
                    return;
                }
            }
        }
    });
}

pub(crate) async fn upload(
    core: Rc<Core>,
    key: ServerKey,
    id: u64,
    upload: Upload,
    out: Out<UploadStep>,
) {
    let mut minted = None;
    let result = tokio::select! {
        // First, so that a feed dropped at once sends nothing.
        biased;
        () = out.closed() => {
            if let Some(attachment) = minted {
                discard(&core, &key, attachment).await;
            }
            return;
        }
        result = send(&core, &key, id, &upload, &out, &mut minted) => result,
    };
    if result.is_err()
        && let Some(attachment) = minted
    {
        discard(&core, &key, attachment).await;
    }
    Steps::new(&core, id, &out)
        .end(result.map(UploadStep::Stored))
        .await;
}

/// Lets the server forget an upload nobody sends. It would do so by itself after a while.
pub(crate) async fn discard(core: &Core, key: &ServerKey, attachment: String) {
    if let Ok(session) = current_session(core, key) {
        let input = json!({ "attachmentId": attachment });
        let _ = request::<methods::AttachmentsDelete>(core, key, session, &input, false).await;
    }
}

/// Sends the file, once more for each connection that is lost under it.
async fn send(
    core: &Core,
    key: &ServerKey,
    id: u64,
    upload: &Upload,
    out: &Out<UploadStep>,
    minted: &mut Option<String>,
) -> Result<ChatAttachment, CommandError> {
    let total = size_of(&upload.source).await?;
    let mut sessions = core
        .with(|state| Some(state.servers.get(key)?.session.subscribe()))
        .ok_or(CommandError::Stopped)?;
    let mut ended = 0;
    loop {
        let session = session_after(&mut sessions, ended)
            .await
            .ok_or(CommandError::Stopped)?;
        ended = session.generation;
        match send_once(core, key, id, &session, upload, total, out, minted).await {
            Err(CommandError::ConnectionLost) => {}
            result => return result,
        }
        // The server answered the request badly but the connection is still there.
        if sessions
            .borrow()
            .as_ref()
            .is_some_and(|now| now.generation == ended)
            && tokio::time::timeout(Duration::from_secs(5), sessions.changed())
                .await
                .is_err()
        {
            return Err(CommandError::ConnectionLost);
        }
    }
}

#[expect(clippy::too_many_arguments, reason = "one attempt of `send`")]
async fn send_once(
    core: &Core,
    key: &ServerKey,
    id: u64,
    session: &Rc<Session>,
    upload: &Upload,
    total: u64,
    out: &Out<UploadStep>,
    minted: &mut Option<String>,
) -> Result<ChatAttachment, CommandError> {
    let kind = if upload.image { "image" } else { "file" };
    let input = json!({
        "type": kind, "name": upload.name, "mimeType": upload.mime_type, "sizeBytes": total,
    });
    let answer =
        request::<methods::AttachmentsCreateUploadUrl>(core, key, session.clone(), &input, false)
            .await?;
    let slot: vanish_contracts::AttachmentCreateUploadUrlResult =
        vanish_contracts::json::from_str(answer.get()).map_err(unreadable)?;
    *minted = Some(slot.attachment_id.clone());

    let (pieces, body) = mpsc::channel(2);
    read_pieces(upload.source.clone(), pieces);
    let (taken, mut count) = mpsc::unbounded_channel();
    let body = Pieces {
        pieces: body,
        left: total,
        taken,
    };
    let target = target(core, key)?;
    let posted = crate::http::post(&target, &slot.relative_url, &upload.mime_type, body);
    tokio::pin!(posted);
    let mut steps = Steps::new(core, id, out);
    let mut sent = 0;
    let answer = loop {
        tokio::select! {
            answer = &mut posted => break answer,
            Some(size) = count.recv() => {
                sent += size;
                steps.progress(UploadStep::Sent { bytes: sent, total });
            }
            () = tokio::time::sleep(STALL) => return Err(unreadable("The server stopped taking the file.")),
        }
    };
    check(answer).await?;
    let stored = json!({
        "type": kind, "id": slot.attachment_id, "name": upload.name,
        "mimeType": upload.mime_type, "sizeBytes": total,
    });
    vanish_contracts::json::from_str(&stored.to_string()).map_err(unreadable)
}

fn target(core: &Core, key: &ServerKey) -> Result<crate::ServerTarget, CommandError> {
    core.with(|state| state.servers.get(key).map(|server| server.target.clone()))
        .ok_or(CommandError::Stopped)
}

/// An answer that says yes; otherwise why not, in the server's words.
async fn check(answer: Result<Answer, HttpError>) -> Result<Answer, CommandError> {
    let mut answer = match answer {
        Ok(answer) => answer,
        Err(HttpError::Io(_) | HttpError::Http(_)) => return Err(CommandError::ConnectionLost),
        Err(error) => return Err(unreadable(error)),
    };
    let status = answer.status();
    if status.is_success() {
        return Ok(answer);
    }
    let mut reason = Vec::new();
    while let Some(Ok(frame)) = answer.body_mut().frame().await {
        if let Ok(data) = frame.into_data() {
            reason.extend_from_slice(&data);
        }
        if reason.len() > REASON {
            break;
        }
    }
    let reason: String = String::from_utf8_lossy(&reason)
        .chars()
        .take(REASON)
        .collect();
    let reason = reason.trim();
    Err(CommandError::Refused {
        tag: None,
        message: if reason.is_empty() {
            format!("The server refused the file ({}).", status.as_u16())
        } else {
            reason.to_owned()
        },
    })
}

/// Where a picture or file of a server can be read without anything else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetAddress {
    pub url: String,
    /// When the server stops answering there.
    pub expires_at: SystemTime,
}

pub(crate) async fn address(
    core: Rc<Core>,
    key: ServerKey,
    resource: AssetResource,
) -> Result<AssetAddress, CommandError> {
    let asset = create(&core, &key, &resource).await?;
    let target = target(&core, &key)?;
    let authority = crate::http::authority(&target.url)
        .ok_or_else(|| CommandError::NotConnected(target.label.clone()))?;
    let expires = Duration::try_from_secs_f64(asset.expires_at / 1000.0).map_err(unreadable)?;
    Ok(AssetAddress {
        url: format!("http://{authority}{}", asset.relative_url),
        expires_at: UNIX_EPOCH + expires,
    })
}

async fn create(
    core: &Core,
    key: &ServerKey,
    resource: &AssetResource,
) -> Result<AssetCreateUrlResult, CommandError> {
    let session = current_session(core, key)?;
    let input: Value = json!({ "resource": resource });
    let answer = request::<methods::AssetsCreateUrl>(core, key, session, &input, true).await?;
    vanish_contracts::json::from_str(answer.get()).map_err(unreadable)
}

pub(crate) async fn save(
    core: Rc<Core>,
    key: ServerKey,
    id: u64,
    resource: AssetResource,
    to: PathBuf,
    out: Out<SaveStep>,
) {
    let result = tokio::select! {
        biased;
        () = out.closed() => return,
        result = receive(&core, &key, id, &resource, to, &out) => result,
    };
    Steps::new(&core, id, &out)
        .end(result.map(|()| SaveStep::Saved))
        .await;
}

/// Writes beside the wanted place and renames at the end, so that half a file never has its name.
/// The unfinished one goes when the transfer does.
struct Unfinished(PathBuf);

impl Drop for Unfinished {
    fn drop(&mut self) {
        // Gone already after a rename.
        let _ = std::fs::remove_file(&self.0);
    }
}

async fn receive(
    core: &Core,
    key: &ServerKey,
    id: u64,
    resource: &AssetResource,
    to: PathBuf,
    out: &Out<SaveStep>,
) -> Result<(), CommandError> {
    let asset = create(core, key, resource).await?;
    let target = target(core, key)?;
    let mut answer = check(crate::http::open(&target, &asset.relative_url).await).await?;
    let total = answer.body().size_hint().exact();

    let mut name = to.file_name().unwrap_or_default().to_owned();
    name.push(format!(".{id}.part"));
    let partial = to.with_file_name(name);
    let (pieces, mut written) = mpsc::channel::<Bytes>(4);
    let writer = {
        let partial = partial.clone();
        tokio::task::spawn_blocking(move || {
            use std::io::Write;
            let unfinished = Unfinished(partial);
            let mut file = std::fs::File::create(&unfinished.0)?;
            let mut size = 0;
            while let Some(piece) = written.blocking_recv() {
                file.write_all(&piece)?;
                size += piece.len() as u64;
            }
            file.flush()?;
            std::io::Result::Ok((size, unfinished))
        })
    };
    let mut steps = Steps::new(core, id, out);
    let mut bytes = 0;
    loop {
        let frame = tokio::time::timeout(STALL, answer.body_mut().frame())
            .await
            .map_err(|_| unreadable("The server stopped sending the file."))?;
        let Some(frame) = frame else { break };
        let frame = frame.map_err(|_| CommandError::ConnectionLost)?;
        if let Ok(piece) = frame.into_data() {
            bytes += piece.len() as u64;
            // The writer stopped: it says why below.
            if pieces.send(piece).await.is_err() {
                break;
            }
            steps.progress(SaveStep::Received { bytes, total });
        }
    }
    drop(pieces);
    let not_saved =
        |error: std::io::Error| unreadable(format!("The file cannot be saved: {error}"));
    let (size, unfinished) = writer.await.map_err(unreadable)?.map_err(not_saved)?;
    if total.is_some_and(|total| total != size) {
        return Err(CommandError::ConnectionLost);
    }
    tokio::task::spawn_blocking(move || std::fs::rename(&unfinished.0, to))
        .await
        .map_err(unreadable)?
        .map_err(not_saved)
}
