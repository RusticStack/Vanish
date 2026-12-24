//! Vanish signs in to the user's MCP servers itself and keeps the tokens in its store of secrets.
//! Only the relay reads them, for the request to the server they belong to: they never reach a
//! provider's configuration, a log, a chat or an answer of a tool.
//!
//! The protocol is `rmcp`'s. What is decided here is whom the user trusts with what.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use oauth2::TokenResponse as _;
use reqwest::Url;
use rmcp::transport::auth::{
    AuthError, AuthorizationManager, AuthorizationMetadata, CredentialStore as _,
    InMemoryCredentialStore, OAuthClientConfig, StoredCredentials,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use vanish_contracts::{McpHttpTransport, McpServerOAuth, McpServerTransport};
use vanish_http::secrets::SecretStore;

use super::http::{Client, Last, Outcome, SignInClient, TIMEOUT, destination, untrusted};

/// A token is made new this long before it ends.
const MARGIN: u64 = 5 * 60;
/// How long the user has to approve.
const PATIENCE: Duration = Duration::from_secs(10 * 60);
/// How long it is remembered whether a server has a sign-in.
const REMEMBERED: Duration = Duration::from_secs(10 * 60);

/// One of the user's servers with an address, its references to variables filled in.
#[derive(Clone)]
pub(crate) struct Upstream {
    pub(crate) name: String,
    pub(crate) http: McpHttpTransport,
}

impl Upstream {
    /// `None` for a server that is a program, or at an address no credential may be sent to.
    pub(crate) fn of(name: &str, transport: &McpServerTransport) -> Option<Self> {
        let McpServerTransport::Http(http) = transport else {
            return None;
        };
        destination(&http.url)?;
        Some(Self {
            name: name.to_owned(),
            http: http.clone(),
        })
    }

    fn oauth(&self) -> Option<&McpServerOAuth> {
        self.http.oauth.as_ref()
    }

    fn secret(&self) -> Option<&str> {
        let secret = self.oauth()?.client_secret.as_ref()?.value.as_str();
        (!secret.is_empty()).then_some(secret)
    }

    /// Two projects can give one name different servers, each with a sign-in of its own.
    fn key(&self) -> String {
        use std::fmt::Write as _;

        let digest = Sha256::digest(format!("{}\0{}", self.name, self.http.url));
        let mut key = "mcp-client-oauth-".to_owned();
        for byte in digest.iter().take(16) {
            let _ = write!(key, "{byte:02x}");
        }
        key
    }

    /// Where a client of the settings may sign in: the issuer the settings name, else, when it has
    /// a secret, only the server's own origin. What a server says never decides where a secret
    /// goes.
    fn trusts_issuer(&self, issuer: &str) -> bool {
        if let Some(pinned) = self.oauth().and_then(|oauth| oauth.issuer.as_deref()) {
            return pinned.trim_end_matches('/') == issuer.trim_end_matches('/');
        }
        self.secret().is_none() || same_origin(issuer, &self.http.url)
    }

    /// A secret of the settings goes only to the issuer's own origin or to the address the settings
    /// name. Without one, all that is sent there came from that issuer.
    fn trusts_token_endpoint(&self, issuer: &str, endpoint: &str) -> bool {
        if let Some(pinned) = self
            .oauth()
            .and_then(|oauth| oauth.token_endpoint.as_deref())
        {
            return matches!((Url::parse(pinned), Url::parse(endpoint)), (Ok(a), Ok(b)) if a == b);
        }
        self.secret().is_none() || same_origin(endpoint, issuer)
    }

    /// A sign-in is for the client and the addresses it was made with.
    fn accepts(&self, client: &ClientOf, metadata: &AuthorizationMetadata) -> bool {
        let issuer = metadata.issuer.as_deref().unwrap_or_default();
        self.trusts_token_endpoint(issuer, &metadata.token_endpoint)
            && match client {
                ClientOf::Settings(id) => {
                    self.oauth().is_some_and(|oauth| oauth.client_id == *id)
                        && self.trusts_issuer(issuer)
                }
                ClientOf::Registration { .. } => self.oauth().is_none(),
            }
    }
}

fn same_origin(one: &str, other: &str) -> bool {
    matches!((Url::parse(one), Url::parse(other)), (Ok(a), Ok(b)) if a.origin() == b.origin())
}

/// The program the sign-in server knows.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ClientOf {
    /// The id the settings name; its secret is read from there each time.
    Settings(String),
    /// The server gave it to Vanish, perhaps with a secret.
    Registration { secret: Option<String> },
}

/// A sign-in as it is stored.
#[derive(Clone, Serialize, Deserialize)]
struct Grant {
    url: String,
    /// What the token is for, as the server named itself.
    resource: String,
    client: ClientOf,
    metadata: AuthorizationMetadata,
    credentials: StoredCredentials,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl Grant {
    fn token(&self) -> Option<&str> {
        let response = self.credentials.token_response.as_ref()?;
        Some(response.access_token().secret())
    }

    fn renewable(&self) -> bool {
        let response = self.credentials.token_response.as_ref();
        response.is_some_and(|response| response.refresh_token().is_some())
    }

    /// When the token ends and how long it lasted; `None` when the server did not say.
    fn end(&self) -> Option<(u64, u64)> {
        let lasts = self.credentials.token_response.as_ref()?.expires_in()?;
        let from = self.credentials.token_received_at?;
        Some((from.saturating_add(lasts.as_secs()), lasts.as_secs()))
    }

    fn is_over(&self) -> bool {
        self.end().is_some_and(|(end, _)| end <= now())
    }

    /// A token that lasts only minutes is made new after half of them.
    fn ends_soon(&self) -> bool {
        self.end()
            .is_some_and(|(end, lasts)| end <= now() + MARGIN.min(lasts / 2))
    }
}

/// Why a sign-in failed, in words for the user. Holds no address with a code, no token and no
/// secret.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{detail}")]
pub(crate) struct SignInError {
    pub(crate) detail: String,
    /// The server sends its sign-in where the settings do not allow: no other program may do it
    /// either.
    pub(crate) untrusted: bool,
}

fn fail(detail: String) -> SignInError {
    SignInError {
        detail,
        untrusted: false,
    }
}

fn again(name: &str) -> SignInError {
    fail(format!("Start the sign-in to {name} again."))
}

fn refuse_trust(name: &str) -> SignInError {
    SignInError {
        detail: format!(
            "{name} sends its sign-in to a server it doesn't trust. Set its OAuth issuer and token endpoint to trust them."
        ),
        untrusted: true,
    }
}

/// What the user is told when a request to the sign-in server failed.
fn refused(name: &str, last: &Last) -> SignInError {
    fail(match last.outcome() {
        Outcome::Unreachable | Outcome::Untrusted => {
            format!("Couldn't reach {name}'s sign-in server.")
        }
        Outcome::Refused("invalid_client") => {
            format!("{name} didn't accept the client. Check its client ID and secret.")
        }
        Outcome::Refused("") | Outcome::Answered => {
            format!("{name} didn't accept the sign-in. Start again.")
        }
        Outcome::Refused(code) => {
            format!("{name} didn't accept the sign-in ({code}). Start again.")
        }
    })
}

/// A sign-in the user has yet to approve.
struct Pending {
    since: Instant,
    url: String,
    resource: String,
    client: ClientOf,
    metadata: AuthorizationMetadata,
    redirect: String,
    state: String,
    manager: AuthorizationManager,
    /// Where the manager puts what it got.
    got: InMemoryCredentialStore,
    last: Last,
}

#[derive(Default)]
struct Entry {
    /// Held while the stored sign-in changes, so that it is never renewed twice.
    lock: Arc<tokio::sync::Mutex<()>>,
    pending: Option<Arc<Pending>>,
    /// Counts the times the user signed out, so that a sign-in begun before does not appear after.
    sign_outs: u64,
    /// A renewed sign-in that could not be stored. The old one is worth nothing any more.
    unsaved: Option<Grant>,
}

/// Whether a server is signed in to, or could be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    SignedIn,
    SignedOut,
    /// It answers and has no sign-in.
    NoSignIn,
    Unreachable,
    UntrustedCertificate,
}

pub(crate) struct SignIns {
    secrets: SecretStore,
    client: Arc<Client>,
    entries: Mutex<HashMap<String, Entry>>,
    /// Whether the server at an address has a sign-in, as it said lately.
    offers: Mutex<HashMap<String, (Instant, bool)>>,
}

enum Renewal {
    Done(Box<Grant>),
    /// The server ended the sign-in.
    Refused,
    /// It may work another time.
    Failed,
}

impl SignIns {
    pub(super) fn new(secrets: SecretStore, client: Arc<Client>) -> Self {
        Self {
            secrets,
            client,
            entries: Mutex::default(),
            offers: Mutex::default(),
        }
    }

    fn entries(&self) -> MutexGuard<'_, HashMap<String, Entry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock(&self, key: &str) -> Arc<tokio::sync::Mutex<()>> {
        Arc::clone(&self.entries().entry(key.to_owned()).or_default().lock)
    }

    async fn manager(&self, base: &str) -> Result<(AuthorizationManager, Last), AuthError> {
        let (client, last) = SignInClient::new(self.client.get()?);
        let manager = AuthorizationManager::new_with_oauth_http_client(base, Arc::new(client));
        Ok((manager.await?, last))
    }

    /// The sign-in Vanish holds for the server as it is set now.
    fn grant(&self, server: &Upstream) -> Option<Grant> {
        let key = server.key();
        let unsaved = self
            .entries()
            .get(&key)
            .and_then(|entry| entry.unsaved.clone());
        let grant = unsaved.or_else(|| {
            let stored = self
                .secrets
                .get(&key)
                .inspect_err(|error| tracing::warn!(%error, "an MCP sign-in cannot be read"))
                .ok()??;
            serde_json::from_slice(&stored).ok()
        })?;
        (grant.url == server.http.url && server.accepts(&grant.client, &grant.metadata))
            .then_some(grant)
    }

    fn store(&self, key: &str, grant: &Grant) -> bool {
        let stored = serde_json::to_vec(grant)
            .map_err(|error| error.to_string())
            .and_then(|grant| {
                self.secrets
                    .set(key, &grant)
                    .map_err(|error| error.to_string())
            });
        if let Err(error) = &stored {
            tracing::warn!(%error, "an MCP sign-in could not be stored");
        }
        stored.is_ok()
    }

    fn forget(&self, key: &str) -> Result<(), vanish_http::secrets::SecretError> {
        self.secrets.remove(key)?;
        if let Some(entry) = self.entries().get_mut(key) {
            entry.unsaved = None;
        }
        Ok(())
    }

    /// Whether there is a sign-in to use or to end. Asks nobody.
    pub(crate) fn holds(&self, server: &Upstream) -> bool {
        self.grant(server)
            .is_some_and(|grant| grant.renewable() || !grant.is_over())
    }

    /// The page to approve on. Nothing listens at the address it leads back to: the user pastes it.
    pub(crate) async fn start(&self, server: &Upstream) -> Result<String, SignInError> {
        let name = &server.name;
        let key = server.key();
        let sign_outs = self.entries().get(&key).map_or(0, |entry| entry.sign_outs);
        let no_sign_in = || fail(format!("{name} doesn't offer an OAuth sign-in."));
        let unreachable = || fail(format!("Couldn't reach {name}'s sign-in server."));

        let (mut manager, last) = self
            .manager(&server.http.url)
            .await
            .map_err(|_| no_sign_in())?;
        let found = manager.resolve_metadata().await.map_err(|error| {
            tracing::debug!(server = %name, kind = kind(&error), "no sign-in found");
            match last.outcome() {
                Outcome::Unreachable | Outcome::Untrusted => unreachable(),
                _ => no_sign_in(),
            }
        })?;
        let mut metadata = found.metadata;
        let issuer = metadata.issuer.clone().unwrap_or_default();
        if !found.source.is_discovered()
            || destination(&issuer).is_none()
            || destination(&metadata.authorization_endpoint).is_none()
            || destination(&metadata.token_endpoint).is_none()
        {
            return Err(no_sign_in());
        }
        if !server.trusts_token_endpoint(&issuer, &metadata.token_endpoint) {
            return Err(refuse_trust(name));
        }
        // A page on another origin than its issuer must say in its answer whose it is, or the code
        // of an honest server could be sent to a false one (RFC 9207).
        let pinned = server.oauth().is_some_and(|oauth| oauth.issuer.is_some());
        let names_itself = metadata
            .additional_fields
            .get("authorization_response_iss_parameter_supported")
            .is_some_and(|supported| supported == true);
        if !pinned && !names_itself && !same_origin(&metadata.authorization_endpoint, &issuer) {
            return Err(refuse_trust(name));
        }
        manager.set_allow_missing_response_issuer(pinned);
        metadata.registration_endpoint = metadata
            .registration_endpoint
            .take()
            .filter(|endpoint| destination(endpoint).is_some());
        let registers = metadata.registration_endpoint.is_some();
        manager.set_metadata(metadata.clone());

        let mut random = [0; 2];
        getrandom::fill(&mut random).map_err(|_| again(name))?;
        let port = 20_000 + u16::from_be_bytes(random) % 40_000;
        let redirect = format!("http://127.0.0.1:{port}/callback");
        let client = if let Some(oauth) = server.oauth() {
            if !server.trusts_issuer(&issuer) {
                return Err(refuse_trust(name));
            }
            let mut config = OAuthClientConfig::new(&oauth.client_id, &redirect);
            if let Some(secret) = server.secret() {
                config = config.with_client_secret(secret);
            }
            manager.configure_client(config).map_err(|_| no_sign_in())?;
            ClientOf::Settings(oauth.client_id.clone())
        } else if registers {
            let registered = manager.register_client("Vanish", &redirect, &[]).await;
            let registered = registered.map_err(|_| match last.outcome() {
                Outcome::Unreachable | Outcome::Untrusted => unreachable(),
                _ => fail(format!("{name} didn't register Vanish as a client.")),
            })?;
            ClientOf::Registration {
                secret: registered.client_secret,
            }
        } else {
            return Err(fail(format!(
                "{name} needs a client you register with it. Add its client ID (and secret) to the server."
            )));
        };

        let got = InMemoryCredentialStore::new();
        manager.set_credential_store(got.clone());
        let scopes = manager.select_initial_scopes(&[]).await;
        let scopes: Vec<&str> = scopes.iter().map(String::as_str).collect();
        let page = manager
            .get_authorization_url(&scopes)
            .await
            .map_err(|_| no_sign_in())?;
        let mut page = Url::parse(&page).map_err(|_| no_sign_in())?;
        let named = |wanted: &str| {
            page.query_pairs()
                .find(|(name, _)| name == wanted)
                .map(|(_, value)| value.into_owned())
        };
        let resource = named("resource").unwrap_or_else(|| server.http.url.clone());
        let state = named("state").ok_or_else(no_sign_in)?;
        // Google gives a token that can be renewed only to whoever asks for it.
        if page
            .host_str()
            .is_some_and(|host| host == "google.com" || host.ends_with(".google.com"))
        {
            page.query_pairs_mut()
                .append_pair("access_type", "offline")
                .append_pair("prompt", "consent");
        }

        let mut entries = self.entries();
        let entry = entries.entry(key).or_default();
        if entry.sign_outs != sign_outs {
            return Err(again(name));
        }
        entry.pending = Some(Arc::new(Pending {
            since: Instant::now(),
            url: server.http.url.clone(),
            resource,
            client,
            metadata,
            redirect,
            state,
            manager,
            got,
            last,
        }));
        Ok(page.into())
    }

    /// Finishes a sign-in with the address the browser was sent to.
    pub(crate) async fn complete(
        self: &Arc<Self>,
        server: &Upstream,
        pasted: &str,
    ) -> Result<(), SignInError> {
        let name = &server.name;
        let key = server.key();
        let pending = self
            .entries()
            .get(&key)
            .and_then(|entry| entry.pending.clone());
        let pending = pending.ok_or_else(|| again(name))?;
        if pending.since.elapsed() > PATIENCE
            || pending.url != server.http.url
            || !server.accepts(&pending.client, &pending.metadata)
        {
            self.drop_pending(&key, &pending);
            return Err(again(name));
        }
        // The address may be pasted without its beginning.
        let pasted = pasted.trim();
        let back = Url::parse(pasted)
            .ok()
            .filter(|url| url.has_host())
            .or_else(|| Url::parse(&format!("http://{pasted}")).ok())
            .ok_or_else(|| {
                fail("That isn't an address. Paste the whole address from your browser.".to_owned())
            })?;
        let named = |wanted: &str| {
            back.query_pairs()
                .find(|(name, _)| name == wanted)
                .map(|(_, value)| value.into_owned())
        };
        let foreign = || {
            fail(
                "That address isn't from this sign-in. Paste the address your browser went to after you approved."
                    .to_owned(),
            )
        };
        let mut bare = back.clone();
        bare.set_query(None);
        bare.set_fragment(None);
        if bare.as_str() != pending.redirect || named("state").as_ref() != Some(&pending.state) {
            return Err(foreign());
        }
        let Some(code) = named("code") else {
            return Err(fail(
                if named("error").as_deref() == Some("access_denied") {
                    format!("The sign-in to {name} was declined.")
                } else {
                    format!("{name} didn't finish the sign-in. Start again.")
                },
            ));
        };
        // Whoever asked may hang up; the code is good only once.
        let (this, server, issuer) = (Arc::clone(self), server.clone(), named("iss"));
        let finished = tokio::spawn(async move {
            this.finish(&server, &key, &pending, &code, issuer.as_deref())
                .await
        });
        match finished.await {
            Ok(Err(None)) => Err(foreign()),
            Ok(Err(Some(error))) => Err(error),
            Ok(Ok(())) => Ok(()),
            Err(_) => Err(again(name)),
        }
    }

    /// `Err(None)`: the answer names another server than the one asked.
    async fn finish(
        &self,
        server: &Upstream,
        key: &str,
        pending: &Arc<Pending>,
        code: &str,
        issuer: Option<&str>,
    ) -> Result<(), Option<SignInError>> {
        let name = &server.name;
        let exchanged = pending
            .manager
            .exchange_code_for_token_with_issuer(code, &pending.state, issuer)
            .await;
        match exchanged {
            Ok(_) => {}
            Err(
                AuthError::AuthorizationServerMismatch { .. }
                | AuthError::AuthorizationServerMissingIssuer { .. },
            ) => return Err(None),
            // The code of this sign-in was used before.
            Err(AuthError::InternalError(_)) => return Err(Some(again(name))),
            Err(_) => {
                self.drop_pending(key, pending);
                return Err(Some(refused(name, &pending.last)));
            }
        }
        let credentials = pending.got.load().await.ok().flatten();
        let grant = Grant {
            url: pending.url.clone(),
            resource: pending.resource.clone(),
            client: pending.client.clone(),
            metadata: pending.metadata.clone(),
            credentials: credentials.ok_or_else(|| Some(again(name)))?,
        };
        let lock = self.lock(key);
        let _held = lock.lock().await;
        // The user may have signed out or begun anew meanwhile.
        if !self.drop_pending(key, pending) {
            return Err(Some(again(name)));
        }
        if !self.store(key, &grant) {
            return Err(Some(fail(format!("Couldn't save the sign-in to {name}."))));
        }
        if let Some(entry) = self.entries().get_mut(key) {
            entry.unsaved = None;
        }
        Ok(())
    }

    /// Whether it was still the one the user is asked for.
    fn drop_pending(&self, key: &str, pending: &Arc<Pending>) -> bool {
        let mut entries = self.entries();
        let Some(entry) = entries.get_mut(key) else {
            return false;
        };
        let current = entry
            .pending
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, pending));
        if current {
            entry.pending = None;
        }
        current
    }

    /// A token for a request now. `refused` is one the server just did not take. `None`: the user
    /// has to sign in.
    pub(crate) async fn token(
        self: &Arc<Self>,
        server: &Upstream,
        refused: Option<&str>,
    ) -> Option<String> {
        let (this, server) = (Arc::clone(self), server.clone());
        let refused = refused.map(str::to_owned);
        // A server may end the old sign-in when it gives a new one, which must be stored then, also
        // when nobody waits for it any more.
        let fresh = tokio::spawn(async move { this.fresh(&server, refused.as_deref()).await });
        fresh.await.ok().flatten()
    }

    async fn fresh(&self, server: &Upstream, refused: Option<&str>) -> Option<String> {
        let key = server.key();
        let lock = self.lock(&key);
        let _held = lock.lock().await;
        let grant = self.grant(server)?;
        let unsaved = self
            .entries()
            .get(&key)
            .is_some_and(|entry| entry.unsaved.is_some());
        if unsaved
            && self.store(&key, &grant)
            && let Some(entry) = self.entries().get_mut(&key)
        {
            entry.unsaved = None;
        }
        let token = grant.token()?.to_owned();
        let rejected = refused == Some(token.as_str());
        if !rejected && !grant.ends_soon() {
            return Some(token);
        }
        let renewed = if grant.renewable() {
            self.renew(server, &grant).await
        } else {
            Renewal::Refused
        };
        let still_good = !rejected && !grant.is_over();
        match renewed {
            Renewal::Done(renewed) => {
                if !self.store(&key, &renewed)
                    && let Some(entry) = self.entries().get_mut(&key)
                {
                    entry.unsaved = Some((*renewed).clone());
                }
                renewed.token().map(str::to_owned)
            }
            Renewal::Refused if !still_good => {
                let _ = self.forget(&key);
                None
            }
            _ => still_good.then_some(token),
        }
    }

    async fn renew(&self, server: &Upstream, grant: &Grant) -> Renewal {
        let id = &grant.credentials.client_id;
        // Nothing comes back to this address: it is only part of what the client is.
        let mut config = OAuthClientConfig::new(id, "http://127.0.0.1/callback");
        let secret = match &grant.client {
            ClientOf::Settings(_) => server.secret(),
            ClientOf::Registration { secret } => secret.as_deref(),
        };
        if let Some(secret) = secret {
            config = config.with_client_secret(secret);
        }
        let store = InMemoryCredentialStore::new();
        let renewed = async {
            store.save(grant.credentials.clone()).await?;
            let (mut manager, _) = self.manager(&grant.resource).await?;
            manager.set_metadata(grant.metadata.clone());
            manager.configure_client(config)?;
            manager.set_credential_store(store.clone());
            manager.refresh_token().await?;
            store.load().await
        };
        match renewed.await {
            Ok(Some(credentials)) => Renewal::Done(Box::new(Grant {
                credentials,
                ..grant.clone()
            })),
            Err(AuthError::TokenRefreshRejected(_)) => Renewal::Refused,
            Ok(None) => Renewal::Failed,
            Err(error) => {
                tracing::warn!(server = %server.name, kind = kind(&error), "an MCP sign-in could not be renewed");
                Renewal::Failed
            }
        }
    }

    pub(crate) async fn status(self: &Arc<Self>, server: &Upstream) -> Status {
        if self.token(server, None).await.is_some() {
            return Status::SignedIn;
        }
        let url = &server.http.url;
        let remembered = {
            let mut offers = self.offers.lock().unwrap_or_else(PoisonError::into_inner);
            offers.retain(|_, (since, _)| since.elapsed() < REMEMBERED);
            offers.get(url).map(|(_, offers)| *offers)
        };
        let offers = match remembered {
            Some(offers) => offers,
            None => {
                let offers = self.offers_sign_in(url).await;
                let mut known = self.offers.lock().unwrap_or_else(PoisonError::into_inner);
                known.insert(url.clone(), (Instant::now(), offers));
                offers
            }
        };
        if offers {
            return Status::SignedOut;
        }
        // A GET could open a stream. Any answer to a HEAD shows that the server is there.
        let answer = async { self.client.get()?.head(url).timeout(TIMEOUT).send().await };
        match answer.await {
            Ok(_) => Status::NoSignIn,
            Err(error) => {
                // It may come back with a sign-in.
                let mut known = self.offers.lock().unwrap_or_else(PoisonError::into_inner);
                known.remove(url);
                if untrusted(&error) {
                    Status::UntrustedCertificate
                } else {
                    Status::Unreachable
                }
            }
        }
    }

    async fn offers_sign_in(&self, url: &str) -> bool {
        let Ok((manager, _)) = self.manager(url).await else {
            return false;
        };
        let found = manager.resolve_metadata().await;
        found.is_ok_and(|found| found.source.is_discovered())
    }

    /// Forgets the sign-in, and one the user has yet to approve.
    pub(crate) async fn sign_out(&self, server: &Upstream) -> Result<(), SignInError> {
        let key = server.key();
        let lock = self.lock(&key);
        let _held = lock.lock().await;
        if let Some(entry) = self.entries().get_mut(&key) {
            entry.sign_outs += 1;
            entry.pending = None;
        }
        self.forget(&key).map_err(|error| {
            tracing::warn!(%error, "an MCP sign-in could not be removed");
            fail(format!("Couldn't sign out of {}.", server.name))
        })
    }
}

/// What went wrong without what a server wrote.
fn kind(error: &AuthError) -> &'static str {
    match error {
        AuthError::DiscoveryRequestFailed { .. } => "a request failed",
        AuthError::ProtectedResourceMetadataInvalid { .. } => "the server describes another one",
        AuthError::AuthorizationServersUnavailable { .. } => "its sign-in servers do not answer",
        AuthError::AuthorizationServerMismatch { .. }
        | AuthError::AuthorizationServerMissingIssuer { .. } => "another issuer",
        AuthError::AuthorizationRequired => "a new sign-in is needed",
        AuthError::TokenRefreshFailed(_) => "the sign-in server did not renew it",
        AuthError::PkceUnsupported => "no S256",
        _ => "other",
    }
}
