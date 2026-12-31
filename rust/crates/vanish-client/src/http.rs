//! Plain HTTP requests: pages of older history, and files.

use bytes::Bytes;
use http_body_util::{BodyExt, Empty, Limited};
use hyper::Request;
use hyper::body::{Body, Incoming};
use hyper::http::header::RANGE;
use hyper::http::request::Builder;
use hyper::upgrade::Upgraded;
use hyper_util::rt::TokioIo;

use crate::ServerTarget;

/// Larger than any history page the server builds.
const MAX_BODY: usize = 64 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub(crate) enum HttpError {
    #[error("could not reach the server: {0}")]
    Io(#[from] std::io::Error),
    #[error("the request failed: {0}")]
    Http(#[from] hyper::Error),
    #[error("the request could not be built: {0}")]
    Request(#[from] hyper::http::Error),
    #[error("the server's address is not understood")]
    Address,
    #[error("the server answered {0}")]
    Status(u16),
    /// Vanish answers and does not let this device in.
    #[error("{message}")]
    NotLetIn { code: String, message: String },
    #[error("the answer could not be read")]
    Body,
}

/// `host:port` of a `ws://` address.
pub(crate) fn authority(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("ws://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    (!authority.is_empty()).then_some(authority)
}

/// Percent-encodes one path segment or query value.
pub(crate) fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Moves the bytes of one connection, for as long as it is held.
struct Driver(tokio::task::JoinHandle<hyper::Result<()>>);

impl Drop for Driver {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// An answer whose body may still be on its way; dropping it closes the connection.
pub(crate) struct Answer {
    response: hyper::Response<Incoming>,
    _driver: Driver,
}

impl Answer {
    pub fn status(&self) -> hyper::StatusCode {
        self.response.status()
    }

    pub fn body(&self) -> &Incoming {
        self.response.body()
    }

    pub fn body_mut(&mut self) -> &mut Incoming {
        self.response.body_mut()
    }

    /// The whole body, which must not be larger than `most`.
    pub async fn read(mut self, most: usize) -> Result<Bytes, HttpError> {
        Limited::new(self.body_mut(), most)
            .collect()
            .await
            .map(|body| body.to_bytes())
            .map_err(|_| HttpError::Body)
    }
}

/// The request with what every one carries, and where it goes.
fn addressed(server: &ServerTarget, request: Builder) -> Result<(&str, Builder), HttpError> {
    let authority = authority(&server.url).ok_or(HttpError::Address)?;
    let (name, value) = crate::connection::APP_HEADER;
    Ok((
        authority,
        request.header("host", authority).header(name, value),
    ))
}

/// Every request has a connection of its own: they are few, and long ones must not wait.
async fn ask<B>(server: &ServerTarget, request: Builder, body: B) -> Result<Answer, HttpError>
where
    B: Body + 'static,
    B::Data: Send,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    let (authority, request) = addressed(server, request)?;
    let stream = crate::reach::connect(authority, server.reach).await?;
    let (mut sender, connection) =
        hyper::client::conn::http1::handshake(TokioIo::new(stream)).await?;
    let driver = Driver(tokio::task::spawn_local(connection));
    let response = sender.send_request(request.body(body)?).await?;
    Ok(Answer {
        response,
        _driver: driver,
    })
}

/// The words of a server that refuses, or only the status of something else that does.
async fn why_not(answer: &mut Answer) -> HttpError {
    #[derive(serde::Deserialize)]
    struct Why {
        code: String,
        message: String,
    }
    let body = Limited::new(answer.body_mut(), 4096).collect().await;
    match body
        .ok()
        .and_then(|body| serde_json::from_slice(&body.to_bytes()).ok())
    {
        Some(Why { code, message }) => HttpError::NotLetIn { code, message },
        None => HttpError::Status(answer.status().as_u16()),
    }
}

/// The whole answer, asked for with `headers` beside what every request carries.
pub(crate) async fn get(
    server: &ServerTarget,
    path: &str,
    headers: &[(String, String)],
) -> Result<Bytes, HttpError> {
    let mut request = Request::get(path);
    for (name, value) in headers {
        request = request.header(name, value);
    }
    let mut answer = ask(server, request, Empty::<Bytes>::new()).await?;
    if answer.status() == hyper::StatusCode::FORBIDDEN {
        return Err(why_not(&mut answer).await);
    }
    if !answer.status().is_success() {
        return Err(HttpError::Status(answer.status().as_u16()));
    }
    let limit = if path == "/.well-known/vanish/environment" {
        64 * 1024
    } else {
        MAX_BODY
    };
    answer.read(limit).await
}

/// A connection that carries the bytes of `protocol` from here on.
pub(crate) async fn upgrade(
    server: &ServerTarget,
    path: &str,
    protocol: &str,
) -> Result<Upgraded, HttpError> {
    let request = Request::get(path)
        .header("connection", "upgrade")
        .header("upgrade", protocol);
    let (authority, request) = addressed(server, request)?;
    let stream = crate::reach::connect(authority, server.reach).await?;
    let (mut sender, connection) =
        hyper::client::conn::http1::handshake(TokioIo::new(stream)).await?;
    let _driver = Driver(tokio::task::spawn_local(connection.with_upgrades()));
    let mut response = sender
        .send_request(request.body(Empty::<Bytes>::new())?)
        .await?;
    if response.status() != hyper::StatusCode::SWITCHING_PROTOCOLS {
        return Err(HttpError::Status(response.status().as_u16()));
    }
    Ok(hyper::upgrade::on(&mut response).await?)
}

/// Asks the server itself, with what every request to it carries.
pub(crate) async fn open(server: &ServerTarget, path: &str) -> Result<Answer, HttpError> {
    ask(server, Request::get(path), Empty::<Bytes>::new()).await
}

/// As [`open`], but only what follows the first `from` bytes, when the server can do that.
pub(crate) async fn open_from(
    server: &ServerTarget,
    path: &str,
    from: u64,
) -> Result<Answer, HttpError> {
    let mut request = Request::get(path);
    if from > 0 {
        request = request.header(RANGE, format!("bytes={from}-"));
    }
    ask(server, request, Empty::<Bytes>::new()).await
}

/// Gives the server something, as [`open`] asks for something.
pub(crate) async fn post<B>(server: &ServerTarget, path: &str, body: B) -> Result<Answer, HttpError>
where
    B: Body + 'static,
    B::Data: Send,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    ask(server, Request::post(path), body).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_and_values() {
        assert_eq!(
            authority("ws://127.0.0.1:1234/ws?x=1"),
            Some("127.0.0.1:1234")
        );
        assert_eq!(authority("ws://[::1]:80"), Some("[::1]:80"));
        assert_eq!(authority("wss://host"), None);
        assert_eq!(encode("a b/c:1"), "a%20b%2Fc%3A1");
    }
}
