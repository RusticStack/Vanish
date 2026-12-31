//! Optional instructions for a provider turn. Git operations still resolve the primary afresh.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio_util::sync::CancellationToken;
use vanish_git::homes;

use super::{Routes, SourceControl};
use crate::limits::lock;
use crate::repo::Locator;

const MAX_CHECKOUTS: usize = 128;
// Includes and global URL rewrites can change without editing the checkout.
const LIFETIME: Duration = Duration::from_secs(30);

struct Answer {
    revision: u64,
    at: Instant,
    // A failed read is shared only by callers that were already waiting for it.
    routes: Option<Routes>,
}

type Slot = Arc<tokio::sync::Mutex<Option<Answer>>>;

#[derive(Default)]
pub(super) struct TurnRepositories {
    slots: Mutex<HashMap<PathBuf, Slot>>,
}

impl TurnRepositories {
    fn slot(&self, checkout: PathBuf) -> Slot {
        let mut slots = lock(&self.slots);
        if let Some(slot) = slots.get(&checkout) {
            return Arc::clone(slot);
        }
        // Do not split a lookup already in flight.
        if slots.len() >= MAX_CHECKOUTS {
            slots.retain(|_, slot| Arc::strong_count(slot) > 1);
            if slots.len() >= MAX_CHECKOUTS {
                return Slot::default();
            }
        }
        Arc::clone(slots.entry(checkout).or_default())
    }
}

impl SourceControl {
    /// Share confirmed answers, including empty ones, across turns in this checkout.
    pub async fn turn_repository(&self, cwd: &Path) -> Option<Locator> {
        let started = Instant::now();
        let routes = {
            // Coalesce a cold layout read too. Subfolders and aliases then use the actual checkout.
            let mut answer = self.turns.slot(cwd.to_owned()).lock_owned().await;
            let (checkout, revision) = homes::checkout_config_revision(&self.driver, cwd).await?;
            let Some(revision) = revision else {
                return self.repository(cwd, None).await;
            };
            if checkout != cwd {
                drop(answer);
                answer = self.turns.slot(checkout.clone()).lock_owned().await;
            }
            if let Some(known) = answer.as_ref()
                && known.revision == revision
                && (started < known.at || (known.routes.is_some() && known.at.elapsed() < LIFETIME))
            {
                known.routes.clone()?
            } else {
                let routes = self.turn_routes(cwd).await;
                // Git can replace its config between the two commands.
                if homes::checkout_config_revision(&self.driver, cwd).await?
                    != (checkout, Some(revision))
                {
                    return self.repository(cwd, None).await;
                }
                *answer = Some(Answer {
                    revision,
                    at: Instant::now(),
                    routes: routes.clone(),
                });
                routes?
            }
        };
        routes.resolve(self).await
    }

    async fn turn_routes(&self, cwd: &Path) -> Option<Routes> {
        let primary = homes::explicit_primary(&self.git, cwd, &CancellationToken::new())
            .await
            .ok()?;
        let list = self.fetch_remotes(cwd).await.ok()?;
        self.routes(cwd, primary.as_deref(), None, &list).await.ok()
    }
}
