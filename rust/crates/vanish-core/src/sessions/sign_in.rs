//! What the bridges need for a program's own sign-in to one of its MCP servers. The program asks for
//! the sign-in and keeps the token; Vanish only carries the page's address to the user and the
//! address their browser came back to.

use std::io;
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use url::{Host, Url};

use crate::model::{ProviderError, ProviderErrorKind};

const LONGEST: usize = 16_384;
const DELIVERY: Duration = Duration::from_secs(10);

/// An error whose text is for the user.
pub(super) fn refused(detail: impl Into<String>) -> ProviderError {
    ProviderError::new(ProviderErrorKind::McpSignIn, detail)
}

pub(super) fn not_reconnected(server: &str) -> String {
    format!("Signed in, but {server} didn't reconnect. Restart the agent session to use it.")
}

/// An address copied from an address bar, which can hide its `http://`.
pub(super) fn pasted_url(value: &str) -> Option<Url> {
    let pasted = value.trim();
    let scheme = pasted.split_once("://").is_some_and(|(scheme, _)| {
        scheme.starts_with(|first: char| first.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
    });
    if scheme {
        Url::parse(pasted).ok()
    } else {
        Url::parse(&format!("http://{pasted}")).ok()
    }
}

/// The address a sign-in page sent the browser to, if it answers this sign-in: the address it was
/// given, its one state, and one code or one error.
pub(super) fn callback_url(value: &str, redirect: &Url, state: &str) -> Option<Url> {
    let callback = pasted_url(value).filter(|_| value.len() <= LONGEST)?;
    let all = |name: &str| -> Vec<String> {
        let pairs = callback.query_pairs().filter(|(own, _)| own == name);
        pairs.map(|(_, value)| value.into_owned()).collect()
    };
    let one = |values: &[String]| matches!(values, [value] if !value.is_empty());
    let (codes, errors) = (all("code"), all("error"));
    let answers = callback.origin() == redirect.origin()
        && callback.path() == redirect.path()
        && callback.username().is_empty()
        && callback.password().is_none()
        && callback.fragment().is_none_or(str::is_empty)
        && all("state") == [state]
        && ((one(&codes) && errors.is_empty()) || (one(&errors) && codes.is_empty()));
    answers.then_some(callback)
}

/// Whether only this computer answers at the address.
pub(super) fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

/// Opens the program's own page on this computer, as the browser would have. Whether it answered.
pub(super) async fn deliver(callback: &Url) -> bool {
    let request = async {
        let missing = || io::Error::from(io::ErrorKind::InvalidInput);
        let host = callback.host_str().ok_or_else(missing)?;
        let port = callback.port_or_known_default().ok_or_else(missing)?;
        let bare = host.trim_start_matches('[').trim_end_matches(']');
        let mut socket = TcpStream::connect((bare, port)).await?;
        let query = callback.query().unwrap_or_default();
        let head = format!(
            "GET {}?{query} HTTP/1.1\r\nHost: {host}:{port}\r\nAccept: */*\r\nConnection: close\r\n\r\n",
            callback.path(),
        );
        socket.write_all(head.as_bytes()).await?;
        let mut answer = [0; 5];
        socket.read_exact(&mut answer).await?;
        io::Result::Ok(answer == *b"HTTP/")
    };
    matches!(tokio::time::timeout(DELIVERY, request).await, Ok(Ok(true)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const REDIRECT: &str = "http://127.0.0.1:4000/callback/x";

    fn answers(value: &str) -> bool {
        callback_url(value, &Url::parse(REDIRECT).unwrap(), "s1").is_some()
    }

    #[test]
    fn only_the_answer_of_this_sign_in_is_taken() {
        assert!(answers("http://127.0.0.1:4000/callback/x?code=a&state=s1"));
        assert!(answers(
            " 127.0.0.1:4000/callback/x?state=s1&error=access_denied "
        ));
        for other in [
            "http://127.0.0.1:4001/callback/x?code=a&state=s1",
            "https://127.0.0.1:4000/callback/x?code=a&state=s1",
            "http://127.0.0.1:4000/callback/y?code=a&state=s1",
            "http://u:p@127.0.0.1:4000/callback/x?code=a&state=s1",
            "http://127.0.0.1:4000/callback/x?code=a&state=s2",
            "http://127.0.0.1:4000/callback/x?code=a&state=s1&state=s1",
            "http://127.0.0.1:4000/callback/x?code=a&code=b&state=s1",
            "http://127.0.0.1:4000/callback/x?code=a&error=b&state=s1",
            "http://127.0.0.1:4000/callback/x?code=&state=s1",
            "http://127.0.0.1:4000/callback/x?state=s1",
            "not an address",
            "",
        ] {
            assert!(!answers(other), "{other}");
        }
    }
}
