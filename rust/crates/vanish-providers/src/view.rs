//! What clients are sent of the accounts, and the request to refresh them. Replaces the provider
//! parts of `ws.ts`.

use sha2::{Digest, Sha256};
use vanish_contracts::{
    ProviderRuntimeModeLimitsInput, ProviderRuntimeModeLimitsResult, ProviderSetupError,
    ServerProvider, ServerProviderSkill, ServerProviderSlashCommand, ServerProviderUpdatedPayload,
    ServerProviderWorkspaceSnapshot, ServerRefreshProvidersInput,
};

use crate::auth::setup_error;
use crate::instances::Driver;
use crate::registry::{FolderRequest, Providers};

/// What a client asked for with its subscription to the server's config.
#[derive(Debug, Clone, Copy, Default)]
pub struct ConfigView {
    /// `usageLimitsCommand`
    pub usage_limits_command: bool,
    /// `workspaceSnapshotsOnDemand`
    pub folders_on_demand: bool,
    /// `providerCatalogsOnDemand`
    pub catalogs_on_demand: bool,
    /// `providerCatalogDigests`
    pub catalog_digests: bool,
}

/// Whether the account's commands and skills are read per folder.
fn reads_folders(provider: &ServerProvider) -> bool {
    Driver::parse(provider.driver.as_str()).is_some_and(|driver| driver != Driver::Replay)
        && provider.availability.is_none()
}

fn with_usage_command(providers: &mut [ServerProvider]) {
    let command = ServerProviderSlashCommand {
        name: "usage-limits".to_owned(),
        description: Some("Show this provider's usage limits".to_owned()),
        input: None,
    };
    let add = |commands: &mut Vec<ServerProviderSlashCommand>| {
        commands.retain(|known| known.name != command.name);
        commands.push(command.clone());
    };
    let limited: Vec<_> = providers
        .iter()
        .filter(|provider| {
            provider.enabled
                && provider.installed
                && provider.availability.is_none()
                && provider.usage_limits.is_some()
        })
        .map(|provider| provider.driver.clone())
        .collect();
    for provider in providers.iter_mut().filter(|provider| limited.contains(&provider.driver)) {
        add(&mut provider.slash_commands);
        for folder in provider.workspace_snapshots.iter_mut().flatten() {
            add(&mut folder.slash_commands);
        }
    }
}

/// Stands for an account's own commands and skills, so that a client knows when to read them again.
/// The same after a restart.
fn digest(provider: &ServerProvider) -> Option<String> {
    let text = serde_json::to_vec(&(&provider.slash_commands, &provider.skills)).ok()?;
    let hash = Sha256::digest(&text);
    Some(hash.iter().take(8).map(|byte| format!("{byte:02x}")).collect())
}

fn names(commands: &[ServerProviderSlashCommand]) -> Vec<ServerProviderSlashCommand> {
    commands
        .iter()
        .map(|command| ServerProviderSlashCommand { name: command.name.clone(), description: None, input: None })
        .collect()
}

fn skill_names(skills: &[ServerProviderSkill]) -> Vec<ServerProviderSkill> {
    skills
        .iter()
        .map(|skill| ServerProviderSkill { description: None, short_description: None, ..skill.clone() })
        .collect()
}

/// The accounts as the config and its `providerStatuses` events carry them.
#[must_use]
pub fn for_config(providers: &[ServerProvider], view: ConfigView) -> Vec<ServerProvider> {
    let mut providers = providers.to_vec();
    if view.usage_limits_command {
        with_usage_command(&mut providers);
    }
    if !view.folders_on_demand {
        return providers;
    }
    for provider in &mut providers {
        provider.workspace_snapshots = None;
        if !view.catalogs_on_demand || !reads_folders(provider) {
            continue;
        }
        if view.catalog_digests {
            provider.catalog_digest = digest(provider);
            // Compaction is offered before the client has read a folder.
            let mut kept = names(&provider.slash_commands);
            kept.retain(|command| command.name == "compact");
            provider.slash_commands = kept;
            provider.skills = Vec::new();
        } else {
            provider.slash_commands = names(&provider.slash_commands);
            provider.skills = skill_names(&provider.skills);
        }
    }
    providers
}

/// One account with one folder, for a client that asked for that folder.
fn for_folder(mut provider: ServerProvider, cwd: &str, input: &ServerRefreshProvidersInput) -> ServerProvider {
    let on_demand = input.provider_catalogs_on_demand == Some(true) && reads_folders(&provider);
    let mut folders = provider.workspace_snapshots.take().unwrap_or_default();
    folders.retain(|folder| folder.cwd == cwd);
    if folders.is_empty() && on_demand {
        // The folder could not be read; the client shows this while it tries again.
        folders.push(ServerProviderWorkspaceSnapshot {
            cwd: cwd.to_owned(),
            fallback_cwd: None,
            checked_at: provider.checked_at.clone(),
            slash_commands_pending: Some(true),
            slash_commands: provider.slash_commands.clone(),
            skills: provider.skills.clone(),
            option_descriptors: None,
            models: None,
            models_pending: None,
        });
    }
    let catalog = on_demand && input.machine_catalog == Some(true);
    provider.catalog_digest = catalog.then(|| digest(&provider)).flatten();
    // The config carries the rest.
    provider.models = Vec::new();
    provider.slash_commands = if catalog { names(&provider.slash_commands) } else { Vec::new() };
    provider.skills = if catalog { skill_names(&provider.skills) } else { Vec::new() };
    provider.workspace_snapshots = Some(folders);
    provider
}

impl Providers {
    /// Answers `server.refreshProviders`. `scan_cwd` is the folder to read when `cwd` of the
    /// request does not exist yet.
    ///
    /// # Errors
    ///
    /// When models of an account cannot be read again.
    pub async fn refresh_request(
        &self,
        input: &ServerRefreshProvidersInput,
        scan_cwd: Option<String>,
    ) -> Result<ServerProviderUpdatedPayload, ProviderSetupError> {
        let nothing = Ok(ServerProviderUpdatedPayload { providers: Vec::new() });
        // Vanish ships its list of models, so there is none to fetch.
        if input.model_catalog_only == Some(true) {
            return nothing;
        }
        let id = input.instance_id.as_ref();
        if input.limits_only == Some(true) {
            self.refresh_usage(id).await;
            return nothing;
        }
        match (id, &input.cwd) {
            (Some(id), Some(cwd)) => {
                let fresh = input.fresh == Some(true) || input.refresh_models == Some(true);
                self.refresh_folder(id, FolderRequest { cwd: cwd.clone(), scan_cwd, fresh }).await;
            }
            (Some(id), None) => self.refresh_account(id).await,
            (None, _) => self.refresh().await,
        }
        if input.refresh_models == Some(true) {
            for account in self.accounts() {
                let installed = self.snapshot(account.id()).is_some_and(|provider| provider.installed);
                if installed && account.antigravity().is_some() && id.is_none_or(|id| id == account.id()) {
                    self.refresh_models(account.id())
                        .await
                        .map_err(|detail| setup_error(account.id(), "refresh-models", detail))?;
                }
            }
        }
        if input.omit_providers == Some(true) && (id.is_none() || input.cwd.is_none()) {
            return nothing;
        }
        let mut providers = self.snapshots().to_vec();
        if input.workspace_snapshots_on_demand != Some(true) {
            return Ok(ServerProviderUpdatedPayload { providers });
        }
        if input.usage_limits_command == Some(true) {
            with_usage_command(&mut providers);
        }
        let providers = match (id, &input.cwd) {
            (Some(id), Some(cwd)) => providers
                .into_iter()
                .filter(|provider| provider.instance_id == *id)
                .map(|provider| for_folder(provider, cwd, input))
                .collect(),
            _ => for_config(&providers, ConfigView { folders_on_demand: true, ..ConfigView::default() }),
        };
        Ok(ServerProviderUpdatedPayload { providers })
    }

    /// Answers `server.getProviderRuntimeModeLimits`: modes the user's own settings turn off.
    pub async fn runtime_mode_limits(&self, input: &ProviderRuntimeModeLimitsInput) -> ProviderRuntimeModeLimitsResult {
        let limits = match self.account(&input.instance_id) {
            Some(account) if account.enabled() => match account.claude() {
                Some(claude) => claude.mode_limits(std::path::Path::new(&input.cwd)).await,
                None => Vec::new(),
            },
            _ => Vec::new(),
        };
        ProviderRuntimeModeLimitsResult { limits }
    }
}
