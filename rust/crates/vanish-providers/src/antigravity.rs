//! One Antigravity account: a folder of Google's own `agy`, how it is doing, and what its sessions
//! say about models, modes and commands.
//!
//! A check only asks for the version. Who is signed in and which models there are is known once a
//! session has started, because `agy` tells nothing without one.

mod customizations;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use indexmap::IndexMap;
use serde_json::{Value, json};
use vanish_acp::{
    Agent, ApiKey, Error, Home, Incoming, Launch, Profile, SessionInfo, SessionOptions, SignIn,
};
use vanish_contracts::{
    AntigravityAuthMethod, AntigravitySettings, ModelCapabilities, ProviderOptionChoice,
    ProviderOptionDescriptor, RuntimeMode, SelectProviderOptionDescriptor,
    SelectProviderOptionDescriptorRole, ServerProvider, ServerProviderAuth,
    ServerProviderAuthStatus as Auth, ServerProviderModel, ServerProviderSetup,
    ServerProviderSkill, ServerProviderSlashCommand, ServerProviderSlashCommandInput,
    ServerProviderState as State, lit,
};

use crate::env::{self, Env};
use crate::instances::Instance;
use crate::models::{self, plain_model};
use crate::process::{self, RunError};
use crate::skills::antigravity::{ScanError, Sources};
use crate::snapshot::{self, Presentation};
use crate::version;

const VERSION_LIMIT: Duration = Duration::from_secs(20);
/// Starting `agy` for the first time unpacks a lot.
const MODELS_LIMIT: Duration = Duration::from_secs(90);
const MAX_FOLDERS: usize = 32;
const MAX_CHOICES: usize = 64;
/// The model a chat asks for when the user left the choice to the account.
const DEFAULT_MODEL: &str = "antigravity-default";
const WITHOUT_AUTO: [RuntimeMode; 3] = [
    RuntimeMode::ApprovalRequired,
    RuntimeMode::AutoAcceptEdits,
    RuntimeMode::FullAccess,
];
const REFRESH_FAILED: &str =
    "Could not refresh Antigravity models. The previous model list is unchanged.";

/// The account every server has.
const DEFAULT_ACCOUNT: &str = "antigravity";

/// Whose folder the account is.
#[derive(Debug, Clone)]
enum Place {
    Own(Profile),
    /// The user's own `agy`, used in place.
    Shared {
        gemini_dir: PathBuf,
        app_data_dir: String,
        /// Used because it was there and not because the settings say so. A sign-in here gives
        /// the account a folder of its own.
        found: bool,
    },
    Unusable(String),
}

/// One Antigravity account of the settings.
#[derive(Debug)]
pub struct AntigravityAccount {
    env: Env,
    binary: String,
    method: AntigravityAuthMethod,
    id: String,
    place: Mutex<Place>,
    home: PathBuf,
    folder: PathBuf,
    profiles: PathBuf,
    can_install: bool,
    /// Whether the models were asked for without the user, which happens once.
    asked_for_models: AtomicBool,
    known: Mutex<Known>,
}

#[derive(Debug, Default)]
struct Known {
    installed: bool,
    version: Option<String>,
    /// Why the last check failed.
    error: Option<String>,
    checked_at: Option<String>,
    /// None until a session or a sign-out said so.
    signed_in: Option<bool>,
    models: Vec<(String, String)>,
    default_model: Option<String>,
    /// The thinking levels of each model a session was on; None for a model without any.
    thinking: HashMap<String, Option<SelectProviderOptionDescriptor>>,
    hears: bool,
    modes: Option<Vec<RuntimeMode>>,
    commands: Vec<ServerProviderSlashCommand>,
    folders: IndexMap<PathBuf, Vec<ServerProviderSlashCommand>>,
}

/// Why the models could not be read again. The text is for the user.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct RefreshError {
    pub message: String,
    #[source]
    source: Option<Error>,
}

/// How the settings say to sign in, or what is missing in them.
fn sign_in(settings: &AntigravitySettings) -> Result<SignIn, String> {
    let key = ApiKey::new(settings.api_key.trim()).ok();
    let (project, location) = (settings.gcp_project.trim(), settings.gcp_location.trim());
    let has_project = !project.is_empty() && !location.is_empty();
    match settings.auth_method {
        AntigravityAuthMethod::OauthPersonal => Ok(SignIn::Google),
        AntigravityAuthMethod::OauthBusiness => Err(
            "Vanish cannot sign in with Gemini Enterprise yet. Choose another way to sign in in the Antigravity provider settings.".to_owned(),
        ),
        AntigravityAuthMethod::GeminiApiKey => key
            .map(SignIn::GeminiApiKey)
            .ok_or_else(|| "Enter a Gemini API key in the Antigravity provider settings.".to_owned()),
        AntigravityAuthMethod::AgentPlatform if has_project => Ok(SignIn::AgentPlatformProject {
            project: project.to_owned(),
            location: location.to_owned(),
            api_key: key,
        }),
        AntigravityAuthMethod::AgentPlatform => key.map(SignIn::AgentPlatformKey).ok_or_else(|| {
            "Agent Platform needs an API key, or a GCP project and location, in the Antigravity provider settings.".to_owned()
        }),
    }
}

fn label(method: AntigravityAuthMethod) -> &'static str {
    match method {
        AntigravityAuthMethod::OauthPersonal => "Google account",
        AntigravityAuthMethod::OauthBusiness => "Gemini Enterprise",
        AntigravityAuthMethod::GeminiApiKey => "Gemini API key",
        AntigravityAuthMethod::AgentPlatform => "Agent Platform",
    }
}

/// Text of the program, cut to what the app shows.
fn bounded(text: &Value, limit: usize) -> Option<String> {
    let text: String = text.as_str()?.trim().chars().take(limit).collect();
    (!text.is_empty()).then_some(text)
}

/// The thinking levels a session offers for the model it is on.
fn thinking(info: &SessionInfo) -> Option<SelectProviderOptionDescriptor> {
    let option = info
        .config_options
        .as_array()?
        .iter()
        .find(|option| option["category"] == "thought_level" && option["type"] == "select")?;
    let usable = |id: &str| !id.is_empty() && id == id.trim() && id.chars().count() <= 256;
    let id = option["id"].as_str().filter(|id| usable(id))?;
    let current = option["currentValue"].as_str();
    let listed =
        option["options"]
            .as_array()?
            .iter()
            .flat_map(|entry| match entry["options"].as_array() {
                Some(group) => group.iter().collect(),
                None => vec![entry],
            });
    let mut options: Vec<ProviderOptionChoice> = Vec::new();
    for entry in listed {
        let Some(value) = entry["value"].as_str().filter(|value| usable(value)) else {
            continue;
        };
        if options.iter().any(|known| known.id == value)
            || (options.len() >= MAX_CHOICES && current != Some(value))
        {
            continue;
        }
        options.push(ProviderOptionChoice {
            id: value.to_owned(),
            label: bounded(&entry["name"], 256).unwrap_or_else(|| value.to_owned()),
            description: bounded(&entry["description"], 1024),
            is_default: None,
        });
    }
    if options.is_empty() {
        return None;
    }
    Some(SelectProviderOptionDescriptor {
        id: id.to_owned(),
        label: bounded(&option["name"], 256).unwrap_or_else(|| id.to_owned()),
        description: bounded(&option["description"], 1024),
        r#type: lit::Select,
        current_value: current
            .filter(|value| options.iter().any(|known| known.id == *value))
            .map(str::to_owned),
        options,
        prompt_injected_values: None,
        role: Some(SelectProviderOptionDescriptorRole::Reasoning),
    })
}

fn commands(list: &Value) -> Vec<ServerProviderSlashCommand> {
    let mut commands: Vec<ServerProviderSlashCommand> = Vec::new();
    for command in list.as_array().into_iter().flatten() {
        let Some(name) = command["name"]
            .as_str()
            .filter(|name| !name.trim().is_empty())
        else {
            continue;
        };
        if commands.iter().any(|known| known.name == name) {
            continue;
        }
        let text = |value: &Value| {
            value
                .as_str()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        commands.push(ServerProviderSlashCommand {
            name: name.to_owned(),
            description: text(&command["description"]),
            input: text(&command["input"]["hint"])
                .map(|hint| ServerProviderSlashCommandInput { hint }),
        });
    }
    commands
}

/// `agy` leaves most of the skills it brings inactive and lists the others as commands.
fn offered(
    mut skills: Vec<ServerProviderSkill>,
    commands: &[ServerProviderSlashCommand],
) -> Vec<ServerProviderSkill> {
    skills.retain(|skill| {
        skill.scope.as_deref() != Some("system")
            || commands.iter().any(|command| command.name == skill.name)
    });
    skills
}

/// Auto is `agy`'s own mode; without it such a chat would ask for everything.
fn runtime_modes(info: &SessionInfo) -> Vec<RuntimeMode> {
    let auto = info.modes["availableModes"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|mode| mode["id"] == "auto");
    if auto {
        RuntimeMode::ALL.to_vec()
    } else {
        WITHOUT_AUTO.to_vec()
    }
}

impl Known {
    /// Takes over what a session offers. Only a new session is on the account's own choices;
    /// another one is on those of its chat.
    fn learn(&mut self, info: &SessionInfo, own_choices: bool) {
        let models = info.models();
        if !models.is_empty() {
            self.models = models
                .into_iter()
                .map(|model| (model.id, model.name))
                .collect();
        }
        let Some(current) = info.current_model().filter(|model| !model.is_empty()) else {
            return;
        };
        let mut levels = thinking(info);
        if !own_choices && let Some(levels) = &mut levels {
            // A level this chat chose is not the model's default.
            levels.current_value = self
                .thinking
                .get(current)
                .and_then(|known| known.as_ref()?.current_value.clone())
                .filter(|value| levels.options.iter().any(|option| option.id == *value));
        }
        self.thinking.insert(current.to_owned(), levels);
    }

    fn models(&self) -> Vec<ServerProviderModel> {
        let mut names: Vec<&str> = Vec::new();
        self.models
            .iter()
            .map(|(id, name)| {
                // Two models can have one name.
                let shown = if names.contains(&name.as_str()) {
                    format!("{name} ({id})")
                } else {
                    name.clone()
                };
                names.push(name);
                let is_default = self.default_model.as_ref() == Some(id);
                let levels = self.thinking.get(id).cloned().flatten();
                ServerProviderModel {
                    supports_audio_input: self.hears.then_some(true),
                    is_default: is_default.then_some(true),
                    aliases: is_default.then(|| vec![DEFAULT_MODEL.to_owned()]),
                    capabilities: Some(ModelCapabilities {
                        option_descriptors: Some(
                            levels
                                .into_iter()
                                .map(ProviderOptionDescriptor::Select)
                                .collect(),
                        ),
                    }),
                    ..plain_model(id, &shown)
                }
            })
            .collect()
    }
}

fn no_folder(error: impl std::fmt::Display) -> String {
    tracing::warn!(%error, "could not set up an Antigravity folder");
    "Could not set up the folder of this Antigravity account.".to_owned()
}

fn replace(from: &Path, to: &Path) -> std::io::Result<()> {
    if to.exists() {
        std::fs::remove_dir_all(to)?;
    }
    std::fs::rename(from, to)
}

fn own_folder(profiles: &Path, id: &str, sign_in: SignIn) -> Result<Profile, String> {
    Profile::create(profiles, id, sign_in).map_err(no_folder)
}

/// Where running sessions have the folders that make them ask first: see [`Launch::gates`].
/// Beside the accounts, because every folder in there is one.
fn gates(profiles: &Path) -> PathBuf {
    profiles.with_file_name("antigravity-asks-first")
}

/// Removes what sessions of an earlier server left behind when it was killed.
pub(crate) fn tidy(profiles: &Path) {
    match std::fs::remove_dir_all(gates(profiles)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            tracing::warn!(%error, "could not remove the folders of earlier Antigravity sessions");
        }
        _ => {}
    }
}

impl AntigravityAccount {
    /// `profiles` is where the folders of the accounts are.
    pub(crate) fn new(
        instance: &Instance,
        settings: &AntigravitySettings,
        base: &Env,
        profiles: &Path,
        folder: &Path,
    ) -> Self {
        let variables = instance.config.environment.as_deref().unwrap_or_default();
        let mut env = env::for_instance(base, variables);
        env::add_vendor_folders(&mut env);
        // Else any start may first replace the program, which takes longer than a check waits.
        env::set(
            &mut env,
            "AGY_CLI_DISABLE_AUTO_UPDATE",
            Some("true".to_owned()),
        );
        let home = env::home(base);
        let id = instance.id.as_str();
        let place = match instance.shared_antigravity(&home) {
            Some((gemini_dir, app_data_dir)) => Place::Shared {
                gemini_dir,
                app_data_dir,
                found: false,
            },
            None if !instance.enabled => {
                Place::Unusable("Antigravity is disabled in Vanish settings.".to_owned())
            }
            None if id == DEFAULT_ACCOUNT
                && settings.auth_method == AntigravityAuthMethod::OauthPersonal
                && home.join(".gemini").join(Home::USER_DATA_DIR).is_dir()
                && !Profile::is_used(profiles, id) =>
            {
                Place::Shared {
                    gemini_dir: home.join(".gemini"),
                    app_data_dir: Home::USER_DATA_DIR.to_owned(),
                    found: true,
                }
            }
            None => sign_in(settings)
                .and_then(|sign_in| own_folder(profiles, id, sign_in))
                .map_or_else(Place::Unusable, Place::Own),
        };
        let binary = settings.binary_path.trim();
        Self {
            id: id.to_owned(),
            can_install: matches!(binary, "" | "agy"),
            asked_for_models: AtomicBool::new(false),
            binary: match binary {
                "" => "agy".to_owned(),
                binary => env::expand_home(binary, &home)
                    .to_string_lossy()
                    .into_owned(),
            },
            method: settings.auth_method,
            folder: folder.to_owned(),
            profiles: profiles.to_owned(),
            known: Mutex::default(),
            env,
            place: Mutex::new(place),
            home,
        }
    }

    fn place(&self) -> Place {
        self.place
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn lock(&self) -> MutexGuard<'_, Known> {
        // A panic in between leaves at worst an old value.
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Uses what an earlier server knew about the account, until a check or a session says more.
    pub(crate) fn remember(&self, last: &ServerProvider) {
        if last.auth.r#type.as_deref() != Some(self.method.as_str()) {
            return;
        }
        let mut known = self.lock();
        known.version.clone_from(&last.version);
        known.commands.clone_from(&last.slash_commands);
        known.modes.clone_from(&last.supported_runtime_modes);
    }

    /// The `agy` to start, looked up now: an update may have moved it.
    #[must_use]
    pub fn executable(&self) -> PathBuf {
        process::find(&self.binary, &self.env)
    }

    pub(crate) fn program_name(&self) -> &str {
        &self.binary
    }

    pub(crate) fn environment(&self) -> &Env {
        &self.env
    }

    pub(crate) fn can_authenticate(&self) -> bool {
        matches!(
            self.place(),
            Place::Own(_) | Place::Shared { found: true, .. }
        )
    }

    /// Whether the account runs on the sign-in of the user's own `agy`, which is not for this app
    /// to end.
    pub(crate) fn is_shared(&self) -> bool {
        matches!(self.place(), Place::Shared { .. })
    }

    /// The folder with the `config` of this account. `None` when the account cannot be started.
    #[must_use]
    pub fn gemini_folder(&self) -> Option<PathBuf> {
        match self.place() {
            Place::Own(profile) => Some(profile.directory().to_owned()),
            Place::Shared { gemini_dir, .. } => Some(gemini_dir),
            Place::Unusable(_) => None,
        }
    }

    /// Where the account's own MCP servers are: the file `agy` documents, and the one of its older
    /// releases. `None` when the account cannot be started.
    #[must_use]
    pub fn mcp_config_files(&self) -> Option<Vec<PathBuf>> {
        let folder = self.gemini_folder()?;
        let of = |place: &str| folder.join(place).join("mcp_config.json");
        Some(vec![of("config"), of("antigravity")])
    }

    /// The folder with the chats of this account. `None` when the account cannot be started.
    #[must_use]
    pub fn data_folder(&self) -> Option<PathBuf> {
        match self.place() {
            Place::Own(profile) => Some(profile.directory().join("antigravity-acp")),
            Place::Shared {
                gemini_dir,
                app_data_dir,
                ..
            } => Some(gemini_dir.join(app_data_dir)),
            Place::Unusable(_) => None,
        }
    }

    /// How to start `agy acp` for this account.
    ///
    /// # Errors
    ///
    /// What the user has to change in the settings first.
    pub fn launch(&self) -> Result<Launch, String> {
        match &self.place() {
            Place::Own(profile) => {
                let folder = profile.directory();
                if let Err(error) = customizations::name_users_files(&self.home, folder) {
                    tracing::warn!(%error, "an Antigravity account lacks the user's rules or skills");
                }
                Ok(self.launch_in(Home::Profile(profile)))
            }
            Place::Shared {
                gemini_dir,
                app_data_dir,
                ..
            } => Ok(self.launch_in(Home::Shared {
                gemini_dir,
                app_data_dir,
            })),
            Place::Unusable(reason) => Err(reason.clone()),
        }
    }

    fn launch_in(&self, home: Home<'_>) -> Launch {
        let env = self
            .env
            .iter()
            .map(|(name, value)| (name.into(), value.into()));
        Launch {
            gates: Some(gates(&self.profiles)),
            ..vanish_acp::launch(self.executable(), env, home)
        }
    }

    /// How to start `agy`'s sign-in. An account that uses the user's own `agy` signs in to a new
    /// folder and changes to it in [`Self::signed_in_here`], so that an attempt that fails changes
    /// nothing and the user's own sign-in is never replaced.
    pub(crate) fn sign_in_launch(&self) -> Result<Launch, String> {
        if !self.is_shared() {
            return self.launch();
        }
        let attempt = self.attempt();
        if let Err(error) = std::fs::remove_dir_all(&attempt)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(%error, "an earlier sign-in left its folder");
        }
        let profile = own_folder(&attempt, &self.id, SignIn::Google)?;
        Ok(self.launch_in(Home::Profile(&profile)))
    }

    /// The sign-in of [`Self::sign_in_launch`] worked.
    pub(crate) async fn signed_in_here(&self) -> Result<(), String> {
        let from = match self.place() {
            Place::Own(profile) => return profile.mark_used().map_err(no_folder),
            Place::Shared { .. } => own_folder(&self.attempt(), &self.id, SignIn::Google)?,
            Place::Unusable(reason) => return Err(reason),
        };
        from.mark_used().map_err(no_folder)?;
        // The present one, if any, was never signed in to: see `Place::Shared`.
        let to = own_folder(&self.profiles, &self.id, SignIn::Google)?;
        let mut tries = 0;
        while let Err(error) = replace(from.directory(), to.directory()) {
            tries += 1;
            if tries == 10 {
                return Err(no_folder(error));
            }
            // On Windows a virus scanner may still read what `agy` just wrote.
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        // Empty by now.
        let _ = std::fs::remove_dir(self.attempt());
        *self.place.lock().unwrap_or_else(PoisonError::into_inner) = Place::Own(to);
        self.signed_out();
        Ok(())
    }

    /// Where a sign-in goes on that may not succeed. No account has this folder's name.
    fn attempt(&self) -> PathBuf {
        self.profiles.join("new")
    }

    /// Whether to ask for the models now, because no sign-in here did it. True once.
    pub(crate) fn wants_models(&self) -> bool {
        self.is_shared() && !self.asked_for_models.swap(true, Ordering::Relaxed)
    }

    /// The model a new session is on, once one has started.
    #[must_use]
    pub fn default_model(&self) -> Option<String> {
        self.lock().default_model.clone()
    }

    #[must_use]
    pub fn continuation_key(&self) -> String {
        // Accounts of one folder continue each other's chats.
        match self.place() {
            Place::Shared {
                gemini_dir,
                app_data_dir,
                ..
            } => format!(
                "antigravity:home:{}",
                gemini_dir.join(app_data_dir).display()
            ),
            _ => format!("antigravity:instance:{}", self.id),
        }
    }

    /// Whether the account signs in with a Google account and not with a key.
    pub(crate) fn uses_google(&self) -> bool {
        self.method == AntigravityAuthMethod::OauthPersonal
    }

    fn sign_in_message(&self) -> String {
        match (self.place(), self.uses_google()) {
            (Place::Shared { found: false, .. }, _) => {
                "Sign in to Antigravity in your terminal with `agy`, then try again.".to_owned()
            }
            (_, true) => "Sign in with Google to use Antigravity.".to_owned(),
            (_, false) => {
                format!(
                    "Connect with {} to use Antigravity and load models.",
                    label(self.method)
                )
            }
        }
    }

    fn auth(&self, status: Auth) -> ServerProviderAuth {
        ServerProviderAuth {
            r#type: Some(self.method.as_str().to_owned()),
            ..snapshot::auth(status)
        }
    }

    fn blank(&self, mut provider: ServerProvider) -> ServerProvider {
        Presentation {
            interaction_mode_toggle: Some(false),
            conversation_rollback: Some(true),
            runtime_modes: Some(
                self.lock()
                    .modes
                    .clone()
                    .unwrap_or_else(|| WITHOUT_AUTO.to_vec()),
            ),
            ..Presentation::default()
        }
        .apply(&mut provider);
        provider.setup = Some(ServerProviderSetup {
            can_authenticate: self.can_authenticate(),
            can_install: self.can_install,
        });
        provider.supports_text_generation = Some(false);
        provider.auth = self.auth(Auth::Unknown);
        let known = self.lock();
        provider.version.clone_from(&known.version);
        provider.slash_commands.clone_from(&known.commands);
        provider
    }

    /// What is shown before the first check.
    pub(crate) fn pending(&self, provider: ServerProvider) -> ServerProvider {
        ServerProvider {
            message: Some("Checking Antigravity availability.".to_owned()),
            ..self.blank(provider)
        }
    }

    pub(crate) fn disabled(&self, provider: ServerProvider) -> ServerProvider {
        ServerProvider {
            enabled: false,
            status: State::Disabled,
            message: Some("Antigravity is disabled in Vanish settings.".to_owned()),
            ..self.blank(provider)
        }
    }

    async fn look(&self) -> (bool, Option<String>, Option<String>) {
        if let Place::Unusable(reason) = self.place() {
            return (true, None, Some(reason));
        }
        let env = env::for_probe(&self.env);
        let program = process::find(&self.binary, &env);
        let command = process::command(&program, &["--version"], &env, &self.folder);
        let limit = process::limit("ANTIGRAVITY", VERSION_LIMIT, &self.env);
        let output = match process::run(command, limit).await {
            Ok(output) => output,
            Err(error) => {
                tracing::warn!(%error, "agy --version failed");
                let missing = matches!(error, RunError::NotFound);
                let message = match error {
                    RunError::NotFound => {
                        "Antigravity is not installed or its executable could not be found."
                            .to_owned()
                    }
                    RunError::Timeout => format!(
                        "Antigravity did not respond to its local health check within {} seconds.",
                        limit.as_secs()
                    ),
                    _ => "Antigravity could not complete its local health check.".to_owned(),
                };
                return (!missing, None, Some(message));
            }
        };
        let version = version::first_in(&format!("{}\n{}", output.stdout, output.stderr));
        let Some(version) = version.filter(|_| output.code == Some(0)) else {
            return (
                true,
                None,
                Some("Antigravity could not complete its local health check.".to_owned()),
            );
        };
        let old = vanish_acp::parse_version(&version)
            .is_some_and(|version| version < vanish_acp::MINIMUM_VERSION);
        let error = old.then(|| {
            let [major, minor, patch] = vanish_acp::MINIMUM_VERSION;
            format!(
                "Antigravity {version} is too old for Vanish. Update the Antigravity executable at {} to {major}.{minor}.{patch} or newer, then retry.",
                program.display()
            )
        });
        (true, Some(version), error)
    }

    /// Looks whether the program is there and new enough.
    pub(crate) async fn check(&self, provider: ServerProvider) -> ServerProvider {
        let (installed, version, error) = self.look().await;
        {
            let mut known = self.lock();
            known.installed = installed;
            known.version = version.or_else(|| known.version.take().filter(|_| installed));
            known.error = error;
            known.checked_at = Some(provider.checked_at.clone());
            if !installed {
                known.models.clear();
                known.commands.clear();
                known.folders.clear();
            }
        }
        self.describe(provider)
    }

    /// The account as it is known now, without asking the program.
    pub(crate) fn describe(&self, provider: ServerProvider) -> ServerProvider {
        let mut provider = self.blank(provider);
        let known = self.lock();
        provider.installed = known.installed;
        if let Some(checked_at) = &known.checked_at {
            provider.checked_at.clone_from(checked_at);
        }
        let mut models = known.models();
        if let Some(catalog) = models::catalog("antigravity") {
            let listed: Vec<String> = models.iter().map(|model| model.slug.clone()).collect();
            // Older releases listed each thinking level as its own model.
            catalog.apply(&mut models, |slug| {
                let families = listed.iter().filter(|known| {
                    slug.strip_prefix(known.as_str())
                        .is_some_and(|rest| rest.starts_with('-'))
                });
                match families.map(String::len).max() {
                    Some(family) if !listed.iter().any(|known| known == slug) => &slug[..family],
                    _ => slug,
                }
            });
        }
        provider.models = models;
        (provider.status, provider.auth, provider.message) = match known.signed_in {
            Some(true) => (
                State::Ready,
                ServerProviderAuth {
                    label: Some(label(self.method).to_owned()),
                    ..self.auth(Auth::Authenticated)
                },
                None,
            ),
            Some(false) => (
                State::Warning,
                self.auth(Auth::Unauthenticated),
                Some(self.sign_in_message()),
            ),
            None => (
                State::Warning,
                self.auth(Auth::Unknown),
                Some(if self.uses_google() {
                    "Antigravity is installed. Google account access is not checked yet.".to_owned()
                } else {
                    format!(
                        "Antigravity is installed. Connect with {} to load models.",
                        label(self.method)
                    )
                }),
            ),
        };
        if let Some(error) = &known.error {
            provider.status = State::Error;
            provider.message = Some(error.clone());
        }
        provider
    }

    /// A session started, so the account is signed in.
    pub(crate) fn session_started(&self, cwd: Option<&Path>, info: &SessionInfo, resumed: bool) {
        let mut known = self.lock();
        known.installed = true;
        known.error = None;
        known.signed_in = Some(true);
        known.checked_at = Some(snapshot::now());
        if let Some(version) = info.agent["agentInfo"]["version"].as_str() {
            known.version = Some(version.trim_start_matches("agy_acp_server_").to_owned());
        }
        known.hears = info.agent["agentCapabilities"]["promptCapabilities"]["audio"] == true;
        known.modes = Some(runtime_modes(info));
        if !resumed && let Some(model) = info.current_model().filter(|model| !model.is_empty()) {
            known.default_model = Some(model.to_owned());
        }
        known.learn(info, !resumed);
        drop(known);
        self.commands_listed(cwd, info);
    }

    fn commands_listed(&self, cwd: Option<&Path>, info: &SessionInfo) -> bool {
        if !info.commands.is_array() {
            return false;
        }
        let commands = commands(&info.commands);
        let mut known = self.lock();
        let same = known.commands == commands
            && cwd.is_none_or(|cwd| known.folders.get(cwd) == Some(&commands));
        if let Some(cwd) = cwd {
            known.folders.shift_remove(cwd);
            known.folders.insert(cwd.to_owned(), commands.clone());
            if known.folders.len() > MAX_FOLDERS {
                known.folders.shift_remove_index(0);
            }
        }
        known.commands = commands;
        !same
    }

    /// A running session reported other options or commands. Returns whether that is news.
    pub(crate) fn session_changed(&self, cwd: &Path, info: &SessionInfo) -> bool {
        let options = {
            let mut known = self.lock();
            if known.signed_in != Some(true) {
                return false;
            }
            let before = known.models();
            known.learn(info, false);
            before != known.models()
        };
        self.commands_listed(Some(cwd), info) || options
    }

    /// The program refused a session because nobody is signed in, or the user signed out.
    pub(crate) fn signed_out(&self) {
        let mut known = self.lock();
        *known = Known {
            installed: known.installed,
            version: known.version.take(),
            checked_at: Some(snapshot::now()),
            signed_in: Some(false),
            ..Known::default()
        };
    }

    /// Opens a session to read the models and the thinking levels of each.
    pub(crate) async fn refresh_models(&self) -> Result<(), RefreshError> {
        let failed = |message: String, source| RefreshError { message, source };
        let launch = self.launch().map_err(|reason| failed(reason, None))?;
        let folder = tempfile::Builder::new()
            .prefix("vanish-antigravity-")
            .tempdir()
            .map_err(|error| {
                failed(
                    "Could not create an Antigravity setup workspace.".to_owned(),
                    Some(error.into()),
                )
            })?;
        let limit = process::limit("ANTIGRAVITY", MODELS_LIMIT, &self.env);
        match tokio::time::timeout(limit, self.read_models(launch, folder.path())).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error @ Error::AuthRequired(_))) => {
                self.signed_out();
                let message =
                    "Sign in to Antigravity in provider settings before refreshing models.";
                Err(failed(message.to_owned(), Some(error)))
            }
            Ok(Err(error)) => Err(failed(REFRESH_FAILED.to_owned(), Some(error))),
            Err(_) => {
                let message =
                    "Antigravity model refresh timed out. Try again or check Google sign-in.";
                Err(failed(message.to_owned(), None))
            }
        }
    }

    async fn read_models(&self, launch: Launch, folder: &Path) -> Result<(), Error> {
        let (mut agent, mut info) = Agent::start(&SessionOptions::new(launch, folder)).await?;
        self.session_started(None, &info, false);
        let current = info.current_model().map(str::to_owned);
        let option = info
            .option("model")
            .and_then(|option| option["id"].as_str())
            .map(str::to_owned);
        if let (Some(current), Some(option)) = (current, option) {
            // The levels of a model are reported only while the session is on it.
            let others = info
                .models()
                .into_iter()
                .map(|model| model.id)
                .filter(|id| *id != current);
            for model in others {
                let params =
                    json!({"sessionId": info.session_id, "configId": option, "value": model});
                let id = agent.request("session/set_config_option", params)?;
                if answered(&mut agent, &mut info, id).await?
                    && info.current_model() == Some(&model)
                {
                    self.lock().learn(&info, true);
                }
            }
        }
        self.commands_listed(None, &info);
        agent.stop().await;
        Ok(())
    }

    /// The skills and commands of a folder, as far as sessions listed any.
    pub(crate) async fn scan(
        &self,
        cwd: &Path,
    ) -> Result<(Vec<ServerProviderSkill>, Vec<ServerProviderSlashCommand>), ScanError> {
        let sources = Sources {
            profile: self.gemini_folder().unwrap_or_default(),
            home: self.home.clone(),
            expands_home: true,
        };
        let folder = cwd.to_owned();
        let skills = tokio::task::spawn_blocking(move || sources.skills(&folder))
            .await
            .unwrap_or_else(|error| {
                Err(ScanError::Unreadable {
                    path: cwd.to_owned(),
                    source: error.into(),
                })
            })?;
        let known = self.lock();
        let commands = known.folders.get(cwd).unwrap_or(&known.commands).clone();
        Ok((offered(skills, &commands), commands))
    }
}

/// Reads until the answer to a request, taking over what the session reports on the way.
/// `false` when the agent refused.
async fn answered(agent: &mut Agent, info: &mut SessionInfo, request: i64) -> Result<bool, Error> {
    loop {
        match agent.receive().await {
            Incoming::Response { id, result } if id == request => {
                let Ok(result) = result else { return Ok(false) };
                if result["configOptions"].is_array() {
                    info.config_options = result["configOptions"].clone();
                }
                return Ok(true);
            }
            Incoming::Response { .. } => {}
            Incoming::Notification { params, .. } => info.apply(&params["update"]),
            Incoming::Request { id, .. } => agent.respond_error(&id, -32601, "Method not found")?,
            Incoming::Closed(reason) => {
                return Err(Error::Transport(
                    reason.unwrap_or_else(|| "Antigravity stopped.".to_owned()),
                ));
            }
        }
    }
}
