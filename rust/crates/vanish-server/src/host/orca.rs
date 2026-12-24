//! Where an import from Orca puts things: accounts in the settings, projects, and chats with their
//! history in the core.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use vanish_contracts::{
    CommandId, DateTimeUtc, ProjectId, ProviderDriverKind, ProviderInstanceConfig,
    ProviderInstanceId, ProviderOptionDescriptor, ServerProvider, ServerProviderModel,
    ServerSettings, ServerSettingsPatch,
};
use vanish_core::ids as core_ids;
use vanish_core::model::{ImportOrigin, ImportedThread, Records};
use vanish_core::store::reads;
use vanish_orca::{
    Access, Account, Chat, Continuation, Existing, History, Host, HostError, Known, KnownChat,
    Lookup, Models, NewChat, Project, Provider, Role,
};
use vanish_settings::files::write_atomic;
use vanish_workspace::paths;

use crate::host::records::{now, project_settings};
use crate::ids;
use crate::rpc::blocking;
use crate::server::Server;

/// The longest id of an account, and of the name in it.
const MAX_ID: usize = 64;
const MAX_SLUG: usize = 48;
/// `agy`'s own data folder in `~/.gemini`.
const ANTIGRAVITY_DATA: &str = "antigravity-cli";
const TRUNCATED: &str = "Earlier messages were not imported. This chat keeps the first request and \
    the most recent history. The original session transcript is unchanged.";

fn failed(error: impl std::fmt::Display) -> HostError {
    HostError(error.to_string())
}

fn driver(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "claudeAgent",
        Provider::Codex => "codex",
        Provider::Antigravity => "antigravity",
    }
}

/// The accounts Orca's became, by the import's key. One that is here and no longer in the settings
/// was removed by the user.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Ledger {
    #[serde(default)]
    accounts: BTreeMap<String, String>,
}

pub(crate) struct OrcaHost {
    server: Arc<Server>,
    /// The accounts with the models they offer.
    offered: Arc<[ServerProvider]>,
    models: Models,
    ledger: Mutex<Ledger>,
    ledger_path: PathBuf,
}

/// Where an account keeps its sign-in, as far as an import can meet it again.
#[derive(Debug, PartialEq, Eq)]
enum Place {
    Folder(String),
    /// `agy` in place: its folder and the name of the data folder in it.
    Antigravity(String, String),
}

fn folder_key(path: &Path) -> String {
    let text = paths::text(path).replace('\\', "/");
    let text = text.trim_end_matches('/');
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text.to_owned()
    }
}

fn place(home: &str, driver: &str, config: Option<&Value>) -> Option<Place> {
    let text = |name: &str| {
        let text = config?.get(name)?.as_str()?.trim();
        (!text.is_empty()).then(|| text.to_owned())
    };
    let key = |folder: &str| folder_key(Path::new(&paths::expand_home(folder, home)));
    match driver {
        "claudeAgent" => {
            let folder = text("homePath").unwrap_or_else(|| "~/.claude".to_owned());
            Some(Place::Folder(key(&folder)))
        }
        // The shadow folder holds the sign-in, the other one only the sessions.
        "codex" => {
            let folder = text("shadowHomePath").or_else(|| text("homePath"));
            Some(Place::Folder(key(
                &folder.unwrap_or_else(|| "~/.codex".to_owned())
            )))
        }
        "antigravity" => Some(Place::Antigravity(
            key(&text("geminiDir")?),
            text("appDataDir").unwrap_or_else(|| ANTIGRAVITY_DATA.to_owned()),
        )),
        _ => None,
    }
}

/// Where a live account keeps its sign-in. The settings alone do not tell: a variable can name the
/// folder, and Antigravity starts with the one of the computer.
fn place_in_use(account: &vanish_providers::registry::Account, driver: &str) -> Option<Place> {
    match driver {
        "claudeAgent" => Some(Place::Folder(folder_key(
            &account.claude()?.sign_in_folder(),
        ))),
        "codex" => Some(Place::Folder(folder_key(
            &account.codex()?.sign_in_folder(),
        ))),
        "antigravity" => {
            let antigravity = account.antigravity()?;
            let (gemini, data) = (antigravity.gemini_folder()?, antigravity.data_folder()?);
            let name = paths::text(data.strip_prefix(&gemini).ok()?);
            Some(Place::Antigravity(folder_key(&gemini), name))
        }
        _ => None,
    }
}

/// The account at this place: the user's own ones first, then the one each program has anyway.
fn account_at(settings: &ServerSettings, home: &str, driver: &str, at: &Place) -> Option<String> {
    let held = &settings.provider_instances;
    held.iter()
        .filter(|(_, instance)| instance.driver.as_str() == driver)
        .find(|(_, instance)| place(home, driver, instance.config.as_ref()).as_ref() == Some(at))
        .map(|(id, _)| id.to_string())
        .or_else(|| {
            let has_own = held.keys().any(|id| id.as_str() == driver);
            (!has_own && place(home, driver, None).as_ref() == Some(at)).then(|| driver.to_owned())
        })
}

/// As the app names a new account.
fn slug(name: &str) -> String {
    let mut slug = String::new();
    for character in name.trim().to_lowercase().chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character);
        } else if !slug.is_empty() && !slug.ends_with('_') {
            slug.push('_');
        }
    }
    slug.truncate(MAX_SLUG);
    slug.truncate(slug.trim_end_matches('_').len());
    if slug.is_empty() {
        "account".to_owned()
    } else {
        slug
    }
}

/// Whether an account keeps its sign-in in `~/<folder>`, however its path is written.
fn is_folder_used(settings: &ServerSettings, folder: &str) -> bool {
    let tail = folder.trim_start_matches('~');
    settings.provider_instances.values().any(|held| {
        ["homePath", "shadowHomePath"].iter().any(|key| {
            let path = held.config.as_ref().and_then(|config| config.get(*key));
            path.and_then(Value::as_str)
                .is_some_and(|path| folder_key(Path::new(path.trim())).ends_with(tail))
        })
    })
}

/// A free id for an account of this name, and a free folder in `parent`.
fn free_id(
    settings: &ServerSettings,
    driver: &str,
    name: &str,
    parent: Option<&str>,
) -> (String, Option<String>) {
    let slug = slug(name);
    let mut number = 1_u32;
    loop {
        let suffix = if number == 1 {
            String::new()
        } else {
            format!("_{number}")
        };
        let room = MAX_ID - driver.len() - 1 - suffix.len();
        let slug = slug.get(..room).unwrap_or(&slug);
        let id = format!("{driver}_{slug}{suffix}");
        let folder = parent.map(|parent| format!("{parent}/{slug}{suffix}"));
        let taken = settings
            .provider_instances
            .keys()
            .any(|held| held.as_str() == id)
            || folder
                .as_ref()
                .is_some_and(|folder| is_folder_used(settings, folder));
        if !taken {
            return (id, folder);
        }
        number += 1;
    }
}

/// The level as the model's own option, when it has one that knows it.
fn reasoning(model: &ServerProviderModel, level: &str) -> Option<Value> {
    let descriptors = model.capabilities.as_ref()?.option_descriptors.as_ref()?;
    descriptors.iter().find_map(|descriptor| {
        let ProviderOptionDescriptor::Select(select) = descriptor else {
            return None;
        };
        let known = select.options.iter().any(|choice| choice.id == level);
        known.then(|| json!([{ "id": select.id, "value": level }]))
    })
}

/// The records of a chat that ran elsewhere.
fn records(
    chat: &NewChat<'_>,
    instance: &str,
    selection: &Value,
    runtime_mode: &Value,
    worktree: Option<&Path>,
) -> Result<Records, HostError> {
    fn read<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, HostError> {
        serde_json::from_value(value).map_err(failed)
    }

    let NewChat {
        chat: source,
        history,
        ..
    } = chat;
    let thread_id = format!("import:{}", ids::uuid().map_err(failed)?);
    let updated_at = DateTimeUtc::parse(&source.updated_at).unwrap_or_else(now);
    let created_at = source
        .created_at
        .as_deref()
        .and_then(DateTimeUtc::parse)
        .map_or(updated_at, |created| created.min(updated_at));
    let driver = driver(source.provider);

    let mut records = Records::default();
    let mut active = None;
    if !matches!(source.continuation, Continuation::HistoryOnly { .. }) {
        let id = core_ids::provider_thread(
            &ProviderDriverKind::new(driver).map_err(failed)?,
            Some(&ProviderInstanceId::new(instance).map_err(failed)?),
            &source.session_id,
        );
        records.provider_threads.push(read(json!({
            "id": id,
            "driver": driver,
            "providerInstanceId": instance,
            "providerSessionId": null,
            "appThreadId": thread_id,
            "ownerNodeId": null,
            "nativeThreadRef": {
                "driver": driver, "nativeId": source.session_id, "strength": "strong",
            },
            "nativeConversationHeadRef": null,
            "status": "idle",
            "firstRunOrdinal": null,
            "lastRunOrdinal": null,
            "handoffIds": [],
            "forkedFrom": null,
            "pendingBackgroundTasks": [],
            "createdAt": created_at,
            "updatedAt": updated_at,
        }))?);
        active = Some(id);
    }
    records.threads.push(read(json!({
        "createdBy": "system",
        "creationSource": "server",
        "id": thread_id,
        "projectId": chat.project_id,
        "title": source.title,
        "providerInstanceId": instance,
        "modelSelection": selection,
        "runtimeMode": runtime_mode,
        "interactionMode": "default",
        "branch": chat.branch.filter(|_| worktree.is_some()),
        "worktreePath": worktree.map(paths::text),
        "linkedPullRequest": null,
        "branchPullRequest": null,
        "activeProviderThreadId": active,
        "historyOrigin": "v1_import",
        "lineage": {
            "parentThreadId": null, "relationshipToParent": null, "rootThreadId": thread_id,
        },
        "forkedFrom": null,
        "createdAt": created_at,
        "updatedAt": updated_at,
        "archivedAt": null,
        "settledOverride": "settled",
        "settledAt": updated_at,
        "unsettledAt": null,
        "snoozedUntil": null,
        "snoozedAt": null,
        "pinnedAt": null,
        "pinOrderKey": null,
        "activeOrderKey": null,
        "lastVisitedAt": null,
        "deletedAt": null,
    }))?);

    let item = |id: String, ordinal: usize, at: DateTimeUtc, own: Value| {
        let mut item = json!({
            "id": id,
            "threadId": thread_id,
            "runId": null,
            "nodeId": null,
            "providerThreadId": null,
            "providerTurnId": null,
            "nativeItemRef": null,
            "parentItemId": null,
            "ordinal": ordinal,
            "status": "completed",
            "title": null,
            "startedAt": at,
            "completedAt": at,
            "updatedAt": at,
        });
        if let (Value::Object(item), Value::Object(own)) = (&mut item, own) {
            item.extend(own);
        }
        read(item)
    };
    if history.truncated {
        let own = json!({ "type": "system_notice", "message": TRUNCATED });
        let id = format!("import:history-truncated:{thread_id}");
        records.turn_items.push(item(id, 0, created_at, own)?);
    }
    // Messages are shown by their time, so none may be older than the one before it.
    let mut at = created_at;
    for (index, message) in history.messages.iter().enumerate() {
        let said = message.created_at.as_deref().and_then(DateTimeUtc::parse);
        at = said.map_or(at, |said| said.max(at));
        let is_user = message.role == Role::User;
        let message_id = format!("{thread_id}:{index:06}");
        records.messages.push(read(json!({
            "createdBy": if is_user { "user" } else { "agent" },
            "creationSource": "server",
            "id": message_id,
            "threadId": thread_id,
            "runId": null,
            "nodeId": null,
            "role": if is_user { "user" } else { "assistant" },
            "text": message.text,
            "attachments": [],
            "streaming": false,
            "createdAt": at,
            "updatedAt": at,
        }))?);
        let own = if is_user {
            json!({
                "type": "user_message",
                "createdBy": "user",
                "creationSource": "server",
                "messageId": message_id,
                "inputIntent": "turn_start",
                "text": message.text,
                "attachments": [],
            })
        } else {
            json!({
                "type": "assistant_message",
                "messageId": message_id,
                "text": message.text,
                "streaming": false,
            })
        };
        let id = format!("import:turn-item:{thread_id}:{index:06}");
        records.turn_items.push(item(id, index + 1, at, own)?);
    }
    Ok(records)
}

impl OrcaHost {
    pub(crate) async fn open(server: Arc<Server>) -> Self {
        let offered = server.providers.snapshots();
        let mut models = Models::default();
        for account in offered.iter() {
            let provider = match account.driver.as_str() {
                "claudeAgent" => Provider::Claude,
                "codex" => Provider::Codex,
                "antigravity" => Provider::Antigravity,
                _ => continue,
            };
            for model in &account.models {
                models.add(provider, &model.slug);
            }
        }
        let ledger_path = server.paths.state_dir.join("orca-import.json");
        let path = ledger_path.clone();
        let ledger = blocking(move || {
            let text = std::fs::read(path).ok()?;
            serde_json::from_slice(&text)
                .inspect_err(
                    |error| tracing::warn!(%error, "the notes of the last import are lost"),
                )
                .ok()
        });
        Self {
            ledger: Mutex::new(ledger.await.unwrap_or_default()),
            ledger_path,
            offered,
            models,
            server,
        }
    }

    fn settings(&self) -> Result<Arc<ServerSettings>, HostError> {
        self.server.settings.get().map_err(failed)
    }

    fn home(&self) -> String {
        self.server.records.home_text()
    }

    fn place_of(&self, account: &Account) -> Option<Place> {
        if account.access == Access::NeedsSignIn {
            return None;
        }
        let home = self.home();
        match (account.provider, &account.folder) {
            (Provider::Antigravity, _) => {
                let config = json!({ "geminiDir": "~/.gemini" });
                place(&home, "antigravity", Some(&config))
            }
            (_, Some(folder)) => Some(Place::Folder(folder_key(folder))),
            (provider, None) => place(&home, driver(provider), None),
        }
    }

    /// The account that is or works at this place already.
    fn account_at(&self, settings: &ServerSettings, driver: &str, at: &Place) -> Option<String> {
        account_at(settings, &self.home(), driver, at).or_else(|| {
            let accounts = self.server.providers.accounts();
            let mut accounts = accounts.iter();
            let found =
                accounts.find(|account| place_in_use(account, driver).as_ref() == Some(at))?;
            Some(found.id().to_string())
        })
    }

    /// Adds the account to the settings under a new id.
    async fn save_account(
        &self,
        driver: &'static str,
        name: Option<&str>,
        parent: Option<(&'static str, &'static str)>,
        mut config: Value,
    ) -> Result<String, HostError> {
        let settings = self.settings()?;
        let is_saved = |id: &str| {
            settings
                .provider_instances
                .keys()
                .any(|held| held.as_str() == id)
        };
        // What each program has anyway gets the plain id, as long as nobody set it up.
        let id = if name.is_none() && !is_saved(driver) {
            driver.to_owned()
        } else {
            let folder = parent.map(|(_, folder)| folder);
            let (id, folder) = free_id(&settings, driver, name.unwrap_or("default"), folder);
            if let (Some((key, _)), Some(folder)) = (parent, folder) {
                config[key] = folder.into();
            }
            id
        };
        let instance: ProviderInstanceConfig = serde_json::from_value(json!({
            "driver": driver,
            "enabled": true,
            "config": config,
        }))
        .map_err(failed)?;
        let instance = ProviderInstanceConfig {
            display_name: name.map(str::to_owned),
            ..instance
        };
        let mutation = serde_json::from_value(json!({
            "operation": "create", "instanceId": id, "instance": instance,
        }))
        .map_err(failed)?;
        let settings = Arc::clone(&self.server.settings);
        blocking(move || {
            settings.update_provider_instance(&mutation, &ServerSettingsPatch::default())
        })
        .await
        .map_err(failed)?;
        Ok(id)
    }

    async fn remember(&self, key: &str, id: &str) -> Result<(), HostError> {
        let text = {
            let mut ledger = self.ledger.lock().unwrap_or_else(PoisonError::into_inner);
            if ledger.accounts.get(key).is_some_and(|held| held == id) {
                return Ok(());
            }
            ledger.accounts.insert(key.to_owned(), id.to_owned());
            serde_json::to_vec_pretty(&*ledger).map_err(failed)?
        };
        let path = self.ledger_path.clone();
        blocking(move || write_atomic(&path, &text))
            .await
            .map_err(failed)
    }

    /// The account a chat runs on.
    async fn account_for(&self, chat: &NewChat<'_>) -> Result<String, HostError> {
        if let Some(id) = chat.account_id {
            return Ok(id.to_owned());
        }
        let driver = driver(chat.chat.provider);
        let (settings, home) = (self.settings()?, self.home());
        let Continuation::Antigravity {
            gemini_dir,
            app_data_dir,
        } = &chat.chat.continuation
        else {
            let default = place(&home, driver, None);
            let held = default.and_then(|at| self.account_at(&settings, driver, &at));
            return Ok(held.unwrap_or_else(|| driver.to_owned()));
        };
        // `agy` finds a conversation only with the pair of folders that holds it.
        let at = Place::Antigravity(folder_key(gemini_dir), app_data_dir.clone());
        if let Some(id) = self.account_at(&settings, driver, &at) {
            return Ok(id);
        }
        let name =
            (app_data_dir != ANTIGRAVITY_DATA).then(|| format!("Antigravity {app_data_dir}"));
        let config = json!({ "geminiDir": paths::text(gemini_dir), "appDataDir": app_data_dir });
        self.save_account(driver, name.as_deref(), None, config)
            .await
    }

    /// The model the chat ran on, else the account's usual one.
    fn selection(&self, instance: &str, history: &History, provider: Provider) -> Value {
        let driver = driver(provider);
        let account = (self.offered.iter())
            .find(|account| account.instance_id.as_str() == instance)
            .or_else(|| {
                self.offered
                    .iter()
                    .find(|account| account.driver.as_str() == driver)
            });
        let models = account.map_or(&[][..], |account| account.models.as_slice());
        let slug = history.model.clone().or_else(|| {
            let usual = models.iter().find(|model| model.is_default == Some(true));
            usual.or(models.first()).map(|model| model.slug.clone())
        });
        let slug = slug.unwrap_or_else(|| {
            // Before the program was ever asked.
            match provider {
                Provider::Claude => "claude-opus-5-6",
                Provider::Codex => "gpt-6.3-astra",
                Provider::Antigravity => "antigravity-default",
            }
            .to_owned()
        });
        let mut selection = json!({ "instanceId": instance, "model": slug });
        let options = history.reasoning.as_deref().and_then(|level| {
            let model = models.iter().find(|model| model.slug == slug)?;
            reasoning(model, level)
        });
        if let Some(options) = options {
            selection["options"] = options;
        }
        selection
    }
}

fn origin(provider: Provider, session_id: &str) -> Result<ImportOrigin, HostError> {
    Ok(ImportOrigin {
        driver: ProviderDriverKind::new(driver(provider)).map_err(failed)?,
        native_session_id: session_id.to_owned(),
    })
}

/// The folder the chat ran in, when it is not the project's own.
fn worktree<'a>(chat: &'a Chat, root: &str) -> Option<&'a Path> {
    if matches!(chat.continuation, Continuation::HistoryOnly { .. }) {
        return None;
    }
    let cwd = chat.cwd.as_deref()?;
    (folder_key(cwd) != folder_key(Path::new(root))).then_some(cwd)
}

impl Host for OrcaHost {
    async fn find(&self, item: Lookup<'_>) -> Result<Option<Known>, HostError> {
        let account = match item {
            Lookup::Project(path) => {
                // A folder that is gone is nobody's project.
                let folder = path.to_owned();
                if !blocking(move || folder.is_dir()).await {
                    return Ok(None);
                }
                let held = self.server.projects.held_at(&paths::text(path)).await;
                let held = held.map_err(failed)?;
                return Ok(held.map(|project| match project.deleted_at {
                    None => Known::Here(project.project_id.to_string()),
                    Some(_) => Known::Removed,
                }));
            }
            Lookup::Account(account) => account,
        };
        let settings = self.settings()?;
        let driver = driver(account.provider);
        let at = self.place_of(account);
        let held = at.and_then(|at| self.account_at(&settings, driver, &at));
        if let Some(id) = held {
            self.remember(&account.key, &id).await?;
            return Ok(Some(Known::Here(id)));
        }
        let ledger = self.ledger.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(ledger.accounts.get(&account.key).map(|id| {
            let is_saved = settings
                .provider_instances
                .keys()
                .any(|held| held.as_str() == id);
            if is_saved && account.access == Access::NeedsSignIn {
                Known::Here(id.clone())
            } else {
                Known::Removed
            }
        }))
    }

    async fn add_account(&self, account: &Account) -> Result<String, HostError> {
        let driver = driver(account.provider);
        let name = Some(account.label.as_str());
        let id = match (account.provider, account.access, &account.folder) {
            (Provider::Antigravity, Access::InPlace, _) => {
                let gemini = Path::new(&self.home()).join(".gemini");
                let config =
                    json!({ "geminiDir": paths::text(&gemini), "appDataDir": ANTIGRAVITY_DATA });
                self.save_account(driver, None, None, config).await?
            }
            (Provider::Antigravity, Access::NeedsSignIn, _) => {
                self.save_account(driver, name, None, json!({})).await?
            }
            (Provider::Claude, Access::NeedsSignIn, _) => {
                let parent = Some(("homePath", "~/.claude-accounts"));
                self.save_account(driver, name, parent, json!({})).await?
            }
            (Provider::Codex, Access::NeedsSignIn, _) => {
                let parent = Some(("shadowHomePath", "~/.codex-accounts"));
                let config = json!({ "setupMode": "existing" });
                self.save_account(driver, name, parent, config).await?
            }
            // The program's own default, whose plain id the user set up for another folder.
            (_, Access::InPlace, None) => self.save_account(driver, None, None, json!({})).await?,
            (provider, Access::InPlace, Some(folder)) => {
                let mut config = json!({ "homePath": paths::text(folder) });
                if provider == Provider::Codex {
                    config["setupMode"] = "existing".into();
                }
                self.save_account(driver, name, None, config).await?
            }
        };
        self.remember(&account.key, &id).await?;
        Ok(id)
    }

    async fn add_project(&self, project: &Project) -> Result<String, HostError> {
        let id = ids::uuid().map_err(failed)?;
        let project = vanish_projects::new_project(
            CommandId::new(format!("orca-import:{id}")).map_err(failed)?,
            ProjectId::new(id).map_err(failed)?,
            project.name.clone(),
            paths::text(&project.path),
        );
        let added = self.server.projects.create(project).await.map_err(failed)?;
        Ok(added.id.to_string())
    }

    async fn find_chat(
        &self,
        provider: Provider,
        session_id: &str,
    ) -> Result<Option<KnownChat>, HostError> {
        let origin = origin(provider, session_id)?;
        let known = self.server.records.store.read(move |conn| {
            let Some(chat) = reads::imported_chat(conn, &origin)? else {
                let removed = reads::session_was_deleted(conn, &origin)?;
                return Ok(removed.then_some(KnownChat::Removed));
            };
            Ok(Some(KnownChat::Here(Existing {
                fork: reads::import_fork_pending(conn, &chat.thread_id, &origin)?,
                project_id: chat.project_id.to_string(),
                updated_at: chat.updated_at.map(|at| at.to_string()),
                ran_here: chat.ran_here,
            })))
        });
        known.await.map_err(failed)
    }

    fn models(&self) -> &Models {
        &self.models
    }

    async fn add_chat(&self, chat: NewChat<'_>) -> Result<(), HostError> {
        let instance = self.account_for(&chat).await?;
        let project_id = ProjectId::new(chat.project_id).map_err(failed)?;
        let project = self
            .server
            .records
            .project(&project_id)
            .await
            .map_err(failed)?;
        let project = project.ok_or_else(|| failed("Its project is gone."))?;
        let settings = self.settings()?;
        let mode = project_settings(&settings, &project_id)
            .and_then(|own| own.default_runtime_mode)
            .unwrap_or(settings.default_runtime_mode);
        let imported = ImportedThread {
            origin: origin(chat.chat.provider, &chat.chat.session_id)?,
            fork: chat.fork,
            records: records(
                &chat,
                &instance,
                &self.selection(&instance, &chat.history, chat.chat.provider),
                &json!(mode),
                worktree(chat.chat, &project.workspace_root),
            )?,
        };
        let store = &self.server.records.store;
        let written = store.transact(move |tx| tx.import_thread(imported, now()));
        written.await.map(drop).map_err(failed)
    }
}
