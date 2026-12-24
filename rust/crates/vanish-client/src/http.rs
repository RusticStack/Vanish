//! The one plain HTTP request this client makes: a page of older history.

use bytes::Bytes;
use http_body_util::{BodyExt, Empty, Limited};
use hyper::Request;
use hyper_util::rt::TokioIo;
use tokio::net::TcpStream;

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

pub(crate) async fn get(
    authority: &str,
    target: &str,
    headers: &[(String, String)],
) -> Result<Bytes, HttpError> {
    let stream = TcpStream::connect(authority).await?;
    let (mut sender, connection) =
        hyper::client::conn::http1::handshake(TokioIo::new(stream)).await?;
    // Ends with the response; the sender is dropped when this function returns.
    let driver = tokio::task::spawn_local(connection);
    let mut request = Request::get(target).header("host", authority);
    for (name, value) in headers {
        request = request.header(name, value);
    }
    let response = sender
        .send_request(request.body(Empty::<Bytes>::new())?)
        .await;
    let result = match response {
        Ok(response) if response.status().is_success() => {
            Limited::new(response.into_body(), MAX_BODY)
                .collect()
                .await
                .map(|body| body.to_bytes())
                .map_err(|_| HttpError::Body)
        }
        Ok(response) => Err(HttpError::Status(response.status().as_u16())),
        Err(error) => Err(error.into()),
    };
    driver.abort();
    result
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
