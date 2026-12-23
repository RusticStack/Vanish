//! OpenAI's "Sign in with ChatGPT" for apps: OpenAI issues a token to *this* app, which the
//! user can give to `codex app-server` to spend their ChatGPT plan.
//!
//! Written from <https://developers.openai.com/siwc/token-sharing-open-source> and its
//! sub-pages. Nothing here touches Codex's own sign-in or files.

use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use aws_lc_rs::digest::{SHA256, digest};
use aws_lc_rs::rand::{SecureRandom as _, SystemRandom};
use aws_lc_rs::signature::{RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as BASE64URL;
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::{TcpListener, TcpStream};

use crate::launch::Launch;
use crate::vault::Vault;

const RESOURCE: &str = "https://api.openai.com/v1";
const SCOPES: &str =
    "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
/// The scope that lets the token spend the user's plan.
const PLAN_SCOPE: &str = "chatgpt.tokens.use.direct";
/// The client id that asks OpenAI to register this app for the signing-in user.
const REGISTER_CLIENT: &str = "dynamic_agent_client";
/// Matches the `clientInfo` name this app gives Codex.
const AGENT_NAME: &str = "vanish";
const CALLBACK_PATH: &str = "/auth/callback";
const HOST_ID_FILE: &str = "host-id";
const RECORD_SUFFIX: &str = ".account";
/// Refresh this long before the access token expires.
const EXPIRY_MARGIN: SignedDuration = SignedDuration::from_mins(5);
const HTTP_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REQUEST_LINE: u64 = 16 * 1024;
/// The provider id the Codex config overrides declare.
const PROVIDER: &str = "openai_chatgpt_plan";
/// The variable Codex reads the access token from, as OpenAI documents it.
const TOKEN_VARIABLE: &str = "ACCESS_TOKEN";

/// Where the flow talks to. Always OpenAI outside tests.
#[derive(Debug, Clone)]
struct Endpoints {
    issuer: String,
    authorize: String,
    token: String,
    revoke: String,
    jwks: String,
}

impl Endpoints {
    fn openai() -> Self {
        let issuer = "https://auth.openai.com";
        Self {
            issuer: issuer.to_owned(),
            authorize: format!("{issuer}/api/accounts/authorize"),
            token: format!("{issuer}/api/accounts/oauth/token"),
            revoke: format!("{issuer}/api/accounts/oauth/revoke"),
            jwks: format!("{issuer}/.well-known/jwks.json"),
        }
    }
}

/// Why signing in or getting a token failed. Never carries a token.
#[derive(Debug, thiserror::Error)]
pub enum SignInError {
    #[error("ChatGPT sign-in could not read or write its protected storage.")]
    Storage(#[source] std::io::Error),
    #[error("ChatGPT sign-in could not listen for the browser's answer.")]
    Callback(#[source] std::io::Error),
    #[error("ChatGPT sign-in was declined: {0}")]
    Declined(String),
    #[error("ChatGPT sign-in did not finish the app registration. Start again.")]
    Incomplete,
    #[error("Could not reach OpenAI.")]
    Unreachable,
    #[error("OpenAI refused the request with status {status}.")]
    Refused {
        status: u16,
        /// OpenAI's error code, when it gave one.
        code: Option<String>,
    },
    #[error("OpenAI's answer could not be verified: {0}.")]
    Invalid(&'static str),
    #[error("Sign in with ChatGPT again.")]
    SignedOut,
    #[error("ChatGPT plan usage is not allowed for this sign-in.")]
    NoPlanUsage,
}

/// A signed-in account. Holds no token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatGptAccount {
    /// The app registration issued for this account; names it in later calls.
    pub client_id: String,
    pub email: Option<String>,
    /// Whether the token may spend the ChatGPT plan.
    pub plan_usage: bool,
    pub signed_in: bool,
}

/// The stored record. Deliberately not `Debug`: it holds tokens.
#[derive(Serialize, Deserialize)]
struct Record {
    client_id: String,
    subject: String,
    email: Option<String>,
    id_token: Option<String>,
    access_token: Option<String>,
    refresh_token: Option<String>,
    scopes: Vec<String>,
    expires_at: Option<Timestamp>,
}

impl Record {
    fn account(&self) -> ChatGptAccount {
        ChatGptAccount {
            client_id: self.client_id.clone(),
            email: self.email.clone(),
            plan_usage: self.scopes.iter().any(|scope| scope == PLAN_SCOPE),
            signed_in: self.refresh_token.is_some(),
        }
    }

    fn sign_out(&mut self) {
        self.access_token = None;
        self.refresh_token = None;
        self.expires_at = None;
    }
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: Option<String>,
    id_token: Option<String>,
    scope: Option<String>,
    expires_in: i64,
}

/// A sign-in waiting for the browser. Dropping it cancels.
pub struct SignInAttempt {
    url: String,
    listener: TcpListener,
    redirect_uri: String,
    state: String,
    nonce: String,
    verifier: String,
    /// Set when an existing registration signs in again.
    client_id: Option<String>,
}

impl SignInAttempt {
    /// The page to open in the user's browser. It may carry an id token: do not log it.
    pub fn url(&self) -> &str {
        &self.url
    }
}

struct Inner {
    vault: Vault,
    agent: ureq::Agent,
    endpoints: Endpoints,
    /// Refresh tokens rotate, so only one refresh may run at a time.
    refreshing: tokio::sync::Mutex<()>,
}

/// Sign-in state kept in one directory this app owns.
#[derive(Clone)]
pub struct ChatGptSignIn(Arc<Inner>);

fn random<const N: usize>() -> Result<[u8; N], SignInError> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| SignInError::Invalid("no random numbers available"))?;
    Ok(bytes)
}

fn secret() -> Result<String, SignInError> {
    Ok(BASE64URL.encode(random::<32>()?))
}

fn uuid() -> Result<String, SignInError> {
    let mut bytes = random::<16>()?;
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let mut out = String::with_capacity(36);
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            out.push('-');
        }
        let _ = write!(out, "{byte:02x}");
    }
    Ok(out)
}

fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

fn percent_decode(value: &str) -> String {
    let mut bytes = value.bytes();
    let mut out = Vec::with_capacity(value.len());
    while let Some(byte) = bytes.next() {
        match byte {
            b'+' => out.push(b' '),
            b'%' => {
                let digit = |b: Option<u8>| b.and_then(|b| char::from(b).to_digit(16));
                match (digit(bytes.next()), digit(bytes.next())) {
                    (Some(high), Some(low)) => {
                        out.push(u8::try_from(high * 16 + low).unwrap_or(b'?'));
                    }
                    _ => out.push(b'%'),
                }
            }
            other => out.push(other),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A registration id is used as a file name.
fn record_name(client_id: &str) -> Result<String, SignInError> {
    let safe = !client_id.is_empty()
        && client_id.len() <= 128
        && client_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte));
    if safe {
        Ok(format!("{client_id}{RECORD_SUFFIX}"))
    } else {
        Err(SignInError::Invalid("unexpected client id"))
    }
}

fn parse<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, SignInError> {
    serde_json::from_str(text).map_err(|_| SignInError::Invalid("unexpected response"))
}

/// Sends a request and returns the body of a successful answer.
fn exchange(
    agent: &ureq::Agent,
    url: &str,
    form: Option<&[(&str, &str)]>,
) -> Result<String, SignInError> {
    let response = match form {
        Some(form) => agent.post(url).send_form(form.iter().copied()),
        None => agent.get(url).call(),
    };
    let mut response = response.map_err(|_| SignInError::Unreachable)?;
    let status = response.status().as_u16();
    let body = response
        .body_mut()
        .read_to_string()
        .map_err(|_| SignInError::Unreachable)?;
    if (200..300).contains(&status) {
        return Ok(body);
    }
    let error: Value = serde_json::from_str(&body).unwrap_or_default();
    let code = error["error"]["code"]
        .as_str()
        .or_else(|| error["error"].as_str())
        .map(str::to_owned);
    Err(SignInError::Refused { status, code })
}

impl Inner {
    async fn request(
        self: &Arc<Self>,
        url: String,
        form: Option<Vec<(&'static str, String)>>,
    ) -> Result<String, SignInError> {
        let agent = self.agent.clone();
        let sent = tokio::task::spawn_blocking(move || {
            let form: Option<Vec<(&str, &str)>> = form
                .as_ref()
                .map(|form| form.iter().map(|(k, v)| (*k, v.as_str())).collect());
            exchange(&agent, &url, form.as_deref())
        });
        sent.await.map_err(|_| SignInError::Unreachable)?
    }

    fn load(&self, client_id: &str) -> Result<Option<Record>, SignInError> {
        let name = record_name(client_id)?;
        let Some(bytes) = self.vault.read(&name).map_err(SignInError::Storage)? else {
            return Ok(None);
        };
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| SignInError::SignedOut)
    }

    fn save(&self, record: &Record) -> Result<(), SignInError> {
        let name = record_name(&record.client_id)?;
        let bytes = serde_json::to_vec(record)
            .map_err(|_| SignInError::Invalid("record could not be written"))?;
        self.vault
            .write(&name, &bytes)
            .map_err(SignInError::Storage)
    }

    /// Stable, opaque and random: it identifies this install, not the user.
    fn host_id(&self) -> Result<String, SignInError> {
        let stored = self
            .vault
            .read(HOST_ID_FILE)
            .map_err(SignInError::Storage)?;
        if let Some(id) = stored.and_then(|bytes| String::from_utf8(bytes).ok()) {
            return Ok(id);
        }
        let id = format!("urn:uuid:{}", uuid()?);
        self.vault
            .write(HOST_ID_FILE, id.as_bytes())
            .map_err(SignInError::Storage)?;
        Ok(id)
    }

    /// The claims of an id token, after checking signature, issuer, audience and expiry.
    async fn verify(self: &Arc<Self>, token: &str, client_id: &str) -> Result<Value, SignInError> {
        let invalid = SignInError::Invalid;
        let mut parts = token.split('.');
        let (Some(header), Some(payload), Some(signature), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(invalid("malformed id token"));
        };
        let decode = |part: &str| {
            BASE64URL
                .decode(part)
                .map_err(|_| SignInError::Invalid("malformed id token"))
        };
        let json = |part: &str| -> Result<Value, SignInError> {
            serde_json::from_slice(&decode(part)?).map_err(|_| invalid("malformed id token"))
        };
        let head = json(header)?;
        if head["alg"] != "RS256" {
            return Err(invalid("unexpected signature algorithm"));
        }
        let keys: Value = parse(&self.request(self.endpoints.jwks.clone(), None).await?)?;
        let key = keys["keys"]
            .as_array()
            .and_then(|keys| keys.iter().find(|key| key["kid"] == head["kid"]))
            .ok_or(invalid("unknown signing key"))?;
        let component = |name: &str| decode(key[name].as_str().unwrap_or_default());
        let public = RsaPublicKeyComponents {
            n: component("n")?,
            e: component("e")?,
        };
        let signed = token.len() - signature.len() - 1;
        public
            .verify(
                &RSA_PKCS1_2048_8192_SHA256,
                &token.as_bytes()[..signed],
                &decode(signature)?,
            )
            .map_err(|_| invalid("wrong signature"))?;
        let claims = json(payload)?;
        if claims["iss"] != self.endpoints.issuer.as_str() {
            return Err(invalid("wrong issuer"));
        }
        let audience = &claims["aud"];
        let ours = audience == client_id
            || audience
                .as_array()
                .is_some_and(|all| all.iter().any(|aud| aud == client_id));
        if !ours {
            return Err(invalid("wrong audience"));
        }
        if claims["exp"]
            .as_i64()
            .is_none_or(|exp| exp <= Timestamp::now().as_second())
        {
            return Err(invalid("expired id token"));
        }
        Ok(claims)
    }
}

/// Reads the browser's requests until one answers `attempt`; returns its parameters.
async fn await_callback(attempt: &SignInAttempt) -> Result<Vec<(String, String)>, SignInError> {
    loop {
        let (stream, _) = attempt
            .listener
            .accept()
            .await
            .map_err(SignInError::Callback)?;
        // A broken or unrelated request must not end the wait.
        let Ok(Ok((mut stream, target))) =
            tokio::time::timeout(HTTP_TIMEOUT, request_target(stream)).await
        else {
            continue;
        };
        let (path, query) = target.split_once('?').unwrap_or((&target, ""));
        let parameters: Vec<(String, String)> = query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .map(|(key, value)| (percent_decode(key), percent_decode(value)))
            .collect();
        let ours = path == CALLBACK_PATH
            && parameters
                .iter()
                .any(|(key, value)| key == "state" && *value == attempt.state);
        let (status, text) = if ours {
            ("200 OK", "You can close this window and return to Vanish.")
        } else {
            ("404 Not Found", "Not found.")
        };
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{text}",
            text.len()
        );
        // The sign-in goes on even if the page cannot be shown.
        let _ = stream.write_all(response.as_bytes()).await;
        let _ = stream.shutdown().await;
        if ours {
            return Ok(parameters);
        }
    }
}

async fn request_target(stream: TcpStream) -> std::io::Result<(TcpStream, String)> {
    let mut reader = BufReader::new(stream.take(MAX_REQUEST_LINE));
    let mut line = String::new();
    reader.read_line(&mut line).await?;
    let target = line.split(' ').nth(1).unwrap_or_default().to_owned();
    // Drain the headers so closing does not reset the connection.
    let mut header = String::new();
    while reader.read_line(&mut header).await? > 2 {
        header.clear();
    }
    Ok((reader.into_inner().into_inner(), target))
}

impl ChatGptSignIn {
    /// Opens the sign-in state in `directory`, which holds nothing but this.
    ///
    /// # Errors
    ///
    /// Fails when the directory cannot be created or protected.
    pub fn open(directory: &Path) -> Result<Self, SignInError> {
        Self::with_endpoints(directory, Endpoints::openai())
    }

    fn with_endpoints(directory: &Path, endpoints: Endpoints) -> Result<Self, SignInError> {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(HTTP_TIMEOUT))
            .http_status_as_error(false)
            // A token request never follows a redirect elsewhere.
            .max_redirects(0)
            .user_agent(concat!("vanish/", env!("CARGO_PKG_VERSION")))
            .build();
        Ok(Self(Arc::new(Inner {
            vault: Vault::open(directory).map_err(SignInError::Storage)?,
            agent: config.into(),
            endpoints,
            refreshing: tokio::sync::Mutex::new(()),
        })))
    }

    /// The accounts that signed in here.
    ///
    /// # Errors
    ///
    /// Fails when the storage cannot be read.
    pub fn accounts(&self) -> Result<Vec<ChatGptAccount>, SignInError> {
        let names = self
            .0
            .vault
            .names(RECORD_SUFFIX)
            .map_err(SignInError::Storage)?;
        let mut accounts = Vec::new();
        for name in names {
            if let Some(record) = self.0.load(&name)? {
                accounts.push(record.account());
            }
        }
        Ok(accounts)
    }

    /// Prepares a sign-in. `client_id` signs a known account in again; `None` adds one.
    ///
    /// # Errors
    ///
    /// Fails when no loopback port can be opened or the storage cannot be used.
    pub async fn begin(&self, client_id: Option<&str>) -> Result<SignInAttempt, SignInError> {
        let known = match client_id {
            Some(client_id) => Some(self.0.load(client_id)?.ok_or(SignInError::SignedOut)?),
            None => None,
        };
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(SignInError::Callback)?;
        let port = listener.local_addr().map_err(SignInError::Callback)?.port();
        let redirect_uri = format!("http://127.0.0.1:{port}{CALLBACK_PATH}");
        let (state, nonce, verifier) = (secret()?, secret()?, secret()?);
        let challenge = BASE64URL.encode(digest(&SHA256, verifier.as_bytes()));
        let host_id = self.0.host_id()?;
        let mut parameters = vec![
            (
                "client_id",
                known.as_ref().map_or(REGISTER_CLIENT, |r| &r.client_id),
            ),
            ("ext_agent_host_id", &host_id),
            ("response_type", "code"),
            ("redirect_uri", &redirect_uri),
            ("scope", SCOPES),
            ("resource", RESOURCE),
            ("state", &state),
            ("nonce", &nonce),
            ("code_challenge_method", "S256"),
            ("code_challenge", &challenge),
        ];
        match &known {
            None => parameters.push(("agent_name_hint", AGENT_NAME)),
            Some(record) => {
                parameters.extend(record.id_token.as_deref().map(|t| ("id_token_hint", t)));
                parameters.extend(record.email.as_deref().map(|e| ("login_hint", e)));
                // Ask again when plan usage was not granted last time.
                if !record.account().plan_usage {
                    parameters.push(("prompt", "consent"));
                }
            }
        }
        let query: Vec<String> = parameters
            .iter()
            .map(|(key, value)| format!("{key}={}", percent_encode(value)))
            .collect();
        let url = format!("{}?{}", self.0.endpoints.authorize, query.join("&"));
        Ok(SignInAttempt {
            url,
            listener,
            redirect_uri,
            state,
            nonce,
            verifier,
            client_id: known.map(|record| record.client_id),
        })
    }

    /// Waits for the browser, exchanges the code and stores the tokens. Drop the future to
    /// cancel; bound it with a timeout.
    ///
    /// # Errors
    ///
    /// Fails when the user declines, OpenAI refuses, or the answer cannot be verified.
    pub async fn finish(&self, attempt: SignInAttempt) -> Result<ChatGptAccount, SignInError> {
        let parameters = await_callback(&attempt).await?;
        let get = |name: &str| {
            parameters
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        };
        if let Some(error) = get("error") {
            return Err(SignInError::Declined(error));
        }
        let code = get("code").ok_or(SignInError::Invalid("no code"))?;
        let issued = get("client_id");
        let client_id = match (&attempt.client_id, issued) {
            (Some(known), Some(issued)) if *known != issued => {
                return Err(SignInError::Invalid("a different client was authorized"));
            }
            (Some(known), _) => known.clone(),
            (None, Some(issued)) => issued,
            (None, None) => return Err(SignInError::Incomplete),
        };
        record_name(&client_id)?;
        let form = vec![
            ("grant_type", "authorization_code".to_owned()),
            ("client_id", client_id.clone()),
            ("code", code),
            ("code_verifier", attempt.verifier.clone()),
            ("redirect_uri", attempt.redirect_uri.clone()),
            ("resource", RESOURCE.to_owned()),
        ];
        let body = self
            .0
            .request(self.0.endpoints.token.clone(), Some(form))
            .await?;
        let tokens: Tokens = parse(&body)?;
        let id_token = tokens.id_token.ok_or(SignInError::Invalid("no id token"))?;
        let claims = self.0.verify(&id_token, &client_id).await?;
        if claims["nonce"] != attempt.nonce.as_str() {
            return Err(SignInError::Invalid("wrong nonce"));
        }
        let subject = claims["sub"]
            .as_str()
            .ok_or(SignInError::Invalid("no subject"))?;
        let _one_at_a_time = self.0.refreshing.lock().await;
        if let Some(previous) = self.0.load(&client_id)?
            && previous.subject != subject
        {
            return Err(SignInError::Invalid("a different account signed in"));
        }
        let record = Record {
            client_id,
            subject: subject.to_owned(),
            email: claims["email"].as_str().map(str::to_owned),
            id_token: Some(id_token),
            access_token: Some(tokens.access_token),
            refresh_token: tokens.refresh_token,
            scopes: scopes(tokens.scope.as_deref()),
            expires_at: expiry(tokens.expires_in),
        };
        self.0.save(&record)?;
        Ok(record.account())
    }

    /// An access token good for a few minutes at least, refreshing when needed, and when it
    /// expires. Codex takes it at process start, so restart and resume after that time.
    ///
    /// # Errors
    ///
    /// [`SignInError::SignedOut`] when OpenAI no longer accepts the refresh token.
    pub async fn access_token(&self, client_id: &str) -> Result<(String, Timestamp), SignInError> {
        let _one_at_a_time = self.0.refreshing.lock().await;
        let mut record = self.0.load(client_id)?.ok_or(SignInError::SignedOut)?;
        if !record.account().plan_usage {
            return Err(SignInError::NoPlanUsage);
        }
        if let (Some(token), Some(expires_at)) = (&record.access_token, record.expires_at)
            && expires_at.duration_since(Timestamp::now()) > EXPIRY_MARGIN
        {
            return Ok((token.clone(), expires_at));
        }
        let refresh = record.refresh_token.clone().ok_or(SignInError::SignedOut)?;
        let form = vec![
            ("grant_type", "refresh_token".to_owned()),
            ("client_id", record.client_id.clone()),
            ("refresh_token", refresh),
            ("resource", RESOURCE.to_owned()),
        ];
        let body = match self
            .0
            .request(self.0.endpoints.token.clone(), Some(form))
            .await
        {
            Ok(body) => body,
            Err(SignInError::Refused { status, code }) => {
                if code.as_deref().is_some_and(unusable_refresh_token) {
                    record.sign_out();
                    self.0.save(&record)?;
                    return Err(SignInError::SignedOut);
                }
                return Err(SignInError::Refused { status, code });
            }
            Err(error) => return Err(error),
        };
        let tokens: Tokens = parse(&body)?;
        // The old refresh token is spent, so keep the new one before anything can fail.
        record.refresh_token = tokens.refresh_token.or(record.refresh_token);
        record.access_token = Some(tokens.access_token.clone());
        record.expires_at = expiry(tokens.expires_in);
        if tokens.scope.is_some() {
            record.scopes = scopes(tokens.scope.as_deref());
        }
        self.0.save(&record)?;
        if let Some(id_token) = tokens.id_token {
            let claims = self.0.verify(&id_token, &record.client_id).await?;
            if claims["sub"] != record.subject.as_str() {
                record.sign_out();
                self.0.save(&record)?;
                return Err(SignInError::Invalid("a different account answered"));
            }
            record.id_token = Some(id_token);
            self.0.save(&record)?;
        }
        if !record.account().plan_usage {
            return Err(SignInError::NoPlanUsage);
        }
        let expires_at = record.expires_at.ok_or(SignInError::Invalid("no expiry"))?;
        Ok((tokens.access_token, expires_at))
    }

    /// Revokes the session and clears its tokens; the registration is kept for next time.
    /// Returns whether OpenAI confirmed; if not, the user can disconnect the app in ChatGPT
    /// settings.
    ///
    /// # Errors
    ///
    /// Fails only when the storage cannot be changed.
    pub async fn sign_out(&self, client_id: &str) -> Result<bool, SignInError> {
        let _one_at_a_time = self.0.refreshing.lock().await;
        let Some(mut record) = self.0.load(client_id)? else {
            return Ok(true);
        };
        let mut confirmed = true;
        if let Some(token) = record.refresh_token.clone() {
            let form = vec![
                ("token", token),
                ("token_type_hint", "refresh_token".to_owned()),
                ("client_id", record.client_id.clone()),
            ];
            confirmed = self
                .0
                .request(self.0.endpoints.revoke.clone(), Some(form))
                .await
                .is_ok();
        }
        record.sign_out();
        self.0.save(&record)?;
        Ok(confirmed)
    }

    /// Forgets an account and its registration on this machine.
    ///
    /// # Errors
    ///
    /// Fails when the storage cannot be changed.
    pub fn forget(&self, client_id: &str) -> Result<(), SignInError> {
        let name = record_name(client_id)?;
        self.0.vault.remove(&name).map_err(SignInError::Storage)
    }
}

fn scopes(granted: Option<&str>) -> Vec<String> {
    granted
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

fn expiry(seconds: i64) -> Option<Timestamp> {
    Timestamp::now()
        .checked_add(SignedDuration::from_secs(seconds))
        .ok()
}

fn unusable_refresh_token(code: &str) -> bool {
    matches!(
        code,
        "invalid_grant"
            | "invalid_refresh_token"
            | "token_expired"
            | "refresh_token_expired"
            | "refresh_token_invalidated"
            | "refresh_token_reused"
    )
}

/// Makes a launch spend the ChatGPT plan with `access_token`, as OpenAI documents it for
/// `codex app-server`. Codex's own sign-in is not used by such a process.
pub fn use_chatgpt_plan(launch: &mut Launch, access_token: &str) {
    let provider = format!("model_providers.{PROVIDER}");
    launch.overrides.extend([
        format!("model_provider=\"{PROVIDER}\""),
        format!("{provider}.name=\"ChatGPT plan\""),
        format!("{provider}.base_url=\"{RESOURCE}\""),
        format!("{provider}.env_key=\"{TOKEN_VARIABLE}\""),
        format!("{provider}.wire_api=\"responses\""),
        format!("{provider}.requires_openai_auth=false"),
        format!("{provider}.supports_websockets=false"),
        // Codex passes its environment to the commands the agent runs; blank the token there.
        format!("shell_environment_policy.set.{TOKEN_VARIABLE}=\"\""),
    ]);
    launch
        .env
        .push((TOKEN_VARIABLE.to_owned(), access_token.to_owned()));
}

#[cfg(test)]
#[path = "chatgpt_tests.rs"]
mod tests;
