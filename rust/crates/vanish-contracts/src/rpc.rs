//! What a call to an RPC method is, and which scopes it needs.

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::*;

/// Whether a method answers once or streams values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RpcKind {
    Unary,
    /// The output type is the type of one streamed value.
    Stream,
}

/// The types of one RPC method.
pub trait Rpc {
    const METHOD: Method;
    type Input: DeserializeOwned + Serialize;
    type Output: DeserializeOwned + Serialize;
    type Error: DeserializeOwned + Serialize + std::error::Error;
}

/// Every scope a call needs, in the order to report a missing one.
///
/// The server must also require `providers:manage` for a message that is a provider
/// sign-out prompt, which only its command policy can tell.
///
/// # Errors
/// Returns the decode error when the payload of a method whose scopes depend on it
/// is not that method's input.
pub fn required_scopes(
    method: Method,
    payload: &Value,
) -> Result<Vec<AuthEnvironmentScope>, serde_json::Error> {
    use AuthEnvironmentScope as Scope;

    fn input<R: Rpc>(payload: &Value) -> Result<R::Input, serde_json::Error> {
        serde::Deserialize::deserialize(payload)
    }

    let base = method.scope();
    Ok(match method {
        Method::ServerRetryResourceTelemetry => {
            vec![Scope::EnvironmentMaintain, Scope::DiagnosticsRead]
        }
        Method::AssetsCreateUrl => {
            let input = input::<methods::AssetsCreateUrl>(payload)?;
            let reads_files = match &input.resource {
                AssetResource::WorkspaceFile(_)
                | AssetResource::MediaFile(_)
                | AssetResource::DraftWorkspaceFile(_) => true,
                AssetResource::NativeAppIcon(icon) => {
                    matches!(icon.app, NativeAppIconReference::AppPath(_))
                }
                _ => false,
            };
            vec![if reads_files {
                Scope::FilesystemRead
            } else {
                Scope::OrchestrationRead
            }]
        }
        Method::ServerUpdateSettings => {
            let input = input::<methods::ServerUpdateSettings>(payload)?;
            let patch = serde_json::to_value(&input.patch)?;
            let scopes = settings_patch_scopes(&patch);
            if input.provider_instance_mutation.is_none() {
                scopes
            } else if patch.as_object().is_none_or(serde_json::Map::is_empty) {
                vec![Scope::ProvidersManage]
            } else {
                with(scopes, Scope::ProvidersManage)
            }
        }
        // These send the credential they are given to a URL the caller names.
        Method::DeviceSimlockIdentity
        | Method::DeviceEasAccount
        | Method::ServerListTextGeneratorModels
            if contains_secret_reference(payload) =>
        {
            vec![Scope::SettingsWrite, Scope::ProvidersManage]
        }
        // A reference has the server read a secret the caller names.
        Method::SecretsAnswerRequest => {
            let input = input::<methods::SecretsAnswerRequest>(payload)?;
            if matches!(input.answer, SecretRequestAnswerInputAnswer::Reference(_)) {
                vec![Scope::OrchestrationOperate, Scope::ProvidersManage]
            } else {
                vec![base]
            }
        }
        Method::SecretsStorePasted => {
            match input::<methods::SecretsStorePasted>(payload)? {
                SecretStorePastedInput::Reference(_) => {
                    vec![Scope::OrchestrationOperate, Scope::ProvidersManage]
                }
                SecretStorePastedInput::Value(_) => vec![base],
            }
        }
        Method::ProjectsMutate => {
            let mutation = serde_json::to_value(input::<methods::ProjectsMutate>(payload)?)?;
            let saves_scripts = mutation["type"] != "project.delete" && mutation.get("scripts").is_some();
            if saves_scripts {
                // Saving a script is choosing a command for the host to run.
                vec![Scope::OrchestrationOperate, Scope::SettingsWrite]
            } else {
                vec![Scope::OrchestrationOperate]
            }
        }
        Method::GitPreparePullRequestThread => {
            let input = input::<methods::GitPreparePullRequestThread>(payload)?;
            if input.mode == ThreadEnvMode::Worktree && input.thread_id.is_some() {
                vec![Scope::SourceControlWrite, Scope::OrchestrationOperate]
            } else {
                vec![base]
            }
        }
        Method::GitRunStackedAction => {
            let input = input::<methods::GitRunStackedAction>(payload)?;
            let opens_pull_request = matches!(
                input.action,
                GitStackedAction::CreatePr | GitStackedAction::CommitPushPr
            );
            if opens_pull_request && input.thread_id.is_some() {
                vec![Scope::SourceControlWrite, Scope::OrchestrationRead]
            } else {
                vec![base]
            }
        }
        // Handing out access takes holding it.
        Method::PeerLinksPairLink => {
            let input = input::<methods::PeerLinksPairLink>(payload)?;
            let held: &[Scope] = match input.access {
                AuthMcpClientAccess::ReadOnly => &[Scope::OrchestrationRead],
                AuthMcpClientAccess::FullAccess => &[
                    Scope::OrchestrationRead,
                    Scope::OrchestrationOperate,
                    Scope::SettingsWrite,
                    Scope::SourceControlWrite,
                ],
                _ => &[Scope::OrchestrationRead, Scope::OrchestrationOperate],
            };
            std::iter::once(Scope::AccessWrite)
                .chain(held.iter().copied())
                .collect()
        }
        Method::ServerCheckSecretSource => vec![Scope::SettingsWrite, Scope::ProvidersManage],
        // Retrying can install or restart tools although listing only reads.
        Method::DeviceList => {
            let input = input::<methods::DeviceList>(payload)?;
            if input.retry_host_id.is_some() || input.update_tool.is_some() {
                vec![base, Scope::OrchestrationOperate]
            } else {
                vec![base]
            }
        }
        _ => vec![base],
    })
}

fn with(mut scopes: Vec<AuthEnvironmentScope>, scope: AuthEnvironmentScope) -> Vec<AuthEnvironmentScope> {
    if !scopes.contains(&scope) {
        scopes.push(scope);
    }
    scopes
}

/// Whether a secret reference appears anywhere in `value`.
#[must_use]
pub fn contains_secret_reference(value: &Value) -> bool {
    match value {
        Value::Object(object) => {
            serde::Deserialize::deserialize(value).is_ok_and(|_: SecretReference| true)
                || object.values().any(contains_secret_reference)
        }
        Value::Array(items) => items.iter().any(contains_secret_reference),
        _ => false,
    }
}

fn entries<'a>(value: Option<&'a Value>) -> impl Iterator<Item = &'a Value> {
    value
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(serde_json::Map::values)
}

/// The scopes to save a settings patch, given in its wire form.
fn settings_patch_scopes(patch: &Value) -> Vec<AuthEnvironmentScope> {
    let mut providers = patch.get("removeProjectMcpServer").is_some();
    let mut settings = false;
    let mut access = false;
    for key in patch.as_object().into_iter().flat_map(serde_json::Map::keys) {
        match key.as_str() {
            "enablePreviewTunnel" => access = true,
            "providers" | "providerInstances" | "usageLimitSources" | "textGenerators"
            | "secretProviders" | "autoUpdateProviders"
            // A server is a command run for every agent, like a provider binary.
            | "mcpServers" => providers = true,
            _ => settings = true,
        }
    }
    // Choosing where a referenced secret goes is provider authority.
    providers |= contains_secret_reference(patch);
    // Removing a secret provider also clears the settings that read from it.
    settings |= entries(patch.get("secretProviders")).any(Value::is_null);
    // A project's own server is a command too; switching an inherited one is a setting.
    providers |= entries(patch.get("projectSettingsOverrides"))
        .any(|entry| entries(entry.get("mcpServers")).any(|server| server.get("transport").is_some()));
    let carries_scripts = patch.get("defaultProjectScripts").is_some()
        || entries(patch.get("projectScriptOverrides")).any(|scripts| !scripts.is_null())
        || entries(patch.get("projectSettingsOverrides"))
            .any(|entry| entry.get("defaultProjectScripts").is_some());

    let mut scopes = Vec::new();
    if settings || (!providers && !access) {
        scopes.push(AuthEnvironmentScope::SettingsWrite);
    }
    if providers {
        scopes.push(AuthEnvironmentScope::ProvidersManage);
    }
    if access {
        scopes.push(AuthEnvironmentScope::AccessWrite);
    }
    if carries_scripts {
        scopes.push(AuthEnvironmentScope::OrchestrationOperate);
    }
    scopes
}

impl EnvironmentAuthorizationError {
    /// The refusal for a session that lacks `scope`.
    #[must_use]
    pub fn missing_scope(scope: AuthEnvironmentScope) -> Self {
        use AuthEnvironmentScope as Scope;

        // Older clients only know the broader scope each of these was split from.
        let parent = match scope {
            Scope::FilesystemRead | Scope::DiagnosticsRead => Scope::OrchestrationRead,
            Scope::SettingsWrite
            | Scope::ProvidersManage
            | Scope::EnvironmentMaintain
            | Scope::PreviewOperate
            | Scope::SourceControlWrite
            | Scope::FilesystemWrite => Scope::OrchestrationOperate,
            Scope::TerminalRead => Scope::TerminalOperate,
            other => other,
        };
        Self {
            tag: lit::EnvironmentAuthorizationError,
            message: format!("The authenticated token is missing required scope: {scope}."),
            required_scope: parent,
            required_permission: Some(scope.as_str().to_owned()),
        }
    }
}
