//! New versions of Vanish for the app on this computer and on the phone: the files of its public
//! releases, handed on as they arrive. Nothing is kept here, and nothing happens unless an app
//! asks. GitHub learns no more than that somebody wants a file.

use std::io::Read;
use std::pin::Pin;
use std::task::{Context, Poll, ready};
use std::time::Duration;

use http::header::{CONTENT_LENGTH, CONTENT_RANGE, HeaderMap, HeaderValue, LOCATION, RANGE};
use http::{Method, Request, Response, StatusCode};
use http_body_util::BodyExt as _;
use hyper::body::{Body as HttpBody, Bytes, Frame, Incoming, SizeHint};
use tokio::sync::{mpsc, oneshot};
use url::Url;
use vanish_http::{Body, empty, full};

use crate::server::Server;

/// Before a release's tag, or `latest`, and the name of one of its files.
pub(crate) const PATH: &str = "/api/update/";
pub(crate) const RELEASES: &str = "https://github.com/RusticStack/Vanish/releases/";
/// Where a development build looks instead. It never asks GitHub.
const FAKE_RELEASES: &str = "VANISH_FAKE_RELEASES";
/// GitHub sends whoever asks for a file of a release on to a host of this name.
const FILES: &str = ".githubusercontent.com";
const REDIRECTS: usize = 5;
/// Says which version a release is and which file is for which system.
const MANIFEST: &str = "latest.json";
pub(crate) const MAX_MANIFEST: u64 = 1024 * 1024;
/// So long may GitHub be silent.
const PAUSE: Duration = Duration::from_secs(60);
const PIECE: usize = 64 * 1024;

/// Why there is no answer: how it counts for the app, and the sentence for the person.
pub(crate) struct Refusal(pub(crate) StatusCode, pub(crate) String);

/// The name of a tag or a file, and no way out of the release.
pub(crate) fn is_plain(part: &str) -> bool {
    !part.starts_with('.')
        && part
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

pub(crate) async fn answer(server: &Server, request: Request<Incoming>) -> Response<Body> {
    let path = request.uri().path().strip_prefix(PATH).unwrap_or_default();
    let Some((tag, name)) = path
        .split_once('/')
        .filter(|(tag, name)| request.method() == Method::GET && is_plain(tag) && is_plain(name))
    else {
        return empty(StatusCode::NOT_FOUND);
    };
    match file(server, tag, name, start(request.headers())).await {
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
    tag: &str,
    name: &str,
    from: u64,
) -> Result<Response<Body>, Refusal> {
    let releases = releases().ok_or_else(|| {
        let message = "A development build of Vanish looks for no new version.";
        Refusal(StatusCode::NOT_FOUND, message.to_owned())
    })?;
    let path = match tag {
        "latest" => format!("latest/download/{name}"),
        tag => format!("download/{tag}/{name}"),
    };
    let (tell, told) = oneshot::channel();
    let (give, pieces) = mpsc::channel(4);
    let (name, computer) = (name.to_owned(), server.environment.label());
    // A thread of its own: the end of the server would wait for a blocking task.
    let thread = std::thread::Builder::new().name("release".to_owned());
    let started = thread.spawn(
        move || match open(&releases, &path, &name, from, &computer) {
            Ok((size, bytes)) => {
                if tell.send(Ok(size)).is_ok() {
                    hand_on(bytes, &give);
                }
            }
            Err(refusal) => drop(tell.send(Err(refusal))),
        },
    );
    let broken = |why: String| Refusal(StatusCode::BAD_GATEWAY, why);
    started.map_err(|error| broken(error.to_string()))?;
    let size = told
        .await
        .map_err(|_| broken("The release could not be read.".to_owned()))??;
    let left = size - from;
    let mut response = Response::new(Arriving { pieces, left }.boxed_unsync());
    if from > 0 {
        *response.status_mut() = StatusCode::PARTIAL_CONTENT;
        let range = format!("bytes {from}-{}/{size}", size - 1);
        if let Ok(range) = HeaderValue::from_str(&range) {
            response.headers_mut().insert(CONTENT_RANGE, range);
        }
    }
    response.headers_mut().insert(CONTENT_LENGTH, left.into());
    Ok(response)
}

pub(crate) fn releases() -> Option<Url> {
    let address = if cfg!(debug_assertions) {
        std::env::var(FAKE_RELEASES).ok()?
    } else {
        RELEASES.to_owned()
    };
    Url::parse(&address).ok()
}

/// Whether a file of a release may come from there.
fn is_githubs(url: &Url, releases: &Url) -> bool {
    let holds_files = url.scheme() == "https"
        && url.port().is_none()
        && url.host_str().is_some_and(|host| host.ends_with(FILES));
    holds_files || url.origin() == releases.origin()
}

/// How large a file of a release is, and its bytes from the one at `from`.
pub(crate) fn open(
    releases: &Url,
    path: &str,
    name: &str,
    from: u64,
    computer: &str,
) -> Result<(u64, impl Read + use<>), Refusal> {
    let broken = |why: String| Refusal(StatusCode::BAD_GATEWAY, why);
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(PAUSE))
        .timeout_per_read(Some(PAUSE))
        .max_redirects(0)
        .http_status_as_error(false)
        .user_agent("vanish")
        .build()
        .into();
    let mut url = releases
        .join(path)
        .map_err(|error| broken(error.to_string()))?;
    let mut hops = 0;
    let response = loop {
        let mut request = agent.get(url.as_str());
        if from > 0 {
            request = request.header(RANGE, format!("bytes={from}-"));
        }
        let response = request
            .call()
            .map_err(|error| broken(format!("{computer} cannot reach GitHub: {error}")))?;
        if !response.status().is_redirection() {
            break response;
        }
        let to = response.headers().get(LOCATION);
        let next = to.and_then(|to| url.join(to.to_str().ok()?).ok());
        url = next
            .filter(|next| hops < REDIRECTS && is_githubs(next, releases))
            .ok_or_else(|| broken(format!("GitHub sent the request for {name} elsewhere.")))?;
        hops += 1;
    };
    let length = response.headers().get(CONTENT_LENGTH);
    let length = length.and_then(|length| length.to_str().ok()?.parse::<u64>().ok());
    let (size, skipped) = match (response.status().as_u16(), length) {
        (200, Some(length)) => (length, from),
        (206, Some(length)) => (from + length, 0),
        (404, _) if name == MANIFEST => {
            let message = "GitHub has no release of Vanish yet.";
            return Err(Refusal(StatusCode::NOT_FOUND, message.to_owned()));
        }
        (404, _) => {
            let message = format!("The newest release of Vanish has no {name}.");
            return Err(Refusal(StatusCode::NOT_FOUND, message));
        }
        (416, _) => return Err(Refusal(StatusCode::RANGE_NOT_SATISFIABLE, String::new())),
        (200 | 206, None) => {
            return Err(broken(format!("GitHub does not say how large {name} is.")));
        }
        (status, _) => {
            return Err(broken(format!(
                "GitHub does not give out {name} now (HTTP {status})."
            )));
        }
    };
    if from >= size {
        return Err(Refusal(StatusCode::RANGE_NOT_SATISFIABLE, String::new()));
    }
    if matches!(
        name.trim_end_matches(".sig"),
        MANIFEST | "desktop.json" | "servers.json"
    ) && size > MAX_MANIFEST
    {
        let message = "The newest release of Vanish does not say what is in it.";
        return Err(broken(message.to_owned()));
    }
    let mut bytes = response.into_body().into_reader();
    // What came before the wanted part, from a host that does not do parts.
    std::io::copy(&mut bytes.by_ref().take(skipped), &mut std::io::sink())
        .map_err(|error| broken(format!("GitHub stopped answering: {error}")))?;
    Ok((size, bytes.take(size - from)))
}

/// Ends when the app goes away.
fn hand_on(mut bytes: impl Read, give: &mpsc::Sender<std::io::Result<Bytes>>) {
    loop {
        let mut piece = vec![0; PIECE];
        let piece = match bytes.read(&mut piece) {
            Ok(0) => return,
            Ok(length) => {
                piece.truncate(length);
                Ok(piece.into())
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => Err(error),
        };
        let is_last = piece.is_err();
        if give.blocking_send(piece).is_err() || is_last {
            return;
        }
    }
}

/// The bytes of a file, no faster than the app takes them.
struct Arriving {
    pieces: mpsc::Receiver<std::io::Result<Bytes>>,
    left: u64,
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_release_comes_from_githubs_own_hosts_only() {
        let releases = Url::parse(RELEASES).unwrap();
        let may = |url: &str| is_githubs(&Url::parse(url).unwrap(), &releases);
        assert!(may(
            "https://github.com/RusticStack/Vanish/releases/download/v1/Vanish.zip"
        ));
        assert!(may(
            "https://release-assets.githubusercontent.com/1/2?sig=3"
        ));
        for elsewhere in [
            "http://github.com/RusticStack/Vanish/releases/download/v1/Vanish.zip",
            "http://release-assets.githubusercontent.com/1",
            "https://release-assets.githubusercontent.com:444/1",
            "https://githubusercontent.com.example.com/1",
            "https://notgithubusercontent.com/1",
            "https://github.com.example.com/1",
            "https://127.0.0.1/1",
        ] {
            assert!(!may(elsewhere), "{elsewhere}");
        }
    }
}
