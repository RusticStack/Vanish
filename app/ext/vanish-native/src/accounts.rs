//! The accounts of Claude Code, Codex and Antigravity on every server, their sign-in and the
//! installation of their programs. What a change means for the settings is in
//! `vanish_client::accounts`.
//!
//! No secret comes this way: of a saved one TSX learns only that there is one.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;

use indexmap::IndexMap;
use nsh_core::prelude::*;
use tokio::sync::Mutex;
use vanish_client::accounts::{self as rules, AccountError, Agent, Change, ModelChange};
use vanish_client::contracts::{
    DateTimeUtc, HttpQuotaAccountWindowsItemKind as Window, ProviderAuthCancelInput,
    ProviderAuthCompleteInput, ProviderAuthInteraction, ProviderAuthInteractionBrowserCallbackKind,
    ProviderAuthRespondInput, ProviderAuthResponse, ProviderAuthResponseCredentials,
    ProviderAuthStartInput, ProviderAuthState, ProviderAuthStatePhase as Signing,
    ProviderInstallCancelInput, ProviderInstallState, ProviderInstallStatePhase as Installing,
    ProviderInstanceId, ProviderSetupInput, ServerConfig, ServerProvider,
    ServerProviderAuthStatus as Auth, ServerProviderState as State, ServerProviderUsageLimits,
    ServerProviderUsageLimitsUnavailableReason as Unavailable, ServerRefreshProvidersInput,
    ServerSettingsFullWire, ServerUpdateSettingsInput, lit, methods,
};
use vanish_client::{Client, FeedEvent, ServerKey};

use crate::live::{self, LiveFeed, LiveValue};
use crate::threads::Provider;

/// One variable an account's program is started with.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct AccountVariable {
    pub name: String,
    /// Empty for a saved sensitive one.
    pub value: String,
    /// Kept apart on the server and never shown.
    pub sensitive: bool,
}

/// One setting of an account's program.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct AccountSetting {
    pub key: String,
    /// "saved" for a secret.
    pub value: String,
}

/// One model an account offers.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct AccountModel {
    pub slug: String,
    pub name: String,
    /// Added by the user.
    pub is_custom: bool,
    /// Not offered in the picker.
    pub hidden: bool,
    pub favorite: bool,
    /// The model whose choices one of the user's own offers.
    pub options_from: Option<String>,
    /// What sets it apart, in words.
    pub notes: Vec<String>,
}

/// How long a limit lasts.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum LimitKind {
    Session,
    Weekly,
    Monthly,
    Other,
}

/// One limit of a plan.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct LimitWindow {
    pub id: String,
    pub kind: LimitKind,
    pub label: String,
    /// From 0 to 100.
    pub used_percent: f64,
    /// Epoch milliseconds.
    pub resets_at: Option<f64>,
}

/// Why there are no limits to show.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum NoLimits {
    /// This program or plan reports none.
    Unsupported,
    ProbeFailed,
}

/// The limits as far as the vendor's program reports them.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct AccountLimits {
    /// Epoch milliseconds.
    pub checked_at: f64,
    pub windows: Vec<LimitWindow>,
    /// The user has not allowed reading what the limits need.
    pub needs_usage_access: bool,
    pub unavailable: Option<NoLimits>,
    pub message: Option<String>,
}

/// How an update of a program is going.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum UpdatePhase {
    Idle,
    Running,
    Failed,
}

/// Another version of the program to go to.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ProgramUpdate {
    /// Null when it is not known.
    pub latest_version: Option<String>,
    /// Vanish can do it.
    pub can_update: bool,
    /// What does it by hand.
    pub command: Option<String>,
    /// The present version does not work.
    pub required: bool,
    pub phase: UpdatePhase,
    pub message: Option<String>,
}

/// What the last check of a program found.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum AccountStatus {
    /// The first check is still to come.
    Checking,
    Ready,
    Warning,
    Error,
}

/// Whether an account is signed in.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum AuthStatus {
    Authenticated,
    Unauthenticated,
    Unknown,
}

/// One account of a vendor's program.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct Account {
    pub id: String,
    pub provider: Provider,
    /// The user's name for it; null for none.
    pub name: Option<String>,
    /// "#rrggbb".
    pub color: Option<String>,
    pub enabled: bool,
    /// The projects that do without it.
    pub off_in: Vec<String>,
    /// The model new chats start with, when they start with this account.
    pub default_model: Option<String>,
    /// The vendor's first account: reset and not removed.
    pub built_in: bool,
    /// A reset would do something.
    pub changed: bool,
    pub installed: bool,
    /// Vanish can run the vendor's installer.
    pub can_install: bool,
    pub version: Option<String>,
    pub status: AccountStatus,
    pub auth: AuthStatus,
    pub email: Option<String>,
    /// The plan.
    pub plan: Option<String>,
    /// What the last check found wrong.
    pub message: Option<String>,
    /// Vanish may read what the program wrote about past use.
    pub usage_access: bool,
    /// Favorites, shown, hidden.
    pub models: Vec<AccountModel>,
    pub environment: Vec<AccountVariable>,
    pub settings: Vec<AccountSetting>,
    /// Null until the first check.
    pub limits: Option<AccountLimits>,
    pub update: Option<ProgramUpdate>,
}

/// The accounts of one server.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ServerAccounts {
    pub server: String,
    /// Its config has arrived.
    pub loaded: bool,
    /// Why it has not.
    pub failure: Option<String>,
    /// Epoch milliseconds of the newest check.
    pub checked_at: Option<f64>,
    pub accounts: Vec<Account>,
}

/// What the user changes about an account; what is left out stays.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct AccountEdit {
    pub name: Option<String>,
    /// "" takes the color away.
    pub color: Option<String>,
    pub enabled: Option<bool>,
    pub usage_access: Option<bool>,
    /// All of them. A sensitive one without a value keeps what is saved.
    pub environment: Option<Vec<AccountVariable>>,
    /// All of them. One that is left out goes back to its default.
    pub settings: Option<Vec<AccountSetting>>,
}

thread_local! {
    static ALL: LiveValue<Vec<ServerAccounts>> = LiveValue::new(
        |changes| {
            let touched = |server: &vanish_client::ServerChanges| server.config || server.connection;
            changes.server_list || changes.servers.values().any(touched)
        },
        read,
    );
    static LATEST: RefCell<HashMap<String, Rc<Mutex<Option<Latest>>>>> = RefCell::default();
}

fn millis(at: &str) -> Option<f64> {
    let at: DateTimeUtc = serde_json::from_value(at.into()).ok()?;
    #[allow(clippy::cast_precision_loss)]
    Some(at.epoch_millis() as f64)
}

fn read(client: &Client) -> Vec<ServerAccounts> {
    client
        .servers()
        .iter()
        .map(|server| {
            let config = server.config.as_deref();
            let accounts: Vec<_> = config
                .into_iter()
                .flat_map(|config| config.providers.iter().map(move |found| (config, found)))
                .filter_map(|(config, found)| account(config, found))
                .collect();
            ServerAccounts {
                server: server.key.to_string(),
                loaded: config.is_some(),
                failure: match &server.connection.failure {
                    Some(failure) if config.is_none() => Some(failure.message.clone()),
                    _ => None,
                },
                checked_at: config
                    .into_iter()
                    .flat_map(|config| &config.providers)
                    .filter(|found| Agent::of(&found.driver).is_some())
                    .filter_map(|found| millis(&found.checked_at))
                    .reduce(f64::max),
                accounts,
            }
        })
        .collect()
}

fn account(config: &ServerConfig, found: &ServerProvider) -> Option<Account> {
    let id = found.instance_id.as_str();
    Some(Account {
        id: id.to_owned(),
        provider: match Agent::of(&found.driver)? {
            Agent::Claude => Provider::Claude,
            Agent::Codex => Provider::Codex,
            Agent::Antigravity => Provider::Antigravity,
        },
        name: found.display_name.clone(),
        color: found.accent_color.clone(),
        enabled: found.enabled,
        off_in: rules::off_in(config, id),
        default_model: rules::default_model(config, id),
        built_in: rules::is_built_in(found),
        changed: rules::is_changed(config, id),
        installed: found.installed,
        can_install: found.setup.as_ref().is_some_and(|setup| setup.can_install),
        version: found.version.clone(),
        status: match found.status {
            _ if rules::is_unchecked(found) => AccountStatus::Checking,
            State::Ready | State::Disabled => AccountStatus::Ready,
            State::Warning => AccountStatus::Warning,
            State::Error => AccountStatus::Error,
        },
        auth: match found.auth.status {
            Auth::Authenticated => AuthStatus::Authenticated,
            Auth::Unauthenticated => AuthStatus::Unauthenticated,
            Auth::Unknown => AuthStatus::Unknown,
        },
        email: found.auth.email.clone(),
        plan: found.auth.label.clone(),
        message: found.message.clone().filter(|_| found.enabled),
        usage_access: rules::may_read_usage(config, id),
        models: rules::models(config, found)
            .into_iter()
            .map(model)
            .collect(),
        environment: rules::environment(config, id)
            .into_iter()
            .map(|variable| AccountVariable {
                name: variable.name,
                value: variable.value,
                sensitive: variable.sensitive,
            })
            .collect(),
        settings: rules::settings(config, id)
            .into_iter()
            .map(|(key, value)| AccountSetting { key, value })
            .collect(),
        limits: found.usage_limits.as_ref().map(limits),
        update: rules::update(found).map(|update| ProgramUpdate {
            latest_version: update.version,
            can_update: update.can_update,
            command: update.command,
            required: update.required,
            phase: match update.stage {
                rules::UpdateStage::Idle => UpdatePhase::Idle,
                rules::UpdateStage::Running => UpdatePhase::Running,
                rules::UpdateStage::Failed => UpdatePhase::Failed,
            },
            message: update.message,
        }),
    })
}

fn model(model: rules::Model) -> AccountModel {
    AccountModel {
        slug: model.slug,
        name: model.name,
        is_custom: model.is_custom,
        hidden: model.hidden,
        favorite: model.favorite,
        options_from: model.options_from,
        notes: model.notes.into_iter().map(str::to_owned).collect(),
    }
}

fn limits(limits: &ServerProviderUsageLimits) -> AccountLimits {
    let unavailable = limits.unavailable.as_ref();
    AccountLimits {
        checked_at: millis(&limits.checked_at).unwrap_or_default(),
        windows: limits
            .windows
            .iter()
            .map(|window| LimitWindow {
                id: window.id.clone(),
                kind: match window.kind {
                    Window::Session => LimitKind::Session,
                    Window::Weekly => LimitKind::Weekly,
                    Window::Monthly => LimitKind::Monthly,
                    Window::Other => LimitKind::Other,
                },
                label: window.label.clone(),
                used_percent: window.used_percent,
                resets_at: window.resets_at.as_deref().and_then(millis),
            })
            .collect(),
        needs_usage_access: limits.needs_usage_access.is_some(),
        unavailable: unavailable.map(|unavailable| match unavailable.reason {
            Unavailable::Unsupported => NoLimits::Unsupported,
            Unavailable::ProbeFailed => NoLimits::ProbeFailed,
        }),
        message: unavailable.and_then(|unavailable| unavailable.message.clone()),
    }
}

/// The settings a server answered the last change with, for as long as the client shows the
/// ones from before. An account is sent back whole, so a second change must not start from those.
struct Latest {
    shown: Arc<ServerConfig>,
    settings: ServerSettingsFullWire,
}

/// Works out a change on the newest settings and saves it. The changes of a server go one by one.
async fn save<T>(
    server: String,
    change: impl FnOnce(&ServerConfig) -> Result<(T, ServerUpdateSettingsInput), AccountError>,
) -> Result<T, String> {
    let latest = LATEST.with_borrow_mut(|all| all.entry(server.clone()).or_default().clone());
    let mut latest = latest.lock().await;
    let key = ServerKey::new(server);
    let shown = config(&key)?;
    let newer = latest
        .take()
        .filter(|latest| Arc::ptr_eq(&latest.shown, &shown))
        .map(|latest| ServerConfig {
            settings: latest.settings,
            ..(*shown).clone()
        });
    let (result, input) =
        change(newer.as_ref().unwrap_or(&shown)).map_err(|error| error.to_string())?;
    let answer =
        live::command(|client| client.call::<methods::ServerUpdateSettings>(key, &input)).await?;
    // The same settings, in a type of their own in the protocol.
    let settings = serde_json::to_value(&answer).and_then(serde_json::from_value);
    *latest = settings.ok().map(|settings| Latest { shown, settings });
    Ok(result)
}

fn config(server: &ServerKey) -> Result<Arc<ServerConfig>, String> {
    let client = live::client().ok_or("Not connected to a server.")?;
    client
        .server(server)
        .and_then(|server| server.config.clone())
        .ok_or_else(|| "This computer is not connected.".to_owned())
}

async fn change(server: String, id: String, change: Change) -> Result<(), String> {
    save(server, |config| {
        Ok(((), rules::change(config, &id, change)?))
    })
    .await
}

async fn change_models(server: String, id: String, change: ModelChange) -> Result<(), String> {
    save(server, |config| {
        Ok(((), rules::change_models(config, &id, change)?))
    })
    .await
}

fn instance(id: String) -> Result<ProviderInstanceId, String> {
    ProviderInstanceId::new(id).map_err(|_| AccountError::Gone.to_string())
}

/// The accounts of every server.
#[module]
pub struct Accounts;

#[module]
impl Accounts {
    /// Every server with its accounts.
    pub fn now() -> Vec<ServerAccounts> {
        ALL.with(LiveValue::now)
    }

    /// Hears every later state.
    pub fn on_change(#[args(accounts)] listener: Callback<Vec<ServerAccounts>>) -> Stop {
        ALL.with(|all| all.on_change(listener))
    }

    /// Asks every program of a server again.
    pub async fn refresh(server: String) -> Result<(), String> {
        let input = ServerRefreshProvidersInput {
            instance_id: None,
            cwd: None,
            fresh: Some(true),
            refresh_models: Some(true),
            model_catalog_only: None,
            limits_only: None,
            reload_secrets: None,
            workspace_snapshots_on_demand: None,
            usage_limits_command: None,
            provider_catalogs_on_demand: None,
            omit_providers: None,
            machine_catalog: None,
        };
        let server = ServerKey::new(server);
        live::command(|client| client.call::<methods::ServerRefreshProviders>(server, &input))
            .await?;
        Ok(())
    }

    /// Adds an account with a folder of its own and gives its id. It is not signed in yet.
    pub async fn add(
        server: String,
        provider: Provider,
        name: String,
        color: Option<String>,
    ) -> Result<String, String> {
        let agent = match provider {
            Provider::Claude => Agent::Claude,
            Provider::Codex => Agent::Codex,
            Provider::Antigravity => Agent::Antigravity,
        };
        let id = save(server, |config| rules::add(config, agent, &name, color)).await?;
        Ok(id.as_str().to_owned())
    }

    /// Changes an account.
    pub async fn change(server: String, id: String, edit: AccountEdit) -> Result<(), String> {
        let edit = Change {
            name: edit.name,
            color: edit
                .color
                .map(|color| Some(color).filter(|color| !color.is_empty())),
            enabled: edit.enabled,
            usage_access: edit.usage_access,
            environment: edit.environment.map(|variables| {
                let own = |variable: AccountVariable| rules::Variable {
                    name: variable.name,
                    value: variable.value,
                    sensitive: variable.sensitive,
                };
                variables.into_iter().map(own).collect()
            }),
            settings: edit.settings.map(|settings| {
                let pair = |setting: AccountSetting| (setting.key, setting.value);
                settings.into_iter().map(pair).collect::<BTreeMap<_, _>>()
            }),
        };
        change(server, id, edit).await
    }

    /// Removes an added account, or resets a vendor's first one. The program's folder stays.
    pub async fn remove(server: String, id: String) -> Result<(), String> {
        save(server, |config| Ok(((), rules::remove(config, &id)?))).await
    }

    /// Lets a project use the account like all others, or do without it.
    pub async fn use_in_project(
        server: String,
        id: String,
        project: String,
        used: bool,
    ) -> Result<(), String> {
        save(server, |config| {
            Ok(((), rules::use_in_project(config, &id, &project, used)?))
        })
        .await
    }

    /// Starts every new chat of the server with this account; null lets Vanish choose.
    pub async fn set_default(server: String, id: Option<String>) -> Result<(), String> {
        save(server, |config| {
            Ok(((), rules::set_default(config, id.as_deref())?))
        })
        .await
    }

    /// Hides models from the picker or shows them again.
    pub async fn hide_models(
        server: String,
        id: String,
        slugs: Vec<String>,
        hidden: bool,
    ) -> Result<(), String> {
        change_models(server, id, ModelChange::Hide { slugs, hidden }).await
    }

    /// Stars a model or takes its star away.
    pub async fn set_favorite(
        server: String,
        id: String,
        slug: String,
        favorite: bool,
    ) -> Result<(), String> {
        change_models(server, id, ModelChange::Favorite { slug, favorite }).await
    }

    /// Moves a model one place within its group.
    pub async fn move_model(
        server: String,
        id: String,
        slug: String,
        down: bool,
    ) -> Result<(), String> {
        change_models(server, id, ModelChange::Move { slug, down }).await
    }

    /// Adds a model the program does not list.
    pub async fn add_model(server: String, id: String, slug: String) -> Result<(), String> {
        change_models(server, id, ModelChange::Add { slug }).await
    }

    /// Names one of the user's own models and says whose choices it offers.
    pub async fn edit_model(
        server: String,
        id: String,
        slug: String,
        name: String,
        options_from: Option<String>,
    ) -> Result<(), String> {
        let change = ModelChange::Edit {
            slug,
            name,
            options_from,
        };
        change_models(server, id, change).await
    }

    /// Removes one of the user's own models.
    pub async fn remove_model(server: String, id: String, slug: String) -> Result<(), String> {
        change_models(server, id, ModelChange::Remove { slug }).await
    }

    /// Starts the sign-in of the vendor's program; without a method, its first one.
    pub async fn start_sign_in(
        server: String,
        id: String,
        method: Option<String>,
    ) -> Result<(), String> {
        let input = ProviderAuthStartInput {
            instance_id: instance(id)?,
            method_id: method,
            return_url: None,
            callback_mode: None,
        };
        let server = ServerKey::new(server);
        live::command(|client| client.call::<methods::ProviderAuthStart>(server, &input)).await?;
        Ok(())
    }

    /// Hands the program the code or address its page gave the user.
    pub async fn finish_sign_in(
        server: String,
        id: String,
        flow: String,
        pasted: String,
    ) -> Result<(), String> {
        let input = ProviderAuthCompleteInput {
            instance_id: instance(id)?,
            flow_id: flow,
            callback_url: pasted,
        };
        let server = ServerKey::new(server);
        live::command(|client| client.call::<methods::ProviderAuthComplete>(server, &input))
            .await?;
        Ok(())
    }

    /// Hands the program what it asks for. It goes to the vendor's program and is not kept.
    pub async fn answer_sign_in(
        server: String,
        id: String,
        flow: String,
        interaction: String,
        values: Vec<AccountSetting>,
    ) -> Result<(), String> {
        let pair = |value: AccountSetting| (value.key, value.value);
        let input = ProviderAuthRespondInput {
            instance_id: instance(id)?,
            flow_id: flow,
            interaction_id: interaction,
            response: ProviderAuthResponse::Credentials(ProviderAuthResponseCredentials {
                r#type: lit::Credentials,
                values: values.into_iter().map(pair).collect::<IndexMap<_, _>>(),
            }),
        };
        let server = ServerKey::new(server);
        live::command(|client| client.call::<methods::ProviderAuthRespond>(server, &input)).await?;
        Ok(())
    }

    /// Ends a sign-in that has not finished.
    pub async fn cancel_sign_in(server: String, id: String, flow: String) -> Result<(), String> {
        let input = ProviderAuthCancelInput {
            instance_id: instance(id)?,
            flow_id: flow,
        };
        let server = ServerKey::new(server);
        live::command(|client| client.call::<methods::ProviderAuthCancel>(server, &input)).await?;
        Ok(())
    }

    /// Lets the vendor's program sign out.
    pub async fn sign_out(server: String, id: String) -> Result<(), String> {
        let input = ProviderSetupInput {
            instance_id: instance(id)?,
        };
        let server = ServerKey::new(server);
        live::command(|client| client.call::<methods::ProviderAuthLogout>(server, &input)).await?;
        Ok(())
    }

    /// Runs the vendor's own installer.
    pub async fn install(server: String, id: String) -> Result<(), String> {
        let input = ProviderSetupInput {
            instance_id: instance(id)?,
        };
        let server = ServerKey::new(server);
        live::command(|client| client.call::<methods::ProviderInstallStart>(server, &input))
            .await?;
        Ok(())
    }

    /// Stops the installer.
    pub async fn cancel_install(
        server: String,
        id: String,
        operation: String,
    ) -> Result<(), String> {
        let input = ProviderInstallCancelInput {
            instance_id: instance(id)?,
            operation_id: operation,
        };
        let server = ServerKey::new(server);
        live::command(|client| client.call::<methods::ProviderInstallCancel>(server, &input))
            .await?;
        Ok(())
    }

    /// Brings the program to the version its account's `update` names.
    pub async fn update(server: String, id: String) -> Result<(), String> {
        let server = ServerKey::new(server);
        let config = config(&server)?;
        let input = rules::update_request(&config, &id).map_err(|error| error.to_string())?;
        live::command(|client| client.call::<methods::ServerUpdateProvider>(server, &input))
            .await?;
        Ok(())
    }
}

/// How far a sign-in is.
#[derive(Debug, Clone, Copy, Default, PartialEq, PropEnum)]
pub enum SignInPhase {
    #[default]
    Idle,
    Starting,
    Waiting,
    Verifying,
    Succeeded,
    Failed,
    Cancelled,
}

/// One way to sign in.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SignInMethod {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
}

/// What the program wants from the user.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum SignInStep {
    /// Open `url` and paste what `accepts` says.
    Browser,
    /// Open `url` and type `code` there.
    DeviceCode,
    /// Fill in `fields`.
    Credentials,
}

/// What a page hands back.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum Pasted {
    Code,
    Url,
}

/// One field to fill in.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SignInField {
    pub name: String,
    pub label: String,
    pub secret: bool,
}

/// One question of the program. What does not belong to its step is empty.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SignInInteraction {
    pub step: SignInStep,
    pub id: String,
    pub url: String,
    pub accepts: Option<Pasted>,
    pub code: String,
    pub fields: Vec<SignInField>,
}

/// The sign-in of one account as its program runs it.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct SignInState {
    pub phase: SignInPhase,
    /// Names the running sign-in in the commands.
    pub flow: Option<String>,
    pub message: Option<String>,
    pub methods: Vec<SignInMethod>,
    pub interaction: Option<SignInInteraction>,
}

fn interaction(asked: ProviderAuthInteraction) -> Option<SignInInteraction> {
    let empty = SignInInteraction {
        step: SignInStep::Browser,
        id: String::new(),
        url: String::new(),
        accepts: None,
        code: String::new(),
        fields: Vec::new(),
    };
    Some(match asked {
        ProviderAuthInteraction::Browser(page) => SignInInteraction {
            id: page.id,
            url: page.url,
            accepts: (page.accepts_callback == Some(true)).then_some(match page.callback_kind {
                Some(ProviderAuthInteractionBrowserCallbackKind::Code) => Pasted::Code,
                _ => Pasted::Url,
            }),
            ..empty
        },
        ProviderAuthInteraction::DeviceCode(device) => SignInInteraction {
            step: SignInStep::DeviceCode,
            id: device.id,
            url: device.url,
            code: device.user_code,
            ..empty
        },
        // None of the three programs asks in a terminal.
        ProviderAuthInteraction::Terminal(_) => return None,
        ProviderAuthInteraction::Credentials(form) => SignInInteraction {
            step: SignInStep::Credentials,
            id: form.id,
            fields: form
                .fields
                .into_iter()
                .map(|field| SignInField {
                    name: field.name,
                    label: field.label,
                    secret: field.secret,
                })
                .collect(),
            ..empty
        },
    })
}

fn sign_in(state: ProviderAuthState) -> SignInState {
    SignInState {
        phase: match state.phase {
            Signing::Idle => SignInPhase::Idle,
            Signing::Starting => SignInPhase::Starting,
            Signing::Waiting => SignInPhase::Waiting,
            Signing::Verifying => SignInPhase::Verifying,
            Signing::Succeeded => SignInPhase::Succeeded,
            Signing::Failed => SignInPhase::Failed,
            Signing::Cancelled => SignInPhase::Cancelled,
        },
        flow: state.flow_id,
        message: state.message,
        methods: state
            .methods
            .unwrap_or_default()
            .into_iter()
            .map(|method| SignInMethod {
                id: method.id,
                name: method.name,
                description: method.description,
            })
            .collect(),
        interaction: state.interaction.flatten().and_then(interaction),
    }
}

/// Follows the sign-in of one account while it exists.
#[class]
pub struct SignIn(LiveFeed<SignInState>);

#[class]
impl SignIn {
    /// Follows the sign-in of this account.
    pub fn new(server: String, id: String) -> Result<SignIn, String> {
        let input = ProviderSetupInput {
            instance_id: instance(id)?,
        };
        let feed = LiveFeed::new::<methods::ProviderAuthSubscribe>(
            ServerKey::new(server),
            &input,
            |state: &mut SignInState, event| match event {
                FeedEvent::Value(next) => *state = sign_in(next),
                // The next value replaces everything.
                FeedEvent::Restarted => {}
                FeedEvent::Failed(error) => {
                    *state = SignInState {
                        message: Some(error.to_string()),
                        ..SignInState::default()
                    };
                }
            },
        );
        Ok(SignIn(feed))
    }

    /// The state so far.
    pub fn now(&self) -> SignInState {
        self.0.now()
    }

    /// Hears every later state.
    pub fn on_change(&self, #[args(state)] listener: Callback<SignInState>) -> Stop {
        self.0.on_change(listener)
    }
}

/// How far an installation is.
#[derive(Debug, Clone, Copy, Default, PartialEq, PropEnum)]
pub enum InstallPhase {
    /// None runs. Whether the program is there is the account's `installed`.
    #[default]
    Idle,
    Downloading,
    Extracting,
    Verifying,
    Failed,
}

/// The installation of a program.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct InstallState {
    pub phase: InstallPhase,
    /// Names the running installation in the commands.
    pub operation: Option<String>,
    pub downloaded_bytes: f64,
    pub total_bytes: Option<f64>,
    pub message: Option<String>,
}

#[allow(clippy::cast_precision_loss)]
fn installing(state: ProviderInstallState) -> InstallState {
    InstallState {
        phase: match state.phase {
            Installing::Idle | Installing::Succeeded | Installing::Cancelled => InstallPhase::Idle,
            Installing::Downloading => InstallPhase::Downloading,
            Installing::Extracting => InstallPhase::Extracting,
            Installing::Verifying => InstallPhase::Verifying,
            Installing::Failed => InstallPhase::Failed,
        },
        operation: state.operation_id,
        downloaded_bytes: state.downloaded_bytes as f64,
        total_bytes: state.total_bytes.map(|bytes| bytes as f64),
        message: state.message,
    }
}

/// Follows the installation of an account's program while it exists.
#[class]
pub struct ProgramInstall(LiveFeed<InstallState>);

#[class]
impl ProgramInstall {
    /// Follows the installation of this account's program.
    pub fn new(server: String, id: String) -> Result<ProgramInstall, String> {
        let input = ProviderSetupInput {
            instance_id: instance(id)?,
        };
        let feed = LiveFeed::new::<methods::ProviderInstallSubscribe>(
            ServerKey::new(server),
            &input,
            |state: &mut InstallState, event| match event {
                FeedEvent::Value(next) => *state = installing(next),
                FeedEvent::Restarted => {}
                FeedEvent::Failed(error) => {
                    *state = InstallState {
                        message: Some(error.to_string()),
                        ..InstallState::default()
                    };
                }
            },
        );
        Ok(ProgramInstall(feed))
    }

    /// The state so far.
    pub fn now(&self) -> InstallState {
        self.0.now()
    }

    /// Hears every later state.
    pub fn on_change(&self, #[args(state)] listener: Callback<InstallState>) -> Stop {
        self.0.on_change(listener)
    }
}

pub fn register(registry: &mut Registry) {
    registry
        .module::<Accounts>()
        .class::<SignIn>()
        .class::<ProgramInstall>();
}
