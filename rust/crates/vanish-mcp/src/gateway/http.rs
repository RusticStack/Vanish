//! The client for the user's MCP servers and their sign-in servers. A token goes nowhere but to
//! the address it is for: no redirect is followed.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use reqwest::Url;
use reqwest::redirect::Policy;
use rmcp::transport::auth::{
    OAuthHttpClient, OAuthHttpClientError, OAuthHttpClientFuture, OAuthHttpRequest,
};
use serde_json::Value;

/// Metadata and tokens are small.
const MAX_SIGN_IN_ANSWER: usize = 256 * 1024;
pub(super) const TIMEOUT: Duration = Duration::from_secs(15);

/// The error codes of RFC 6749. Anything else a server sends is not shown.
const CODES: [&str; 9] = [
    "invalid_request",
    "invalid_client",
    "invalid_grant",
    "unauthorized_client",
    "unsupported_grant_type",
    "invalid_scope",
    "access_denied",
    "server_error",
    "temporarily_unavailable",
];

/// Where a credential may be sent: HTTPS anywhere, plain HTTP only to this computer. An address
/// with a user name would carry another credential.
pub(super) fn destination(address: &str) -> Option<Url> {
    let url = Url::parse(address).ok()?;
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let host = url.host_str()?;
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let here = bare == "localhost"
        || bare.ends_with(".localhost")
        || bare
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback());
    match url.scheme() {
        "https" => Some(url),
        "http" if here => Some(url),
        _ => None,
    }
}

/// Made at the first use: without such servers it costs nothing.
#[derive(Default)]
pub(super) struct Client(OnceLock<reqwest::Client>);

impl Client {
    pub(super) fn get(&self) -> reqwest::Result<reqwest::Client> {
        if let Some(client) = self.0.get() {
            return Ok(client.clone());
        }
        let client = reqwest::Client::builder()
            .redirect(Policy::none())
            .connect_timeout(TIMEOUT)
            .user_agent("Vanish")
            .build()?;
        Ok(self.0.get_or_init(|| client).clone())
    }
}

/// How the last request of a sign-in ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Outcome {
    #[default]
    Answered,
    /// With an error code of [`CODES`], or "" for any other refusal.
    Refused(&'static str),
    Unreachable,
    /// The server's certificate is not trusted.
    Untrusted,
}

/// The requests of one sign-in. The crate's errors can hold what a server wrote, so what happened
/// is noted here instead of read from them.
pub(super) struct SignInClient {
    client: reqwest::Client,
    last: Arc<Mutex<Outcome>>,
}

/// Reads how the last request of a [`SignInClient`] ended.
#[derive(Clone, Default)]
pub(super) struct Last(Arc<Mutex<Outcome>>);

impl Last {
    pub(super) fn outcome(&self) -> Outcome {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl SignInClient {
    pub(super) fn new(client: reqwest::Client) -> (Self, Last) {
        let last = Last::default();
        let this = Self {
            client,
            last: Arc::clone(&last.0),
        };
        (this, last)
    }

    fn note(&self, outcome: Outcome) {
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = outcome;
    }

    async fn send(
        &self,
        request: http::Request<Vec<u8>>,
    ) -> Result<http::Response<Vec<u8>>, OAuthHttpClientError> {
        if destination(&request.uri().to_string()).is_none() {
            return Err("a sign-in goes only to an HTTPS address".into());
        }
        let mut response = self.client.execute(request.try_into()?).await?;
        let mut answer = http::Response::builder().status(response.status());
        if let Some(headers) = answer.headers_mut() {
            headers.clone_from(response.headers());
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            if body.len() + chunk.len() > MAX_SIGN_IN_ANSWER {
                return Err("the answer is too large".into());
            }
            body.extend_from_slice(&chunk);
        }
        Ok(answer.body(body)?)
    }
}

/// The code of a refused request, as far as it is a known one.
fn refusal(body: &[u8]) -> &'static str {
    let body: Option<Value> = serde_json::from_slice(body).ok();
    let sent = body.as_ref().and_then(|body| body.get("error")?.as_str());
    CODES
        .into_iter()
        .find(|code| Some(*code) == sent)
        .unwrap_or_default()
}

/// Whether the certificate is why a request failed.
pub(super) fn untrusted(error: &(dyn std::error::Error + 'static)) -> bool {
    let mut next = Some(error);
    while let Some(error) = next {
        if error.to_string().contains("invalid peer certificate") {
            return true;
        }
        next = error.source();
    }
    false
}

impl OAuthHttpClient for SignInClient {
    fn execute(&self, request: OAuthHttpRequest) -> OAuthHttpClientFuture<'_> {
        Box::pin(async move {
            let answer = tokio::time::timeout(TIMEOUT, self.send(request.request)).await;
            let answer = answer.unwrap_or_else(|_| Err("no answer in time".into()));
            self.note(match &answer {
                Ok(answer) if answer.status().is_success() => Outcome::Answered,
                Ok(answer) => Outcome::Refused(refusal(answer.body())),
                Err(error) if untrusted(error.as_ref()) => Outcome::Untrusted,
                Err(_) => Outcome::Unreachable,
            });
            answer
        })
    }
}

#[cfg(test)]
mod tests {
    use super::destination;

    #[test]
    fn a_credential_goes_only_to_safe_addresses() {
        for good in [
            "https://mcp.example/mcp",
            "http://localhost:3000/mcp",
            "http://app.localhost/",
            "http://127.0.0.2:1/",
            "http://[::1]:8080/x",
        ] {
            assert!(destination(good).is_some(), "{good}");
        }
        for bad in [
            "http://mcp.example/mcp",
            "http://192.168.1.2/mcp",
            "https://user@mcp.example/",
            "https://:word@mcp.example/",
            "ftp://localhost/",
            "mcp.example",
            "${ADDRESS}/mcp",
        ] {
            assert!(destination(bad).is_none(), "{bad}");
        }
    }
}
