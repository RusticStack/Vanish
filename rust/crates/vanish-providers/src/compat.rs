//! Which versions of the providers' programs this Vanish works with. Replaces
//! `providerCompatibility.ts`; the rules are shipped in `model-manifest.json`.

use regex_lite::Regex;
use serde::{Deserialize, Deserializer, de::Error};
use vanish_contracts::{
    ServerProvider, ServerProviderCompatibilityAdvisory,
    ServerProviderCompatibilityStatus as Status,
};

use crate::models::MANIFEST;
use crate::version::in_range;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Policy {
    driver: String,
    /// For versions that are not plain `X.Y.Z`; the first group is the version to rate.
    #[serde(default, deserialize_with = "pattern")]
    version_pattern: Option<Regex>,
    recommended_range: Option<String>,
    ranges: Vec<Rating>,
}

#[derive(Debug, Deserialize)]
struct Rating {
    range: String,
    status: Status,
}

fn pattern<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Regex>, D::Error> {
    Option::<String>::deserialize(deserializer)?
        .map(|pattern| Regex::new(&pattern).map_err(D::Error::custom))
        .transpose()
}

fn is_plain(version: &str) -> bool {
    version.split('.').count() == 3
        && version
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

impl Policy {
    fn rate(&self, version: Option<&str>) -> Status {
        let version = version.map(|version| version.strip_prefix('v').unwrap_or(version));
        let inner = self
            .version_pattern
            .as_ref()
            .zip(version)
            .and_then(|(pattern, version)| pattern.captures(version)?.get(1))
            .map(|inner| inner.as_str());
        // Build hashes, revisions and prereleases stay unknown.
        inner
            .or(version)
            .filter(|version| is_plain(version))
            .and_then(|version| {
                self.ranges
                    .iter()
                    .find(|rating| in_range(version, &rating.range))
            })
            .map_or(Status::Unknown, |rating| rating.status)
    }

    #[cfg(test)]
    pub(crate) fn check(&self) {
        let ranges = self.ranges.iter().map(|rating| &rating.range);
        for comparator in ranges
            .chain(&self.recommended_range)
            .flat_map(|range| range.split_whitespace())
        {
            let digits = comparator.trim_start_matches(['<', '>', '=']);
            assert!(crate::version::is_version(digits), "{comparator}");
        }
    }
}

/// How well a version of a driver's program works with this Vanish.
#[must_use]
pub fn rate(driver: &str, version: Option<&str>) -> Option<ServerProviderCompatibilityAdvisory> {
    let policy = MANIFEST
        .compatibility
        .iter()
        .find(|policy| policy.driver == driver)?;
    let status = policy.rate(version);
    let problem = match status {
        Status::Broken => "is known to be incompatible with this Vanish release",
        Status::Unsupported => "is outside the supported range for this Vanish release",
        Status::Graceful => "has limited compatibility with this Vanish release",
        Status::Supported | Status::Unknown => "",
    };
    let advice = policy
        .recommended_range
        .as_ref()
        .map_or_else(String::new, |range| format!(" Use {range}."));
    Some(ServerProviderCompatibilityAdvisory {
        status,
        latest_version_status: None,
        message: (!problem.is_empty())
            .then(|| format!("This provider version {problem}.{advice}")),
        recommended_version: None,
        recommended_range: policy.recommended_range.clone(),
    })
}

/// Adds the advice to a snapshot whose program is in use.
pub(crate) fn advise(snapshot: &mut ServerProvider) {
    snapshot.compatibility_advisory = None;
    if !snapshot.enabled || !snapshot.installed {
        return;
    }
    let driver = snapshot.driver.as_str();
    snapshot.compatibility_advisory = rate(driver, snapshot.version.as_deref()).map(|advisory| {
        let latest = snapshot
            .version_advisory
            .as_ref()
            .and_then(|advisory| advisory.latest_version.as_deref());
        ServerProviderCompatibilityAdvisory {
            latest_version_status: latest
                .and_then(|latest| rate(driver, Some(latest)))
                .map(|advisory| advisory.status),
            ..advisory
        }
    });
}
