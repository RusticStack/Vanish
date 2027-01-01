//! Signing in and out through a provider's own program: one flow per account, shown to every
//! client, answered by the client that started it.
//!
//! A code or key passes from the client to the program and is kept nowhere.

mod programs;

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::AbortHandle;
use tokio::time::Instant;
use vanish_contracts::{
    ProviderAuthInteraction as Interaction, ProviderAuthMethod, ProviderAuthRespondInput,
    ProviderAuthResponse as Response, ProviderAuthStartInput, ProviderAuthStartInputCallbackMode,
    ProviderAuthState, ProviderAuthStateCredentialOwner, ProviderAuthStatePhase as Phase,
    ProviderInstanceId, ProviderSetupError, ServerProvider, ServerProviderAuthStatus as Auth,
};

use crate::antigravity::AntigravityAccount;
use crate::registry::{Account, Kind, Providers, lock};
use crate::snapshot::clock;

/// How long the user has to finish signing in.
const LIMIT: Duration = Duration::from_secs(300);
const NOT_ACTIVE: &str = "This sign-in is no longer active in this client.";

pub(crate) fn setup_error(
    id: &ProviderInstanceId,
    operation: &str,
    detail: impl Into<String>,
) -> ProviderSetupError {
    ProviderSetupError {
        tag: Default::default(),
        instance_id: id.clone(),
        operation: operation.to_owned(),
        detail: detail.into(),
        cause: None,
    }
}

/// What the user typed: a one-time code or a key, so it is never printed.
struct Answer {
    text: String,
    reply: oneshot::Sender<Result<(), String>>,
}

struct Active {
    id: String,
    owner: String,
    ends: Instant,
    answers: mpsc::Sender<Answer>,
    task: Option<AbortHandle>,
}

enum Operation {
    Idle,
    Running(Active),
    Stopping,
}

#[derive(Debug, Clone)]
struct View {
    /// The client that sees links and codes; everyone when there is none.
    owner: Option<String>,
    state: ProviderAuthState,
    /// Whether the account was known to be signed out when the last attempt began.
    signed_out_before: bool,
}

/// The sign-in of one account.
pub(crate) struct Flow {
    empty: ProviderAuthState,
    view: watch::Sender<View>,
    operation: Mutex<Operation>,
}

impl std::fmt::Debug for Flow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Flow").finish_non_exhaustive()
    }
}

impl Flow {
    pub(crate) fn new(id: &ProviderInstanceId, methods: Option<Vec<ProviderAuthMethod>>) -> Self {
        let empty = ProviderAuthState {
            instance_id: id.clone(),
            phase: Phase::Idle,
            flow_id: None,
            authorization_url: None,
            expires_at: None,
            message: None,
            methods,
            interaction: Some(None),
            credential_owner: Some(ProviderAuthStateCredentialOwner::Provider),
        };
        let view = View {
            owner: None,
            state: empty.clone(),
            signed_out_before: false,
        };
        Self {
            empty,
            view: watch::Sender::new(view),
            operation: Mutex::new(Operation::Idle),
        }
    }

    fn operation(&self) -> MutexGuard<'_, Operation> {
        lock(&self.operation)
    }

    /// Whether the account's sign-in is changing right now.
    pub(crate) fn is_changing(&self) -> bool {
        !matches!(*self.operation(), Operation::Idle)
    }

    /// Ends the flow of an account that was replaced.
    pub(crate) fn close(&self) {
        if let Operation::Running(active) =
            std::mem::replace(&mut *self.operation(), Operation::Stopping)
            && let Some(task) = active.task
        {
            task.abort();
        }
    }

    fn change(&self, flow: &str, change: impl FnOnce(&mut ProviderAuthState)) {
        self.view.send_if_modified(|view| {
            let same = view.state.flow_id.as_deref() == Some(flow);
            if same {
                change(&mut view.state);
            }
            same
        });
    }

    fn settle(&self, phase: Phase, message: String) -> ProviderAuthState {
        let state = ProviderAuthState {
            phase,
            message: Some(message),
            ..self.empty.clone()
        };
        self.view.send_modify(|view| {
            view.owner = None;
            view.state = state.clone();
        });
        state
    }

    fn active<'a>(
        &self,
        operation: &'a Operation,
        owner: &str,
        flow: &str,
    ) -> Result<&'a Active, String> {
        match operation {
            Operation::Running(active)
                if active.owner == owner && active.id == flow && Instant::now() < active.ends =>
            {
                Ok(active)
            }
            _ => Err(NOT_ACTIVE.to_owned()),
        }
    }

    /// Hands what the user typed to the program that waits for it.
    async fn answer(
        &self,
        owner: &str,
        flow: &str,
        text: String,
    ) -> Result<ProviderAuthState, String> {
        let (reply, done) = oneshot::channel();
        {
            let operation = self.operation();
            let active = self.active(&operation, owner, flow)?;
            active
                .answers
                .try_send(Answer { text, reply })
                .map_err(|error| match error {
                    mpsc::error::TrySendError::Full(_) => {
                        "A sign-in response is already in progress.".to_owned()
                    }
                    mpsc::error::TrySendError::Closed(_) => NOT_ACTIVE.to_owned(),
                })?;
        }
        done.await.map_err(|_| NOT_ACTIVE.to_owned())??;
        Ok(self.view.borrow().state.clone())
    }
}

/// What the part that drives a program needs of its flow.
struct Context<'a> {
    flow: &'a Flow,
    id: &'a str,
    /// The user's browser runs on this machine.
    here: bool,
    answers: mpsc::Receiver<Answer>,
}

impl Context<'_> {
    fn ask(&self, interaction: Interaction) {
        let url = match &interaction {
            Interaction::Browser(browser) => Some(browser.url.clone()),
            Interaction::DeviceCode(device) => Some(device.url.clone()),
            _ => None,
        };
        self.ask_at(url, interaction);
    }

    fn ask_at(&self, url: Option<String>, interaction: Interaction) {
        self.flow.change(self.id, |state| {
            state.phase = Phase::Waiting;
            state.authorization_url = url;
            state.interaction = Some(Some(interaction));
            state.message = Some("Complete sign-in to continue.".to_owned());
        });
    }

    fn verifying(&self) {
        self.flow.change(self.id, |state| {
            state.phase = Phase::Verifying;
            state.authorization_url = None;
            state.interaction = Some(None);
            state.message = Some("Checking provider sign-in.".to_owned());
        });
    }
}

fn visible(view: &View, owner: &str) -> ProviderAuthState {
    if view.owner.as_deref().is_none_or(|known| known == owner) {
        return view.state.clone();
    }
    ProviderAuthState {
        flow_id: None,
        authorization_url: None,
        interaction: Some(None),
        expires_at: None,
        message: Some("Sign-in is in progress in another client.".to_owned()),
        ..view.state.clone()
    }
}

/// The states of one account's sign-in as one client sees them.
#[derive(Debug)]
pub struct SignInStates {
    providers: Providers,
    id: ProviderInstanceId,
    owner: String,
    accounts: watch::Receiver<u64>,
    snapshots: watch::Receiver<Arc<[ServerProvider]>>,
    view: Option<watch::Receiver<View>>,
    last: Option<ProviderAuthState>,
}

impl SignInStates {
    /// The next state, the present one first.
    ///
    /// # Errors
    ///
    /// When the account is gone or cannot sign in; the stream is over then.
    pub async fn next(&mut self) -> Result<ProviderAuthState, ProviderSetupError> {
        loop {
            let state = self.now()?;
            if self.last.as_ref() != Some(&state) {
                self.last = Some(state.clone());
                return Ok(state);
            }
            let Some(view) = &mut self.view else { continue };
            // Their senders live as long as the accounts, which this holds or looks up again.
            tokio::select! {
                changed = view.changed() => if changed.is_err() { self.view = None },
                _ = self.accounts.changed() => self.view = None,
                _ = self.snapshots.changed() => {}
            }
        }
    }

    fn now(&mut self) -> Result<ProviderAuthState, ProviderSetupError> {
        let view = match &mut self.view {
            Some(view) => view,
            None => {
                self.accounts.borrow_and_update();
                let account = self.providers.sign_in_account(&self.id, "subscribe")?;
                self.view.insert(account.sign_in.view.subscribe())
            }
        };
        let view = view.borrow_and_update().clone();
        let state = visible(&view, &self.owner);
        // Somebody signed in another way since, so the failure of the attempt is old news. A
        // failed change of a working account still counts.
        let outdated = matches!(state.phase, Phase::Failed | Phase::Cancelled)
            && view.signed_out_before
            && self.snapshots.borrow_and_update().iter().any(|provider| {
                provider.instance_id == self.id && provider.auth.status == Auth::Authenticated
            });
        Ok(if outdated {
            ProviderAuthState {
                phase: Phase::Idle,
                flow_id: None,
                message: None,
                ..state
            }
        } else {
            state
        })
    }
}

impl Providers {
    fn sign_in_account(
        &self,
        id: &ProviderInstanceId,
        operation: &str,
    ) -> Result<Arc<Account>, ProviderSetupError> {
        let account = self.account(id).ok_or_else(|| {
            setup_error(
                id,
                operation,
                "This provider instance is no longer available.",
            )
        })?;
        let can = match &account.kind {
            Kind::Codex(_) | Kind::Claude(_) => account.enabled(),
            Kind::Antigravity(antigravity) => account.enabled() && antigravity.can_authenticate(),
            Kind::Cli(_) | Kind::Replay(_) => false,
        };
        if can {
            Ok(account)
        } else {
            Err(setup_error(
                id,
                operation,
                "This provider does not support sign-in in Vanish.",
            ))
        }
    }

    /// The accounts that use the same sign-in, this one first.
    fn sharing_sign_in(&self, account: &Arc<Account>) -> Vec<Arc<Account>> {
        let key = account.sign_in_key();
        let others = self
            .accounts()
            .into_iter()
            .filter(|other| !Arc::ptr_eq(other, account) && other.sign_in_key() == key);
        [account.clone()].into_iter().chain(others).collect()
    }

    /// Follows the sign-in of an account for one client.
    #[must_use]
    pub fn sign_in_states(&self, id: &ProviderInstanceId, client: &str) -> SignInStates {
        SignInStates {
            providers: self.clone(),
            id: id.clone(),
            owner: client.to_owned(),
            accounts: self.account_changes(),
            snapshots: self.subscribe(),
            view: None,
            last: None,
        }
    }

    /// Starts signing in with the provider's program. The same client starting again joins the
    /// running sign-in.
    ///
    /// # Errors
    ///
    /// What to tell the user.
    pub fn start_sign_in(
        &self,
        input: &ProviderAuthStartInput,
        client: &str,
    ) -> Result<ProviderAuthState, ProviderSetupError> {
        let id = &input.instance_id;
        let account = self.sign_in_account(id, "start")?;
        let _turn = lock(&self.0.signing_in);
        let sharing = self.sharing_sign_in(&account);
        check_shared(id, "start", &sharing)?;
        let flow = &account.sign_in;
        let mut operation = flow.operation();
        match &*operation {
            Operation::Idle => {}
            Operation::Running(active) if active.owner == client => {
                return Ok(flow.view.borrow().state.clone());
            }
            _ => {
                return Err(setup_error(
                    id,
                    "start",
                    "Provider setup is already in progress.",
                ));
            }
        }
        let flow_id = crate::random_id().map_err(|error| {
            tracing::error!(%error, "no random numbers");
            setup_error(id, "start", "Could not start sign-in. Try again.")
        })?;
        let expires = clock().epoch_millis() + i64::try_from(LIMIT.as_millis()).unwrap_or(i64::MAX);
        let state = ProviderAuthState {
            phase: Phase::Starting,
            flow_id: Some(flow_id.clone()),
            expires_at: vanish_contracts::DateTimeUtc::from_epoch_millis(expires)
                .ok()
                .map(|at| at.to_string()),
            message: Some("Starting sign-in.".to_owned()),
            ..flow.empty.clone()
        };
        let signed_out = self
            .snapshot(id)
            .is_some_and(|provider| provider.auth.status == Auth::Unauthenticated);
        flow.view.send_replace(View {
            owner: Some(client.to_owned()),
            state: state.clone(),
            signed_out_before: signed_out,
        });
        let (answers, receive) = mpsc::channel(1);
        let task = tokio::spawn(self.clone().sign_in(
            account.clone(),
            sharing,
            flow_id.clone(),
            input.method_id.clone(),
            input.callback_mode == Some(ProviderAuthStartInputCallbackMode::Server),
            receive,
        ));
        *operation = Operation::Running(Active {
            id: flow_id,
            owner: client.to_owned(),
            ends: Instant::now() + LIMIT,
            answers,
            task: Some(task.abort_handle()),
        });
        Ok(state)
    }

    async fn sign_in(
        self,
        account: Arc<Account>,
        sharing: Vec<Arc<Account>>,
        flow_id: String,
        method: Option<String>,
        here: bool,
        answers: mpsc::Receiver<Answer>,
    ) {
        let flow = &account.sign_in;
        let methods = flow.empty.methods.as_deref().unwrap_or_default();
        let method = method
            .or_else(|| methods.first().map(|method| method.id.clone()))
            .unwrap_or_default();
        let result = if !methods.is_empty() && !methods.iter().any(|known| known.id == method) {
            Err("The provider did not advertise this sign-in method.".to_owned())
        } else {
            let mut context = Context {
                flow,
                id: &flow_id,
                here,
                answers,
            };
            let work = async {
                // The program must not be replaced while it signs in.
                let _using = self.use_program(account.id()).await;
                self.stop_using(&sharing).await;
                programs::sign_in(&account, &method, &mut context).await
            };
            let result = tokio::time::timeout(LIMIT, work).await;
            // A program can have changed the sign-in even when it failed.
            self.check_again(&account, &sharing).await;
            result.unwrap_or_else(|_| Err("Sign-in expired. Start again.".to_owned()))
        };
        let mut operation = flow.operation();
        if !matches!(&*operation, Operation::Running(active) if active.id == flow_id) {
            return;
        }
        *operation = Operation::Idle;
        flow.change(&flow_id, |state| {
            state.authorization_url = None;
            state.interaction = Some(None);
            state.expires_at = None;
            (state.phase, state.message) = match result {
                Ok(()) => (Phase::Succeeded, Some("Sign-in complete.".to_owned())),
                Err(detail) => (Phase::Failed, Some(detail)),
            };
        });
    }

    /// Closes the open sessions of a sign-in and the processes that answer questions about it.
    async fn stop_using(&self, sharing: &[Arc<Account>]) {
        let ids: Vec<ProviderInstanceId> =
            sharing.iter().map(|account| account.id().clone()).collect();
        self.close_sessions(&ids, "Provider sign-in changed.").await;
        for account in sharing {
            account.release().await;
        }
    }

    async fn check_again(&self, account: &Arc<Account>, sharing: &[Arc<Account>]) {
        if let Kind::Antigravity(_) = &account.kind {
            // Its check says nothing about the sign-in; the attempt itself did.
            self.show_antigravity(account);
            return;
        }
        let mut checks = tokio::task::JoinSet::new();
        for account in sharing.iter().filter(|account| account.enabled()) {
            let (providers, account) = (self.clone(), account.clone());
            checks.spawn(async move {
                account.release().await;
                providers.check(&account, true).await;
            });
        }
        while let Some(done) = checks.join_next().await {
            if let Err(error) = done {
                tracing::error!(%error, "a provider check failed");
            }
        }
    }

    /// Gives a sign-in page's code to the program.
    ///
    /// # Errors
    ///
    /// What to tell the user.
    pub async fn complete_sign_in(
        &self,
        id: &ProviderInstanceId,
        flow_id: &str,
        code: &str,
        client: &str,
    ) -> Result<ProviderAuthState, ProviderSetupError> {
        let failed = |detail: String| setup_error(id, "complete", detail);
        let account = self.sign_in_account(id, "complete")?;
        let accepts = matches!(
            &account.sign_in.view.borrow().state.interaction,
            Some(Some(Interaction::Browser(browser))) if browser.accepts_callback == Some(true)
        );
        account
            .sign_in
            .active(&account.sign_in.operation(), client, flow_id)
            .map_err(failed)?;
        if !accepts {
            return Err(failed(
                "This sign-in does not accept a redirect URL.".to_owned(),
            ));
        }
        account
            .sign_in
            .answer(client, flow_id, code.to_owned())
            .await
            .map_err(failed)
    }

    /// Gives a key or code the user typed to the program.
    ///
    /// # Errors
    ///
    /// What to tell the user.
    pub async fn respond_to_sign_in(
        &self,
        input: ProviderAuthRespondInput,
        client: &str,
    ) -> Result<ProviderAuthState, ProviderSetupError> {
        let id = &input.instance_id;
        let failed = |detail: String| setup_error(id, "respond", detail);
        let account = self.sign_in_account(id, "respond")?;
        account
            .sign_in
            .active(&account.sign_in.operation(), client, &input.flow_id)
            .map_err(failed)?;
        let field = match &account.sign_in.view.borrow().state.interaction {
            Some(Some(Interaction::Credentials(asked))) if asked.id == input.interaction_id => {
                asked.fields.first().map(|field| field.name.clone())
            }
            _ => None,
        };
        let (Some(field), Response::Credentials(mut credentials)) = (field, input.response) else {
            return Err(failed(
                "This sign-in interaction is no longer available.".to_owned(),
            ));
        };
        let text = credentials.values.swap_remove(&field).unwrap_or_default();
        account
            .sign_in
            .answer(client, &input.flow_id, text)
            .await
            .map_err(failed)
    }

    /// Stops a sign-in the client started.
    ///
    /// # Errors
    ///
    /// When it is not running any more.
    pub fn cancel_sign_in(
        &self,
        id: &ProviderInstanceId,
        flow_id: &str,
        client: &str,
    ) -> Result<ProviderAuthState, ProviderSetupError> {
        let account = self.sign_in_account(id, "cancel")?;
        let flow = &account.sign_in;
        let mut operation = flow.operation();
        let active = flow
            .active(&operation, client, flow_id)
            .map_err(|detail| setup_error(id, "cancel", detail))?;
        if let Some(task) = &active.task {
            task.abort();
        }
        *operation = Operation::Idle;
        flow.change(flow_id, |state| {
            state.phase = Phase::Cancelled;
            state.interaction = Some(None);
            state.authorization_url = None;
            state.expires_at = None;
            state.message = Some("Sign-in cancelled.".to_owned());
        });
        let state = flow.view.borrow().state.clone();
        drop(operation);
        // The program may have finished a moment earlier.
        let (providers, sharing) = (self.clone(), self.sharing_sign_in(&account));
        tokio::spawn(async move { providers.check_again(&account, &sharing).await });
        Ok(state)
    }

    /// Signs an account out with the provider's program.
    ///
    /// # Errors
    ///
    /// What to tell the user.
    pub async fn sign_out(
        &self,
        id: &ProviderInstanceId,
    ) -> Result<ProviderAuthState, ProviderSetupError> {
        let account = self.sign_in_account(id, "logout")?;
        if account
            .antigravity()
            .is_some_and(AntigravityAccount::is_shared)
        {
            return Err(setup_error(
                id,
                "logout",
                "This account uses the sign-in of Antigravity on this computer. Sign out there, or sign in here to give Vanish a sign-in of its own.",
            ));
        }
        let sharing = {
            let _turn = lock(&self.0.signing_in);
            let sharing = self.sharing_sign_in(&account);
            check_shared(id, "logout", &sharing)?;
            let mut operation = account.sign_in.operation();
            match std::mem::replace(&mut *operation, Operation::Stopping) {
                Operation::Idle => {}
                Operation::Running(active) => active.task.iter().for_each(AbortHandle::abort),
                Operation::Stopping => {
                    return Err(setup_error(
                        id,
                        "logout",
                        "Provider setup is already stopping.",
                    ));
                }
            }
            sharing
        };
        let providers = self.clone();
        // Goes on when the client goes away, so that the account does not stay half signed out.
        let work = tokio::spawn(async move {
            let result = {
                let _using = providers.use_program(account.id()).await;
                providers.stop_using(&sharing).await;
                programs::sign_out(&account).await
            };
            providers.check_again(&account, &sharing).await;
            let state = match &result {
                Ok(message) => account.sign_in.settle(Phase::Idle, (*message).to_owned()),
                Err(_) => account
                    .sign_in
                    .settle(Phase::Failed, "Could not sign out. Try again.".to_owned()),
            };
            *account.sign_in.operation() = Operation::Idle;
            result.map(|_| state)
        });
        let result = work.await.unwrap_or_else(|error| {
            tracing::error!(%error, "signing out failed");
            Err("Could not sign out. Try again.".to_owned())
        });
        result.map_err(|detail| setup_error(id, "logout", detail))
    }

    /// Whether a message to an account is the command to sign it out, which its agent cannot do.
    #[must_use]
    pub fn is_sign_out_command(
        &self,
        id: &ProviderInstanceId,
        text: &str,
        has_attachments: bool,
    ) -> bool {
        !has_attachments
            && text.trim() == "/logout"
            && self
                .sign_in_account(id, "logout")
                .is_ok_and(|account| account.antigravity().is_some())
    }
}

fn check_shared(
    id: &ProviderInstanceId,
    operation: &str,
    sharing: &[Arc<Account>],
) -> Result<(), ProviderSetupError> {
    if sharing
        .iter()
        .skip(1)
        .any(|other| other.sign_in.is_changing())
    {
        let detail =
            "Another provider instance is changing this shared sign-in. Finish or cancel it first.";
        return Err(setup_error(id, operation, detail));
    }
    Ok(())
}

/// The ways to sign in an account offers.
pub(crate) fn methods(kind: &Kind) -> Option<Vec<ProviderAuthMethod>> {
    programs::methods(kind)
}
