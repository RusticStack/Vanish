//! Sign-in and sign-out through `agy`'s own commands. The link and the code pass through; no
//! token is seen, stored or read.
//!
//! Replaces `codeLogin` in `Drivers/AntigravityDriver.ts` and the logout of `AntigravityAuth.ts`.

use std::time::Duration;

use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::ChildStdout;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::{Instant, timeout_at};
use url::Url;

use crate::agent::initialize_params;
use crate::error::Error;
use crate::process::{self, Launch, Process};
use crate::rpc::{self, Incoming};
use crate::session::ClientInfo;

/// How long the user has to finish signing in.
const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);
const LOGOUT_TIMEOUT: Duration = Duration::from_secs(90);
const MAX_URL_BYTES: usize = 16 * 1024;
/// Where `agy acp --login` sends Google; the page shows a code the user pastes back.
const REDIRECT_URI: &str = "https://antigravity.google/oauth-callback";
/// Output read before the link, far more than `agy` prints.
const MAX_OUTPUT_BYTES: u64 = 256 * 1024;

fn invalid(message: &str) -> Error {
    Error::Invalid(message.into())
}

/// A sign-in that waits for the user. Dropping it stops `agy`.
#[derive(Debug)]
pub struct Login {
    url: String,
    state: String,
    code: oneshot::Sender<String>,
    done: JoinHandle<Result<(), Error>>,
}

/// The `state` of a link that is a Google sign-in with a pasted code.
pub(crate) fn link_state(link: &str) -> Option<String> {
    if link.len() > MAX_URL_BYTES || link.contains(char::is_whitespace) {
        return None;
    }
    let url = Url::parse(link).ok()?;
    let only = |name: &str| {
        let mut values = url.query_pairs().filter(|(key, _)| key == name);
        let value = values.next()?.1.into_owned();
        values.next().is_none().then_some(value)
    };
    let state = only("state")?;
    let google = url.scheme() == "https"
        && url.host_str() == Some("accounts.google.com")
        && url.port().is_none()
        && url.path() == "/o/oauth2/auth"
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none();
    let code_flow = only("redirect_uri")? == REDIRECT_URI && only("response_type")? == "code";
    let plain_state =
        !state.is_empty() && state.len() <= 512 && !state.contains(char::is_whitespace);
    (google && code_flow && plain_state).then_some(state)
}

/// What `agy` may be given: the code the page shows, or that page's URL for this sign-in.
pub(crate) fn accepted_response<'a>(state: &str, response: &'a str) -> Option<&'a str> {
    let value = response.trim();
    let code = !value.is_empty()
        && value.len() <= 2_048
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_./~-".contains(&byte));
    if code {
        return Some(value);
    }
    if value.len() > MAX_URL_BYTES || value.contains(char::is_whitespace) {
        return None;
    }
    let url = Url::parse(value).ok()?;
    let only = |name: &str| {
        let mut values = url.query_pairs().filter(|(key, _)| key == name);
        let found = values.next()?.1.into_owned();
        values.next().is_none().then_some(found)
    };
    let page = format!("{}{}", url.origin().ascii_serialization(), url.path());
    let ours = page == REDIRECT_URI
        && url.username().is_empty()
        && url.password().is_none()
        && only("state")? == state
        && !only("code")?.is_empty();
    ours.then_some(value)
}

impl Login {
    /// Starts `agy acp --login` and waits for its sign-in link.
    ///
    /// # Errors
    ///
    /// When `agy` cannot start or prints no valid link within five minutes.
    pub async fn start(launch: &Launch) -> Result<Self, Error> {
        if launch.auth_method.is_some() {
            return Err(invalid(
                "An API key or Agent Platform sign-in needs no Google sign-in.",
            ));
        }
        let mut launch = launch.clone();
        launch.args.push("--login".into());
        // Without a display it prints the link only, instead of opening a browser here.
        launch.env.retain(|name, _| {
            !["DISPLAY", "WAYLAND_DISPLAY"]
                .iter()
                .any(|removed| name.eq_ignore_ascii_case(removed))
        });
        let spawned = process::spawn(&launch)?;
        let deadline = Instant::now() + LOGIN_TIMEOUT;
        let mut output = BufReader::new(spawned.stdout.take(MAX_OUTPUT_BYTES));
        let stopped = || Error::Transport("Antigravity sign-in stopped unexpectedly.".into());
        let mut line = Vec::new();
        let url = loop {
            line.clear();
            let read = timeout_at(deadline, output.read_until(b'\n', &mut line))
                .await
                .map_err(|_| stopped())?
                .map_err(|_| stopped())?;
            if read == 0 {
                return Err(stopped());
            }
            let text = String::from_utf8_lossy(&line);
            if text.trim().starts_with("https://accounts.google.com/") {
                break text.trim().to_owned();
            }
        };
        let state = link_state(&url)
            .ok_or_else(|| invalid("Antigravity returned an invalid Google sign-in URL."))?;
        let (code, receive) = oneshot::channel();
        let done = tokio::spawn(finish_process(
            spawned.process,
            spawned.stdin,
            output.into_inner().into_inner(),
            receive,
            deadline,
        ));
        Ok(Self {
            url,
            state,
            code,
            done,
        })
    }

    /// The link the user opens to sign in.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Whether the user's input is a code of this sign-in, so that they can be asked again.
    #[must_use]
    pub fn accepts(&self, response: &str) -> bool {
        accepted_response(&self.state, response).is_some()
    }

    /// Passes the code from the sign-in page to `agy` and waits for it to finish.
    ///
    /// # Errors
    ///
    /// When the response is not a code of this sign-in or `agy` does not accept it.
    pub async fn finish(self, response: &str) -> Result<(), Error> {
        let response = accepted_response(&self.state, response).ok_or_else(|| {
            invalid("Paste the code from the Antigravity page, or that page's address.")
        })?;
        // A closed channel means the process already ended; its result says how.
        let _ = self.code.send(response.to_owned());
        self.done
            .await
            .map_err(|_| Error::Transport("Antigravity sign-in stopped unexpectedly.".into()))?
    }
}

async fn finish_process(
    mut process: Process,
    mut stdin: tokio::process::ChildStdin,
    mut stdout: ChildStdout,
    code: oneshot::Receiver<String>,
    deadline: Instant,
) -> Result<(), Error> {
    let failed = || {
        Error::Transport("Antigravity could not finish Google sign-in. Start sign-in again.".into())
    };
    let work = async {
        // Dropping the handle drops the sender, which ends the sign-in.
        let code = code.await.map_err(|_| failed())?;
        let line = format!("{code}\n");
        // `agy` may exit without reading; its status decides.
        let _ = stdin.write_all(line.as_bytes()).await;
        let _ = stdin.flush().await;
        drop(stdin);
        // Output is drained so that `agy` can exit.
        let mut sink = tokio::io::sink();
        let _ = tokio::io::copy(&mut stdout, &mut sink).await;
        match process.wait().await {
            Some(0) => Ok(()),
            _ => Err(failed()),
        }
    };
    let result = timeout_at(deadline, work)
        .await
        .unwrap_or_else(|_| Err(failed()));
    process.kill().await;
    result
}

/// Signs the account of `launch` out with the agent's own ACP `logout`.
///
/// # Errors
///
/// When the agent does not offer sign-out or it fails.
pub async fn logout(launch: &Launch) -> Result<(), Error> {
    let spawned = process::spawn(launch)?;
    let mut process = spawned.process;
    let (mut writer, mut incoming) = rpc::connect(spawned.stdout, spawned.stdin);
    let failed = || Error::Transport("Antigravity sign-out failed. Try again.".into());
    let work = async {
        let mut id = writer.request(
            "initialize",
            initialize_params(&ClientInfo::default(), true),
        )?;
        let mut initialized = false;
        loop {
            match incoming.recv().await {
                Some(Incoming::Response { id: got, result }) if got == id => {
                    let result = result?;
                    if initialized {
                        return Ok(());
                    }
                    if result["agentCapabilities"]["auth"]["logout"].is_null() {
                        return Err(invalid("This Antigravity release cannot sign out."));
                    }
                    initialized = true;
                    id = writer.request("logout", json!({}))?;
                }
                Some(Incoming::Closed(_)) | None => return Err(failed()),
                Some(_) => {}
            }
        }
    };
    let result = timeout_at(Instant::now() + LOGOUT_TIMEOUT, work)
        .await
        .unwrap_or_else(|_| Err(Error::Transport("Antigravity sign-out timed out.".into())));
    process.kill().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINK: &str = "https://accounts.google.com/o/oauth2/auth?response_type=code&state=abc&redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback";

    #[test]
    fn only_a_google_code_link_is_passed_on() {
        assert_eq!(link_state(LINK).as_deref(), Some("abc"));
        for link in [
            LINK.replace("accounts.google.com", "accounts.google.com.example"),
            LINK.replace("/o/oauth2/auth", "/o/oauth2/v2/auth"),
            LINK.replace("antigravity.google", "example.com"),
            format!("{LINK}&state=two"),
            format!("{LINK}#x"),
        ] {
            assert_eq!(link_state(&link), None, "{link}");
        }
    }

    #[test]
    fn a_response_is_a_code_or_this_sign_ins_page() {
        assert_eq!(accepted_response("abc", " 4/0Ab-c_d~ "), Some("4/0Ab-c_d~"));
        let page = "https://antigravity.google/oauth-callback?code=1&state=abc";
        assert_eq!(accepted_response("abc", page), Some(page));
        for response in [
            "two words",
            "line\nbreak",
            "",
            "https://antigravity.google/oauth-callback?code=1&state=other",
            "https://example.com/oauth-callback?code=1&state=abc",
        ] {
            assert_eq!(accepted_response("abc", response), None, "{response}");
        }
    }
}
