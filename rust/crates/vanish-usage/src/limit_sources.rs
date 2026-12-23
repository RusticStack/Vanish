//! A user's own quota sources: an address of theirs that answers with limits as JSON.

use url::Url;
use vanish_contracts::{
    HttpQuotaResponse, NoHubAccounts, SecretReference, ServerSettings, SettingsSecretValue,
    UsageLimitSourceConfig, UsageLimitSourceSnapshot, lit,
};

use crate::{http, time};

const RESPONSE_LIMIT: u64 = 1024 * 1024;

fn label(id: &str, config: &UsageLimitSourceConfig, url: Option<&Url>) -> String {
    if let Some(label) = config.label.as_deref().filter(|label| !label.is_empty()) {
        return label.to_owned();
    }
    let host = url.and_then(|url| {
        let host = url.host_str()?;
        Some(match url.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_owned(),
        })
    });
    let fallback = Some(id.trim()).filter(|id| !id.is_empty());
    host.unwrap_or_else(|| fallback.unwrap_or("Usage limit source").to_owned())
}

/// Reads every enabled source once. `secret` resolves a reference of the settings.
pub(crate) fn read(
    settings: &ServerSettings,
    secret: impl Fn(&SecretReference) -> Option<String> + Sync,
) -> Vec<UsageLimitSourceSnapshot> {
    let one = |id: &vanish_contracts::UsageLimitSourceId, config: &UsageLimitSourceConfig| {
        let url = Url::parse(&config.url).ok();
        let web = url
            .as_ref()
            .filter(|url| matches!(url.scheme(), "http" | "https"));
        // A token or query can scope the data and neither may reach clients, so only an
        // anonymous bare address names a source that environments share.
        let anonymous =
            matches!(&config.management_key, SettingsSecretValue::Text(key) if key.is_empty());
        let endpoint = web
            .filter(|url| anonymous && url.query().is_none_or(str::is_empty))
            .map(|url| format!("{}{}", url.origin().ascii_serialization(), url.path()));
        let mut snapshot = UsageLimitSourceSnapshot {
            id: id.clone(),
            kind: lit::Http,
            label: label(id.as_str(), config, url.as_ref()),
            endpoint,
            checked_at: time::iso(time::now_ms()),
            accounts: NoHubAccounts,
            quota_accounts: None,
            error: None,
        };
        let key = match &config.management_key {
            SettingsSecretValue::Text(key) => Some(key.clone()),
            SettingsSecretValue::SecretReference(reference) => {
                secret(reference).filter(|key| !key.is_empty())
            }
        };
        let answer = match (web, key) {
            (Some(url), _) if !url.username().is_empty() || url.password().is_some() => {
                Err("Invalid HTTP quota source URL.")
            }
            (None, _) => Err("Invalid HTTP quota source URL."),
            (Some(_), None) => Err("Could not resolve the quota source token."),
            (Some(url), Some(key)) => {
                let bearer = format!("Bearer {key}");
                let mut headers = vec![("accept", "application/json")];
                if !key.is_empty() {
                    headers.push(("authorization", bearer.as_str()));
                }
                http::get(url.as_str(), &headers, 0, RESPONSE_LIMIT)
                    .ok()
                    .and_then(|body| serde_json::from_slice::<HttpQuotaResponse>(&body).ok())
                    .ok_or("Could not read the HTTP quota source.")
            }
        };
        match answer {
            Ok(response) => snapshot.quota_accounts = Some(response.accounts),
            Err(error) => snapshot.error = Some(error.to_owned()),
        }
        snapshot
    };
    std::thread::scope(|scope| {
        let reads: Vec<_> = settings
            .usage_limit_sources
            .iter()
            .filter(|(_, config)| config.enabled)
            .map(|(id, config)| scope.spawn(move || one(id, config)))
            .collect();
        reads
            .into_iter()
            .filter_map(|read| read.join().ok())
            .collect()
    })
}
