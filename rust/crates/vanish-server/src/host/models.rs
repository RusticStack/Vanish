//! The models of an account, for a chat that ran elsewhere before.

use std::time::Duration;

use tokio::time::timeout;
use vanish_contracts::{ModelSelection, ProviderInstanceId, ServerProvider, ServerProviderModel};
use vanish_providers::registry::Providers;

/// The providers hear of an account a moment after it was saved.
const KNOWN_WITHIN: Duration = Duration::from_secs(5);

/// The user's own entries say nothing about what the account has.
fn is_told(account: &ServerProvider) -> bool {
    account.models.iter().any(|model| !model.is_custom)
}

async fn wait_for_account(providers: &Providers, id: &ProviderInstanceId) {
    let mut accounts = providers.subscribe();
    let known = accounts.wait_for(|all| all.iter().any(|account| account.instance_id == *id));
    let _ = timeout(KNOWN_WITHIN, known).await;
}

/// A recovered first turn can arrive before the first publication. Give an incomplete
/// catalog one more check, without substituting a different account or model.
pub(crate) async fn refresh_import(providers: &Providers, id: &ProviderInstanceId) {
    wait_for_account(providers, id).await;
    providers.refresh_account(id).await;
    if providers.snapshot(id).is_some_and(|account| {
        account.models_retained == Some(true)
            || account.models_incomplete == Some(true)
            || !is_told(&account)
    }) {
        providers.refresh_account(id).await;
    }
}

/// The account, asked for its models when it has not told them yet. One that is signed out, or
/// whose program does not answer, comes without.
pub(crate) async fn account(
    providers: &Providers,
    id: &ProviderInstanceId,
) -> Option<ServerProvider> {
    wait_for_account(providers, id).await;
    if !is_told(&providers.snapshot(id)?) {
        providers.refresh_account(id).await;
    }
    providers.snapshot(id)
}

/// What a chat gets when the account does not have its model.
pub(crate) fn usual(account: &ServerProvider) -> Option<&ServerProviderModel> {
    let told = || account.models.iter().filter(|model| !model.is_custom);
    told()
        .find(|model| model.is_default == Some(true))
        .or_else(|| told().next())
}

/// See [`vanish_core::effects::Host::offered_selection`].
pub(crate) async fn offered(
    providers: &Providers,
    selection: &ModelSelection,
) -> Result<Option<ModelSelection>, String> {
    let id = &selection.instance_id;
    // It tells its models only in a session, which refuses the others itself.
    if (providers.snapshot(id))
        .is_some_and(|account| matches!(account.driver.as_str(), "antigravity" | "devin" | "grok"))
    {
        return Ok(None);
    }
    let Some(account) = account(providers, id).await else {
        return Ok(None);
    };
    let of_folders = account.workspace_snapshots.iter().flatten();
    let of_folders = of_folders.flat_map(|folder| folder.models.iter().flatten());
    let is_wanted = |model: &ServerProviderModel| {
        let mut names = std::iter::once(&model.slug).chain(model.aliases.iter().flatten());
        names.any(|name| *name == selection.model)
    };
    if account.models.iter().chain(of_folders).any(is_wanted) {
        return Ok(None);
    }
    match usual(&account) {
        Some(model) => Ok(Some(ModelSelection {
            instance_id: id.clone(),
            model: model.slug.clone(),
            options: None,
        })),
        None => Err(account.message.unwrap_or_else(|| {
            "This account did not say which models it has. Choose a model, or check the account in \
             the settings, then send the message again."
                .to_owned()
        })),
    }
}
