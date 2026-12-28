//! Asking another server. Every request has a connection of its own, which ends with the answer,
//! so nothing stays open between two computers that have nothing to say.

use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use bytes::Bytes;
use http::{Method, Response, StatusCode, header};
use http_body_util::channel::{Channel, Sender};
use http_body_util::{BodyExt as _, Either, Full, Limited};
use hyper::Request;
use hyper::body::Incoming;
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt as _;
use tokio::net::TcpStream;
use vanish_http::{Body, empty, json_response, read_body};

const CONNECT: Duration = Duration::from_secs(5);
/// How long a transfer may stand still.
const STALLED: Duration = Duration::from_secs(60);
const MAX_ANSWER: usize = 8 * 1024 * 1024;
const CHUNK: usize = 64 * 1024;
const QUEUE: usize = 4;

/// Where a server listens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Address {
    pub host: String,
    pub port: u16,
}

impl Address {
    fn authority(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CallError {
    /// Nothing listens there now. Nothing was asked.
    #[error("The other computer does not answer.")]
    Off(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// The answer broke off or never came: what was asked may have happened.
    #[error("The other computer stopped answering.")]
    Unreachable(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// It answered that it will not. The text is for the user.
    #[error("{message}")]
    Refused { status: StatusCode, message: String },
}

impl CallError {
    fn lost(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Self {
        Self::Unreachable(error.into())
    }
}

/// What a refusal says.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Refusal {
    pub(crate) message: String,
}

/// The longest question of another server that is not a transfer.
const MAX_QUESTION: usize = 1024 * 1024;

pub(crate) fn answer_json(value: &impl Serialize) -> Response<Body> {
    match serde_json::to_value(value) {
        Ok(value) => json_response(StatusCode::OK, &value),
        Err(_) => empty(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

pub(crate) fn refuse(status: StatusCode, message: &str) -> Response<Body> {
    json_response(status, &serde_json::json!({ "message": message }))
}

/// The question in a request, or the answer to one that makes no sense.
pub(crate) async fn read_json<T: DeserializeOwned>(body: Incoming) -> Result<T, Response<Body>> {
    let body = read_body(body, MAX_QUESTION, STALLED)
        .await
        .map_err(|error| error.response())?;
    serde_json::from_slice(&body).map_err(|_| empty(StatusCode::BAD_REQUEST))
}

type RequestBody = Either<Full<Bytes>, Channel<Bytes, io::Error>>;

struct Answer {
    status: StatusCode,
    body: Bytes,
}

async fn exchange(
    address: &Address,
    request: Request<RequestBody>,
    within: Duration,
) -> Result<Answer, CallError> {
    let connecting = TcpStream::connect((address.host.as_str(), address.port));
    let stream = tokio::time::timeout(CONNECT, connecting)
        .await
        .map_err(|error| CallError::Off(error.into()))?
        .map_err(|error| CallError::Off(error.into()))?;
    let _ = stream.set_nodelay(true);
    let (mut sender, connection) = http1::handshake(TokioIo::new(stream))
        .await
        .map_err(CallError::lost)?;
    let answer = async {
        let response = sender
            .send_request(request)
            .await
            .map_err(CallError::lost)?;
        let status = response.status();
        let body = Limited::new(response.into_body(), MAX_ANSWER);
        let body = body.collect().await.map_err(CallError::lost)?.to_bytes();
        Ok(Answer { status, body })
    };
    let work = async {
        let (mut answer, mut connection) = (std::pin::pin!(answer), std::pin::pin!(connection));
        tokio::select! {
            answer = &mut answer => answer,
            // The answer is read to its end once the connection is done with it.
            _ = &mut connection => answer.await,
        }
    };
    tokio::time::timeout(within, work)
        .await
        .map_err(CallError::lost)?
}

fn request(
    address: &Address,
    method: Method,
    path: &str,
    body: RequestBody,
) -> Result<Request<RequestBody>, CallError> {
    Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, address.authority())
        .header(header::CONNECTION, "close")
        .header(vanish_http::APP_HEADER, "vanish-server")
        .body(body)
        .map_err(CallError::lost)
}

fn read<T: DeserializeOwned>(answer: &Answer) -> Result<T, CallError> {
    if answer.status.is_success() {
        return serde_json::from_slice(&answer.body).map_err(CallError::lost);
    }
    let said = serde_json::from_slice::<Refusal>(&answer.body).ok();
    Err(CallError::Refused {
        status: answer.status,
        message: said.map_or_else(
            || {
                format!(
                    "The other computer refused this (HTTP {}).",
                    answer.status.as_u16()
                )
            },
            |refusal| refusal.message,
        ),
    })
}

/// One question with a JSON answer. `body` is sent as JSON.
pub async fn call<T: DeserializeOwned>(
    address: &Address,
    method: Method,
    path: &str,
    body: Option<&(impl Serialize + Sync)>,
    within: Duration,
) -> Result<T, CallError> {
    let body = match body {
        Some(body) => serde_json::to_vec(body).map_err(CallError::lost)?,
        None => Vec::new(),
    };
    let request = request(address, method, path, Either::Left(Full::new(body.into())))?;
    read(&exchange(address, request, within).await?)
}

/// Bytes of an upload, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Piece {
    Bytes(Bytes),
    /// A file and how much of it goes along: exactly what was announced.
    File {
        path: PathBuf,
        size: u64,
    },
}

/// Bytes accepted by the bounded body channel. The peer may have read fewer.
#[derive(Debug, Default)]
pub(crate) struct UploadProgress {
    pub(crate) body_bytes: u64,
    pub(crate) queued_bytes: u64,
    pub(crate) first_queued: Option<Duration>,
}

async fn feed(
    mut sender: Sender<Bytes, io::Error>,
    pieces: Vec<Piece>,
    progress: &mut UploadProgress,
    started: Instant,
) -> io::Result<()> {
    let sent = async {
        for piece in pieces {
            match piece {
                Piece::Bytes(bytes) => push(&mut sender, bytes, progress, started).await?,
                Piece::File { path, size } => {
                    let mut file = tokio::fs::File::open(&path).await?.take(size);
                    let mut left = size;
                    while left > 0 {
                        let mut chunk = Vec::with_capacity(CHUNK);
                        if (&mut file)
                            .take(CHUNK as u64)
                            .read_to_end(&mut chunk)
                            .await?
                            == 0
                        {
                            return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
                        }
                        left -= chunk.len() as u64;
                        push(&mut sender, chunk.into(), progress, started).await?;
                    }
                }
            }
        }
        Ok::<(), io::Error>(())
    };
    match sent.await {
        Ok(()) => Ok(()),
        Err(error) => {
            // Without this the other side would take a short body for a whole one.
            sender.abort(io::Error::from(error.kind()));
            Err(error)
        }
    }
}

async fn push(
    sender: &mut Sender<Bytes, io::Error>,
    bytes: Bytes,
    progress: &mut UploadProgress,
    started: Instant,
) -> io::Result<()> {
    let len = bytes.len() as u64;
    tokio::time::timeout(STALLED, sender.send_data(bytes))
        .await
        .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?
        .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
    progress
        .first_queued
        .get_or_insert_with(|| started.elapsed());
    progress.queued_bytes += len;
    Ok(())
}

/// Sends files, however long that takes as long as it goes on.
pub(crate) async fn upload<T: DeserializeOwned>(
    address: &Address,
    path: &str,
    pieces: Vec<Piece>,
    progress: &mut UploadProgress,
) -> Result<T, CallError> {
    let started = Instant::now();
    let size: u64 = pieces
        .iter()
        .map(|piece| match piece {
            Piece::Bytes(bytes) => bytes.len() as u64,
            Piece::File { size, .. } => *size,
        })
        .sum();
    progress.body_bytes = size;
    let (sender, body) = Channel::new(QUEUE);
    let mut request = request(address, Method::PUT, path, Either::Right(body))?;
    request
        .headers_mut()
        .insert(header::CONTENT_LENGTH, size.into());
    // An hour is far more than the largest upload takes; standing still ends it much earlier.
    let mut exchange = std::pin::pin!(exchange(address, request, Duration::from_secs(3600)));
    let answer = tokio::select! {
        // It may refuse before everything is sent.
        answer = &mut exchange => answer?,
        fed = feed(sender, pieces, progress, started) => {
            let answer = tokio::time::timeout(STALLED, exchange).await;
            match (fed, answer) {
                (_, Ok(Ok(answer))) => answer,
                (Err(error), _) => return Err(CallError::lost(error)),
                (Ok(()), Ok(Err(error))) => return Err(error),
                (Ok(()), Err(error)) => return Err(CallError::lost(error)),
            }
        }
    };
    read(&answer)
}

#[cfg(test)]
mod tests {
    use std::{io, time::Instant};

    use bytes::Bytes;
    use http_body_util::{BodyExt as _, channel::Channel};

    use super::{CHUNK, Piece, QUEUE, UploadProgress, feed};

    #[tokio::test]
    async fn interrupted_files_leave_at_most_four_chunks_in_flight() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("large attachment");
        let size = (200 * CHUNK) as u64;
        std::fs::File::create_new(&path)?.set_len(size)?;
        for percent in [1, 50, 95, 100] {
            let (sender, mut body) = Channel::<Bytes, io::Error>::new(QUEUE);
            let target = size * percent / 100;
            let receive = async move {
                let mut received = 0;
                let mut first = None;
                while received < target {
                    let frame = body.frame().await.ok_or(io::ErrorKind::UnexpectedEof)??;
                    let bytes = frame.into_data().map_err(|_| io::ErrorKind::InvalidData)?;
                    first.get_or_insert_with(Instant::now);
                    received += bytes.len() as u64;
                }
                Ok::<_, io::Error>((received, first))
            };
            let pieces = vec![Piece::File {
                path: path.clone(),
                size,
            }];
            let mut progress = UploadProgress::default();
            let start = Instant::now();
            let (sent, received) =
                tokio::join!(feed(sender, pieces, &mut progress, start), receive);
            let (received, first) = received?;
            assert_eq!(received, target);
            assert!(progress.first_queued.is_some());
            assert!(progress.queued_bytes >= received);
            assert!(progress.queued_bytes - received <= (QUEUE * CHUNK) as u64);
            if percent == 100 {
                sent?;
            } else {
                assert!(matches!(sent, Err(error) if error.kind() == io::ErrorKind::BrokenPipe));
            }
            println!(
                "{percent}% received={received} queued={} first={:?} elapsed={:?}",
                progress.queued_bytes,
                first.map(|at| at.duration_since(start)),
                start.elapsed()
            );
        }
        Ok(())
    }
}
