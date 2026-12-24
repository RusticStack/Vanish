//! Plain HTTP requests: pages of older history, and files.

use bytes::Bytes;
use http_body_util::{BodyExt, Empty, Limited};
use hyper::Request;
use hyper::body::{Body, Incoming};
use hyper_util::rt::TokioIo;
use tokio::net::TcpStream;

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
}

/// Every request has a connection of its own: they are few, and long ones must not wait.
async fn send<B>(authority: &str, request: Request<B>) -> Result<Answer, HttpError>
where
    B: Body + 'static,
    B::Data: 'static,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    let stream = TcpStream::connect(authority).await?;
    let (mut sender, connection) =
        hyper::client::conn::http1::handshake(TokioIo::new(stream)).await?;
    let driver = Driver(tokio::task::spawn_local(connection));
    let response = sender.send_request(request).await?;
    Ok(Answer {
        response,
        _driver: driver,
    })
}

pub(crate) async fn get(
    authority: &str,
    target: &str,
    headers: &[(String, String)],
) -> Result<Bytes, HttpError> {
    let mut request = Request::get(target).header("host", authority);
    for (name, value) in headers {
        request = request.header(name, value);
    }
    let mut answer = send(authority, request.body(Empty::<Bytes>::new())?).await?;
    if !answer.status().is_success() {
        return Err(HttpError::Status(answer.status().as_u16()));
    }
    Limited::new(answer.body_mut(), MAX_BODY)
        .collect()
        .await
        .map(|body| body.to_bytes())
        .map_err(|_| HttpError::Body)
}

/// A request to the server itself, with what every one of them carries.
fn to_server(
    server: &ServerTarget,
    request: hyper::http::request::Builder,
) -> Result<(String, hyper::http::request::Builder), HttpError> {
    let authority = authority(&server.url).ok_or(HttpError::Address)?;
    let (name, value) = crate::connection::APP_HEADER;
    let mut request = request.header("host", authority).header(name, value);
    for (name, value) in server.credential_headers() {
        request = request.header(name, value);
    }
    Ok((authority.to_owned(), request))
}

pub(crate) async fn open(server: &ServerTarget, path: &str) -> Result<Answer, HttpError> {
    let (authority, request) = to_server(server, Request::get(path))?;
    send(&authority, request.body(Empty::<Bytes>::new())?).await
}

pub(crate) async fn post<B>(
    server: &ServerTarget,
    path: &str,
    mime_type: &str,
    body: B,
) -> Result<Answer, HttpError>
where
    B: Body + 'static,
    B::Data: 'static,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    let (authority, request) = to_server(server, Request::post(path))?;
    send(
        &authority,
        request.header("content-type", mime_type).body(body)?,
    )
    .await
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
