//! Telling a reconnecting client that the config it cached is still current.

use serde_json::Value;

use crate::{
    ServerConfig, ServerConfigStreamSnapshotUnchangedEvent, ServerProviderCheckStamp,
    canonical_json_digest, lit,
};

/// Fields that differ on every connection or arrive on the stream.
const TRANSIENT_FIELDS: [&str; 5] = [
    "serverTime",
    "lastEventLoopStall",
    "environmentThemes",
    "usageLimitSources",
    "hostPressure",
];

impl ServerConfig {
    /// The digest a client sends as `knownConfigDigest`.
    ///
    /// Check times are left out, and so are the commands and skills of a provider
    /// whose `catalogDigest` stands for them.
    ///
    /// # Errors
    /// When the config cannot be written as JSON.
    pub fn snapshot_digest(&self) -> Result<String, serde_json::Error> {
        let mut config = serde_json::to_value(self)?;
        if let Value::Object(config) = &mut config {
            for field in TRANSIENT_FIELDS {
                config.shift_remove(field);
            }
            if let Some(Value::Array(providers)) = config.get_mut("providers") {
                for provider in providers.iter_mut().filter_map(Value::as_object_mut) {
                    provider.shift_remove("checkedAt");
                    provider.shift_remove("loadedCatalogDigest");
                    if provider.contains_key("catalogDigest") {
                        provider.shift_remove("slashCommands");
                        provider.shift_remove("skills");
                    }
                    for report in ["usageLimits", "versionAdvisory"] {
                        if let Some(Value::Object(report)) = provider.get_mut(report) {
                            report.shift_remove("checkedAt");
                        }
                    }
                }
            }
        }
        Ok(canonical_json_digest(&config))
    }

    /// The reply to a subscriber whose `knownConfigDigest` matches this config.
    #[must_use]
    pub fn snapshot_unchanged(&self) -> ServerConfigStreamSnapshotUnchangedEvent {
        let stamps: Vec<_> = self
            .providers
            .iter()
            .map(|provider| ServerProviderCheckStamp {
                instance_id: provider.instance_id.clone(),
                checked_at: Some(provider.checked_at.clone()),
                usage_limits_checked_at: provider
                    .usage_limits
                    .as_ref()
                    .map(|limits| limits.checked_at.clone()),
                version_advisory_checked_at: provider
                    .version_advisory
                    .as_ref()
                    .map(|advisory| advisory.checked_at.clone()),
            })
            .collect();
        ServerConfigStreamSnapshotUnchangedEvent {
            version: lit::N1,
            r#type: lit::SnapshotUnchanged,
            server_time: self.server_time.clone(),
            last_event_loop_stall: self.last_event_loop_stall.clone(),
            provider_check_stamps: (!stamps.is_empty()).then_some(stamps),
        }
    }
}
