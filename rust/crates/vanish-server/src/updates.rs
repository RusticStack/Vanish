//! New versions of Vanish for the app on this computer and on the phone: the files of the owner's
//! releases, read through `gh` and handed on as they arrive. Nothing is kept here, and nothing
//! happens unless an app asks.

use std::collections::VecDeque;
use std::pin::Pin;
use std::task::{Context, Poll, ready};

use http::header::{CONTENT_LENGTH, CONTENT_RANGE, HeaderMap, HeaderValue, RANGE};
use http::{Method, Request, Response, StatusCode};
use http_body_util::BodyExt as _;
use hyper::body::{Body as HttpBody, Bytes, Frame, Incoming, SizeHint};
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use tokio::sync::mpsc;
use vanish_github::release::{FileBytes, ReleaseFile};
use vanish_github::{Error, interactive};
use vanish_http::{Body, empty, full};

use crate::server::Server;

/// Before a release's tag, or `latest`, and the name of one of its files.
pub(crate) const PATH: &str = "/api/update/";
const REPOSITORY: &str = "RusticStack/Vanish";
/// Says which version a release is and which file is for which system.
const MANIFEST: &str = "latest.json";
const MAX_MANIFEST: u64 = 1024 * 1024;

/// Why there is no answer: how it counts for the app, and the sentence for the person.
struct Refusal(StatusCode, String);

pub(crate) async fn answer(server: &Server, request: Request<Incoming>) -> Response<Body> {
    let plain = |part: &str| {
        !part.starts_with('.')
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
    };
    let path = request.uri().path().strip_prefix(PATH).unwrap_or_default();
    let Some((tag, name)) = path
        .split_once('/')
        .filter(|(tag, name)| request.method() == Method::GET && plain(tag) && plain(name))
    else {
        return empty(StatusCode::NOT_FOUND);
    };
    let tag = (tag != "latest").then_some(tag);
    let from = start(request.headers());
    match interactive(file(server, tag, name, from)).await {
        Ok(response) => response,
        Err(Refusal(status, message)) => {
            let mut response = Response::new(full(message));
            *response.status_mut() = status;
            response
        }
    }
}

/// The first byte asked for. The app only ever asks for all the rest.
fn start(headers: &HeaderMap) -> u64 {
    let range = headers.get(RANGE).and_then(|range| range.to_str().ok());
    range
        .and_then(|range| {
            range
                .strip_prefix("bytes=")?
                .strip_suffix('-')?
                .parse()
                .ok()
        })
        .unwrap_or_default()
}

async fn file(
    server: &Server,
    tag: Option<&str>,
    name: &str,
    from: u64,
) -> Result<Response<Body>, Refusal> {
    let refusal = |error: Error| refusal(&error, &server.environment.label());
    let github = &server.github;
    let files = github
        .release_files(REPOSITORY, tag)
        .await
        .map_err(refusal)?;
    let Some(file) = files.iter().find(|file| file.name == name) else {
        let message = format!("The newest release of Vanish has no {name}.");
        return Err(Refusal(StatusCode::NOT_FOUND, message));
    };
    if from >= file.size {
        return Ok(empty(StatusCode::RANGE_NOT_SATISFIABLE));
    }
    let mut bytes = github
        .release_file(REPOSITORY, file, from)
        .await
        .map_err(refusal)?;
    if name == MANIFEST && from == 0 {
        let manifest = whole(&mut bytes, file).await?;
        complete(&manifest, &files)?;
        return Ok(Response::new(full(manifest)));
    }
    let left = file.size - from;
    let mut response = Response::new(Arriving::new(bytes, left).boxed_unsync());
    if from > 0 {
        *response.status_mut() = StatusCode::PARTIAL_CONTENT;
        let range = format!("bytes {from}-{}/{}", file.size - 1, file.size);
        if let Ok(range) = HeaderValue::from_str(&range) {
            response.headers_mut().insert(CONTENT_RANGE, range);
        }
    }
    response.headers_mut().insert(CONTENT_LENGTH, left.into());
    Ok(response)
}

fn refusal(error: &Error, computer: &str) -> Refusal {
    match error {
        Error::CliMissing { .. } => Refusal(
            StatusCode::FORBIDDEN,
            format!(
                "Updates come from GitHub through its program gh, which {computer} does not have. Install it and run gh auth login."
            ),
        ),
        Error::NotSignedIn { .. } | Error::Authentication { .. } => Refusal(
            StatusCode::FORBIDDEN,
            format!(
                "Updates come from GitHub through its program gh, which is not signed in on {computer}. Run gh auth login there."
            ),
        ),
        Error::NotFound { .. } => Refusal(
            StatusCode::NOT_FOUND,
            "GitHub shows no release of Vanish to the account that gh uses.".to_owned(),
        ),
        error => Refusal(StatusCode::BAD_GATEWAY, error.to_string()),
    }
}

/// A small file, once it is what GitHub says it is.
async fn whole(bytes: &mut FileBytes, file: &ReleaseFile) -> Result<Vec<u8>, Refusal> {
    let broken = |why: String| Refusal(StatusCode::BAD_GATEWAY, why);
    let mut all = Vec::new();
    while let Some(piece) = bytes
        .next()
        .await
        .map_err(|error| broken(format!("GitHub stopped answering: {error}")))?
    {
        all.extend_from_slice(&piece);
        if all.len() as u64 > file.size.min(MAX_MANIFEST) {
            break;
        }
    }
    let sum = Sha256::digest(&all);
    let sum: String = sum.iter().map(|byte| format!("{byte:02x}")).collect();
    let same = all.len() as u64 == file.size
        && file.sha256.as_ref().is_none_or(|expected| *expected == sum);
    if same {
        Ok(all)
    } else {
        Err(broken(format!(
            "{} did not arrive whole from GitHub.",
            file.name
        )))
    }
}

/// Whether every file that the manifest names is in the release as the manifest describes it. The
/// app compares what it downloads with the manifest, so with this also with what GitHub has.
fn complete(manifest: &[u8], files: &[ReleaseFile]) -> Result<(), Refusal> {
    let wrong = |why: String| Refusal(StatusCode::BAD_GATEWAY, why);
    let manifest: Value = serde_json::from_slice(manifest).map_err(|_| {
        wrong("The newest release of Vanish does not say what is in it.".to_owned())
    })?;
    let mut open = VecDeque::from([&manifest]);
    while let Some(value) = open.pop_front() {
        match value {
            Value::Array(all) => open.extend(all),
            Value::Object(all) => {
                open.extend(all.values());
                let (Some(url), Some(sum)) = (value["url"].as_str(), value["sha256"].as_str())
                else {
                    continue;
                };
                let name = url.rsplit('/').next().unwrap_or_default();
                let same = files.iter().any(|file| {
                    file.name == name
                        && file
                            .sha256
                            .as_ref()
                            .is_none_or(|known| known.eq_ignore_ascii_case(sum))
                        && value["size"].as_u64().is_none_or(|size| size == file.size)
                });
                if !same {
                    return Err(wrong(format!(
                        "The newest release of Vanish is not complete: {name} is missing or another file."
                    )));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// The bytes of a file, no faster than the app takes them.
struct Arriving {
    pieces: mpsc::Receiver<std::io::Result<Bytes>>,
    left: u64,
}

impl Arriving {
    fn new(mut bytes: FileBytes, left: u64) -> Self {
        let (give, pieces) = mpsc::channel(4);
        // Ends, and `gh` with it, when the app goes away.
        tokio::spawn(async move {
            loop {
                let piece = match bytes.next().await {
                    Ok(Some(piece)) => Ok(piece.into()),
                    Ok(None) => return,
                    Err(error) => Err(error),
                };
                let is_last = piece.is_err();
                if give.send(piece).await.is_err() || is_last {
                    return;
                }
            }
        });
        Self { pieces, left }
    }
}

impl HttpBody for Arriving {
    type Data = Bytes;
    type Error = std::io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, std::io::Error>>> {
        Poll::Ready(match ready!(self.pieces.poll_recv(context)) {
            Some(Ok(piece)) => {
                self.left = self.left.saturating_sub(piece.len() as u64);
                Some(Ok(Frame::data(piece)))
            }
            Some(Err(error)) => Some(Err(error)),
            None if self.left > 0 => Some(Err(std::io::ErrorKind::UnexpectedEof.into())),
            None => None,
        })
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.left)
    }
}
