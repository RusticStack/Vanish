//! What clients are sent of the accounts, and the request to refresh them.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::time::Instant;
use vanish_contracts::{
    DateTimeUtc, ProviderRuntimeModeLimitsInput, ProviderRuntimeModeLimitsResult,
    ProviderSetupError, ServerProvider, ServerProviderUpdatedPayload, ServerRefreshProvidersInput,
    SubscribeServerConfigInput,
};

use crate::auth::setup_error;
use crate::registry::{FolderRequest, Providers};

/// What a client asked for with its subscription to the server's config.
#[derive(Debug, Clone, Copy, Default)]
pub struct ConfigView {
    /// `workspaceSnapshotsOnDemand`
    pub folders_on_demand: bool,
}

impl From<&SubscribeServerConfigInput> for ConfigView {
    fn from(input: &SubscribeServerConfigInput) -> Self {
        Self {
            folders_on_demand: input.workspace_snapshots_on_demand == Some(true),
        }
    }
}

/// A check changes a few fields one after the other.
const SETTLE: Duration = Duration::from_millis(200);
/// A check that found nothing new is only sent to a client whose last one is this old.
const STAMP_AGE: i64 = 5 * 60_000;

/// The accounts as one client follows them. Holds nothing but what the client has.
#[derive(Debug)]
pub struct Statuses {
    view: ConfigView,
    sent: Vec<ServerProvider>,
    changes: watch::Receiver<Arc<[ServerProvider]>>,
    due: Option<Instant>,
}

impl Statuses {
    /// What the first snapshot of the config contains.
    #[must_use]
    pub fn first(&self) -> &[ServerProvider] {
        &self.sent
    }

    /// The next event of the config stream. Can be dropped while waiting, without a loss. `None`
    /// when the server stops.
    pub async fn next(&mut self) -> Option<Value> {
        loop {
            if let Some(due) = self.due {
                tokio::time::sleep_until(due).await;
                self.due = None;
                let now = for_config(&self.changes.borrow_and_update().clone(), self.view);
                if !only_checked_again(&self.sent, &now) {
                    let event = json!({
                        "version": 1,
                        "type": "providerStatuses",
                        "payload": { "providers": now },
                    });
                    self.sent = now;
                    return Some(event);
                }
            }
            self.changes.changed().await.ok()?;
            self.due = Some(Instant::now() + SETTLE);
        }
    }
}

fn only_checked_again(sent: &[ServerProvider], now: &[ServerProvider]) -> bool {
    let millis = |provider: &ServerProvider| {
        provider
            .checked_at
            .parse::<DateTimeUtc>()
            .map_or(0, DateTimeUtc::epoch_millis)
    };
    sent.len() == now.len()
        && sent.iter().zip(now).all(|(sent, now)| {
            sent == now
                || ((0..STAMP_AGE).contains(&(millis(now) - millis(sent)))
                    && *sent
                        == ServerProvider {
                            checked_at: sent.checked_at.clone(),
                            ..now.clone()
                        })
        })
}

/// The accounts as the config and its `providerStatuses` events carry them.
#[must_use]
pub fn for_config(providers: &[ServerProvider], view: ConfigView) -> Vec<ServerProvider> {
    let mut providers = providers.to_vec();
    if !view.folders_on_demand {
        return providers;
    }
    for provider in &mut providers {
        provider.workspace_snapshots = None;
    }
    providers
}

/// Leaves one folder of an account for a client that asked for it: the config carries the rest.
fn only_folder(provider: &mut ServerProvider, cwd: &str) {
    if let Some(folders) = &mut provider.workspace_snapshots {
        folders.retain(|folder| folder.cwd == cwd);
    }
    provider.models = Vec::new();
    provider.slash_commands = Vec::new();
    provider.skills = Vec::new();
}

impl Providers {
    /// Follows the accounts for one client.
    #[must_use]
    pub fn statuses(&self, view: ConfigView) -> Statuses {
        let mut changes = self.subscribe();
        let sent = for_config(&changes.borrow_and_update().clone(), view);
        Statuses {
            view,
            sent,
            changes,
            due: None,
        }
    }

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
        let nothing = Ok(ServerProviderUpdatedPayload {
            providers: Vec::new(),
        });
        let id = input.instance_id.as_ref();
        if input.limits_only == Some(true) {
            self.refresh_usage(id).await;
            return nothing;
        }
        if id.is_none() || input.cwd.is_none() {
            self.look_again(true).await;
        }
        match (id, &input.cwd) {
            (Some(id), Some(cwd)) => {
                let fresh = input.fresh == Some(true) || input.refresh_models == Some(true);
                self.refresh_folder(
                    id,
                    FolderRequest {
                        cwd: cwd.clone(),
                        scan_cwd,
                        fresh,
                    },
                )
                .await;
            }
            (Some(id), None) => self.refresh_account(id).await,
            (None, _) => self.refresh().await,
        }
        if input.refresh_models == Some(true) {
            for account in self.accounts() {
                let installed = self
                    .snapshot(account.id())
                    .is_some_and(|provider| provider.installed);
                if installed
                    && account.antigravity().is_some()
                    && id.is_none_or(|id| id == account.id())
                {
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
        if let (Some(id), Some(cwd)) = (id, &input.cwd) {
            providers.retain(|provider| provider.instance_id == *id);
            providers
                .iter_mut()
                .for_each(|provider| only_folder(provider, cwd));
        }
        Ok(ServerProviderUpdatedPayload { providers })
    }

    /// Answers `server.getProviderRuntimeModeLimits`: modes the user's own settings turn off.
    pub async fn runtime_mode_limits(
        &self,
        input: &ProviderRuntimeModeLimitsInput,
    ) -> ProviderRuntimeModeLimitsResult {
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
