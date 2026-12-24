//! What the Usage page shows: what the servers counted, added up once, and how much of every
//! account's limits is used.

mod limits;
mod merge;
mod prices;
mod report;
#[cfg(test)]
mod tests;
mod window;

use vanish_contracts::{
    ClientServerSettingsPatch, ProviderInstanceConfig, ProviderInstanceId,
    ProviderInstanceMutation, ProviderInstanceMutationMember1, ProviderUsageAccess, ServerConfig,
    ServerUpdateSettingsInput, UsageProviderKind, UsageSummary, lit,
};

pub use limits::{Asked, LimitAccount, LimitWindow, Limits, limits};
pub use merge::{Savings, Tokens};
pub use prices::{PriceProblem, PriceRow, price_patch, price_problems, price_rows};
pub use report::{
    Access, AccountRow, ModelRow, PeriodRow, ProviderRow, Reading, Report, ServerRow, ServerTone,
    Shown, Standing, Totals, report,
};
pub use window::{Clock, Window};

/// The providers whose history a server reads, in the order they are shown.
pub const PROVIDERS: [UsageProviderKind; 3] = [
    UsageProviderKind::Codex,
    UsageProviderKind::Claude,
    UsageProviderKind::Antigravity,
];

/// Whether every source of an answer was read to its end.
#[must_use]
pub fn is_settled(summary: &UsageSummary) -> bool {
    summary
        .sources
        .iter()
        .all(|source| source.refreshing.is_none())
}

/// An answer without buckets says that those of the answer before still hold.
#[must_use]
pub fn filled(mut answer: UsageSummary, before: Option<&UsageSummary>) -> UsageSummary {
    if let (Some(_), Some(before)) = (answer.not_modified, before) {
        answer.buckets.clone_from(&before.buckets);
        answer.not_modified = None;
    }
    answer
}

/// Whether two states of a server's settings make its scan count the same.
#[must_use]
pub fn counts_alike(one: &ServerConfig, other: &ServerConfig) -> bool {
    let (one, other) = (&one.settings, &other.settings);
    one.provider_instances == other.provider_instances
        && one.usage_price_overrides == other.usage_price_overrides
        && one.usage_model_aliases == other.usage_model_aliases
        && one.usage_model_filter == other.usage_model_filter
}

/// What lets a server read an account's own files for statistics, or forbids it.
#[must_use]
pub fn access(
    config: &ServerConfig,
    instance: &ProviderInstanceId,
    allowed: bool,
) -> Option<ServerUpdateSettingsInput> {
    let known = config.settings.provider_instances.get(instance).cloned();
    let of_provider = || {
        let mut providers = config.providers.iter();
        let provider = providers.find(|provider| provider.instance_id == *instance)?;
        Some(ProviderInstanceConfig {
            driver: provider.driver.clone(),
            display_name: None,
            accent_color: None,
            environment: None,
            enabled: None,
            usage_access: None,
            config: None,
        })
    };
    let instance_config = ProviderInstanceConfig {
        usage_access: Some(if allowed {
            ProviderUsageAccess::Allowed
        } else {
            ProviderUsageAccess::Denied
        }),
        ..known.or_else(of_provider)?
    };
    let upsert = ProviderInstanceMutationMember1 {
        operation: lit::Upsert,
        instance_id: instance.clone(),
        instance: instance_config,
    };
    Some(ServerUpdateSettingsInput {
        patch: ClientServerSettingsPatch::default(),
        provider_instance_mutation: Some(ProviderInstanceMutation::Member1(upsert)),
        sparse_result: None,
        settings_defaults_digest: None,
    })
}
