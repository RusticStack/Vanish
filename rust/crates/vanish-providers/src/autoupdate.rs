//! Keeps the programs of the accounts up to date, for who switched that on. Replaces
//! `ProviderAutoUpdate.ts`. The programs are updated as the button does it, see `maintenance`.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use vanish_contracts::{
    ServerProviderCompatibilityStatus as Compatibility,
    ServerProviderVersionAdvisoryStatus as Advisory,
};

use crate::compat;
use crate::maintenance::Want;
use crate::registry::Providers;

/// A release has to stay the newest for a day before it is installed: one that is taken back or
/// found broken in that time never is. A failed installation is repeated once, a day later.
const DAY_MILLIS: u64 = 24 * 60 * 60 * 1000;
const TRIES: u8 = 2;

/// Something to hold while a program is replaced.
pub type Held = Box<dyn Send>;

/// Says when a program can be replaced without anybody noticing.
pub trait Quiet: Send + Sync {
    /// Nothing when an agent works, or when the user does not want automatic updates any more.
    fn quiet<'a>(&'a self) -> Pin<Box<dyn Future<Output = Option<Held>> + Send + 'a>>;
}

/// A release that waits, or was tried.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Release {
    version: String,
    /// In milliseconds since 1970.
    install_at: u64,
    tries: u8,
}

/// By the path of the program: accounts that share a program share its release.
type Releases = HashMap<String, Release>;

/// The automatic updates. Nothing happens until [`AutoUpdates::run`].
pub struct AutoUpdates {
    providers: Providers,
    /// Keeps the releases that wait, or a server that is closed every day never installs one.
    file: PathBuf,
    quiet: Arc<dyn Quiet>,
}

impl AutoUpdates {
    #[must_use]
    pub fn new(providers: Providers, file: PathBuf, quiet: Arc<dyn Quiet>) -> Self {
        Self {
            providers,
            file,
            quiet,
        }
    }

    fn read(&self) -> Releases {
        std::fs::read(&self.file)
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default()
    }

    fn write(&self, releases: &Releases) {
        let write = || {
            if let Some(folder) = self.file.parent() {
                std::fs::create_dir_all(folder)?;
            }
            let text = serde_json::to_vec_pretty(releases)?;
            vanish_settings::files::write_atomic(&self.file, &text)
        };
        if let Err(error) = write() {
            tracing::warn!(%error, "could not note which provider versions wait");
        }
    }

    /// Looks for new versions and installs those that waited long enough.
    pub async fn run(&self, now: SystemTime) {
        if self.quiet.quiet().await.is_none() {
            return;
        }
        let now = now
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|since| u64::try_from(since.as_millis()).ok())
            .unwrap_or_default();
        let mut releases = self.read();
        let mut left_out = HashSet::new();
        for account in self.providers.accounts() {
            if !account.enabled() {
                continue;
            }
            self.providers.advise(&account, Want::ToCompare).await;
            let latest = self
                .providers
                .snapshot(account.id())
                .and_then(|provider| provider.version_advisory)
                .filter(|advisory| advisory.status == Advisory::BehindLatest && advisory.can_update)
                .and_then(|advisory| advisory.latest_version);
            let program = self.providers.installation(&account).await;
            let (Some(latest), Some(program)) = (latest, program) else {
                continue;
            };
            let rating = compat::rate(account.driver().kind(), Some(&latest));
            if rating.is_some_and(|rating| {
                matches!(
                    rating.status,
                    Compatibility::Broken | Compatibility::Unsupported
                )
            }) {
                if releases.remove(&program).is_some() {
                    self.write(&releases);
                }
                continue;
            }
            if left_out.contains(&program) {
                continue;
            }
            let known = releases.get(&program);
            let release = match known.filter(|release| release.version == latest) {
                Some(release) => release.clone(),
                None => {
                    let release = Release {
                        version: latest.clone(),
                        install_at: now + DAY_MILLIS,
                        tries: 0,
                    };
                    releases.insert(program.clone(), release.clone());
                    self.write(&releases);
                    release
                }
            };
            if now < release.install_at || release.tries >= TRIES {
                continue;
            }
            let tried = self
                .providers
                .update_quietly(&account, &latest, &self.quiet)
                .await;
            if tried {
                let release = Release {
                    install_at: now + DAY_MILLIS,
                    tries: release.tries + 1,
                    ..release
                };
                releases.insert(program, release);
                self.write(&releases);
            } else {
                left_out.insert(program);
            }
        }
    }
}
