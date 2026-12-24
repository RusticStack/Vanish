//! Pictures and files of a server, over plain HTTP so that they do not hold up the connection.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use http_body_util::BodyExt;
use hyper::StatusCode;
use hyper::body::Body;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::time::Instant;
use vanish_contracts::{AssetCreateUrlResult, AssetResource, methods};

use crate::ServerKey;
use crate::commands::{current_session, request};
use crate::core::Core;
use crate::errors::CommandError;
use crate::feed::FeedEvent;
use crate::http::{Answer, HttpError};

/// How often a transfer says how far it is.
const REPORT: Duration = Duration::from_millis(100);
/// Silence after which a transfer has failed.
const STALL: Duration = Duration::from_secs(5 * 60);
/// Longest text of a refusal that is shown.
const REASON: usize = 300;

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

pub(crate) fn target(
    core: &Core,
    key: &ServerKey,
) -> Result<Rc<crate::ServerTarget>, CommandError> {
    core.with(|state| state.servers.get(key).map(|server| server.target.clone()))
        .ok_or(CommandError::Stopped)
}

/// An answer that says yes; otherwise why not, in the server's words.
pub(crate) async fn check(answer: Result<Answer, HttpError>) -> Result<Answer, CommandError> {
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
    let receive = async {
        let asset = create(&core, &key, &resource).await?;
        receive(&core, &key, id, &asset.relative_url, to, &out).await
    };
    let result = tokio::select! {
        biased;
        () = out.closed() => return,
        result = receive => result,
    };
    Steps::new(&core, id, &out)
        .end(result.map(|()| SaveStep::Saved))
        .await;
}

/// As [`save`], from a path of the server that needs no asset.
pub(crate) async fn save_path(
    core: Rc<Core>,
    key: ServerKey,
    id: u64,
    path: String,
    to: PathBuf,
    out: Out<SaveStep>,
) {
    let result = tokio::select! {
        biased;
        () = out.closed() => return,
        result = receive(&core, &key, id, &path, to, &out) => result,
    };
    Steps::new(&core, id, &out)
        .end(result.map(|()| SaveStep::Saved))
        .await;
}

/// A piece of a file as it arrives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    /// Where in the file it belongs.
    pub at: u64,
    pub bytes: Bytes,
    /// Size of the whole file, when the server says it.
    pub total: Option<u64>,
}

/// Hands on what a path of the server gives, from the byte `from`. The feed ends after the last
/// piece of a file that arrived whole.
pub(crate) async fn read_path(
    core: Rc<Core>,
    key: ServerKey,
    path: String,
    from: u64,
    out: Out<Piece>,
) {
    let read = async {
        let target = target(&core, &key)?;
        let mut answer = check(crate::http::open_from(&target, &path, from).await).await?;
        let mut at = if answer.status() == StatusCode::PARTIAL_CONTENT {
            from
        } else {
            0
        };
        let total = answer.body().size_hint().exact().map(|left| at + left);
        loop {
            let frame = tokio::time::timeout(STALL, answer.body_mut().frame())
                .await
                .map_err(|_| unreadable("The server stopped sending the file."))?;
            let Some(frame) = frame else { break };
            let frame = frame.map_err(|_| CommandError::ConnectionLost)?;
            if let Ok(bytes) = frame.into_data() {
                let piece = Piece { at, bytes, total };
                at += piece.bytes.len() as u64;
                if out.send(FeedEvent::Value(piece)).await.is_err() {
                    return Ok(());
                }
            }
        }
        if total.is_some_and(|total| total != at) {
            return Err(CommandError::ConnectionLost);
        }
        Ok(())
    };
    let result = tokio::select! {
        biased;
        () = out.closed() => return,
        result = read => result,
    };
    if let Err(error) = result {
        // Nobody waits for it any more when this fails.
        let _ = out.send(FeedEvent::Failed(error)).await;
    }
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
    path: &str,
    to: PathBuf,
    out: &Out<SaveStep>,
) -> Result<(), CommandError> {
    let target = target(core, key)?;
    let mut answer = check(crate::http::open(&target, path).await).await?;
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
