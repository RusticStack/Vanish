//! The other computers of the same person, as the apps find them: Tailscale lists them, and the
//! server there says who it is. Looked at only when somebody asks; nothing watches them.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use http::Method;
use serde::Deserialize;
use tokio::task::JoinSet;
use vanish_contracts::EnvironmentId;
use vanish_core::model::{BoxFuture, Error};
use vanish_db::rusqlite::{OptionalExtension as _, params};
use vanish_db::{Database, Schema};
use vanish_tailnet::computers::{Peer, Tailnet, look};

use crate::http::{Address, call};

/// The port a server uses unless told otherwise.
const PORT: u16 = 8264;
const ANSWERS_WITHIN: Duration = Duration::from_secs(3);
/// One look serves the list and the click that follows it.
const FRESH: Duration = Duration::from_secs(10);

pub(crate) const SCHEMA: Schema = Schema {
    owner: "peers",
    steps: &["
-- The servers that have answered, to name one that does not answer now.
CREATE TABLE peer_computers (
  environment_id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  label TEXT NOT NULL,
  seen_at INTEGER NOT NULL
) WITHOUT ROWID;
CREATE UNIQUE INDEX peer_computers_name ON peer_computers (name);

-- Chats that came or were to come from another computer, by the id of their move.
CREATE TABLE peer_moves (
  id TEXT PRIMARY KEY,
  source_environment TEXT NOT NULL,
  source_thread TEXT NOT NULL,
  state TEXT NOT NULL,
  thread_id TEXT,
  message TEXT,
  -- The checkout this move makes, to take it away after a crash in the middle.
  repo_root TEXT,
  worktree TEXT,
  updated_at INTEGER NOT NULL
) WITHOUT ROWID;
CREATE INDEX peer_moves_open ON peer_moves (id) WHERE state IN ('received', 'landing', 'imported');
"],
};

/// A place where a server of the same person may run.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    /// Stays the same when the address changes.
    pub name: String,
    #[serde(flatten)]
    pub address: Address,
    #[serde(default = "yes")]
    pub online: bool,
}

fn yes() -> bool {
    true
}

/// Where to look for them.
pub trait Neighbours: Send + Sync + 'static {
    /// Every computer that could run a server; `None` when that cannot be told now.
    fn places(&self) -> BoxFuture<'_, Option<Vec<Place>>>;
}

/// The computers of the same Tailscale user.
pub struct OwnTailnet;

impl Neighbours for OwnTailnet {
    fn places(&self) -> BoxFuture<'_, Option<Vec<Place>>> {
        Box::pin(async {
            match look(vanish_tailnet::program().as_deref()).await {
                Ok(Tailnet::On { peers, .. }) => {
                    let place = |peer: Peer| Place {
                        name: peer.name,
                        address: Address { host: peer.address, port: PORT },
                        online: peer.online,
                    };
                    Some(peers.into_iter().map(place).collect())
                }
                Ok(Tailnet::Missing | Tailnet::Off) => None,
                Err(error) => {
                    tracing::warn!(%error, "could not ask Tailscale for the other computers");
                    None
                }
            }
        })
    }
}

/// The places a JSON file lists, for tests with several servers on one computer.
pub struct Listed(pub PathBuf);

impl Neighbours for Listed {
    fn places(&self) -> BoxFuture<'_, Option<Vec<Place>>> {
        Box::pin(async {
            let text = tokio::fs::read(&self.0).await.ok()?;
            serde_json::from_slice(&text).ok()
        })
    }
}

/// Another server of the same person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Computer {
    pub environment_id: EnvironmentId,
    pub label: String,
    /// `None` while it does not answer.
    pub address: Option<Address>,
}

/// What a server says about itself.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Environment {
    environment_id: EnvironmentId,
    label: String,
}

struct Inner {
    here: EnvironmentId,
    db: Database,
    neighbours: Arc<dyn Neighbours>,
    /// Held while looking, so that two who ask at once share one look.
    last: tokio::sync::Mutex<Option<(Instant, Vec<Computer>)>>,
}

/// Clones share what was found.
#[derive(Clone)]
pub struct Directory(Arc<Inner>);

async fn ask(place: &Place) -> Option<Environment> {
    let path = "/.well-known/vanish/environment";
    call(&place.address, Method::GET, path, None::<&()>, ANSWERS_WITHIN)
        .await
        .inspect_err(|error| tracing::debug!(%error, name = place.name, "no server there"))
        .ok()
}

impl Directory {
    #[must_use]
    pub(crate) fn new(here: EnvironmentId, db: Database, neighbours: Arc<dyn Neighbours>) -> Self {
        Self(Arc::new(Inner {
            here,
            db,
            neighbours,
            last: tokio::sync::Mutex::default(),
        }))
    }

    /// Every other computer that answers, and those known from before that do not.
    ///
    /// # Errors
    /// When the database cannot be used.
    pub async fn all(&self) -> Result<Vec<Computer>, Error> {
        self.look(FRESH).await
    }

    async fn look(&self, fresh: Duration) -> Result<Vec<Computer>, Error> {
        let mut last = self.0.last.lock().await;
        if let Some((_, found)) = last.as_ref().filter(|(at, _)| at.elapsed() < fresh) {
            return Ok(found.clone());
        }
        let places = self.0.neighbours.places().await;
        let names: Option<Vec<String>> = places
            .as_ref()
            .map(|places| places.iter().map(|place| place.name.clone()).collect());
        let mut asked = JoinSet::new();
        for place in places.into_iter().flatten().filter(|place| place.online) {
            asked.spawn(async move { ask(&place).await.map(|environment| (place, environment)) });
        }
        let mut answered = Vec::new();
        while let Some(answer) = asked.join_next().await {
            let Ok(Some((place, environment))) = answer else { continue };
            if environment.environment_id != self.0.here {
                answered.push((place, environment));
            }
        }
        let mut found = self.remember(answered, names).await?;
        found.sort_by(|a, b| {
            (a.label.to_lowercase(), &a.environment_id).cmp(&(b.label.to_lowercase(), &b.environment_id))
        });
        *last = Some((Instant::now(), found.clone()));
        Ok(found)
    }

    /// Records who answered; returns them and the ones that were known already and are still
    /// among the computers called `names`.
    async fn remember(
        &self,
        answered: Vec<(Place, Environment)>,
        names: Option<Vec<String>>,
    ) -> Result<Vec<Computer>, Error> {
        let work = move |conn: &vanish_db::rusqlite::Transaction<'_>| {
            let now = crate::now().epoch_millis();
            for (place, environment) in &answered {
                // A server set up anew on a known computer has another id.
                conn.execute(
                    "DELETE FROM peer_computers WHERE name = ?1 AND environment_id <> ?2",
                    params![place.name, environment.environment_id.as_str()],
                )?;
                conn.execute(
                    "INSERT OR REPLACE INTO peer_computers (environment_id, name, label, seen_at)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![environment.environment_id.as_str(), place.name, environment.label, now],
                )?;
            }
            let mut found: Vec<Computer> = answered
                .into_iter()
                .map(|(place, environment)| Computer {
                    environment_id: environment.environment_id,
                    label: environment.label,
                    address: Some(place.address),
                })
                .collect();
            let mut known = conn.prepare("SELECT environment_id, label, name FROM peer_computers")?;
            let known = known.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
            for row in known {
                let (id, label, name): (String, String, String) = row?;
                let Ok(environment_id) = EnvironmentId::new(id) else { continue };
                if names.as_ref().is_some_and(|names| !names.contains(&name)) {
                    continue;
                }
                if found.iter().all(|computer| computer.environment_id != environment_id) {
                    found.push(Computer { environment_id, label, address: None });
                }
            }
            Ok::<_, Error>(found)
        };
        self.0.db.write(work).await
    }

    /// The computer with this id: where it is now, or that it does not answer. `None` when it
    /// was never seen.
    ///
    /// # Errors
    /// When the database cannot be used.
    pub async fn find(&self, id: &EnvironmentId) -> Result<Option<Computer>, Error> {
        for fresh in [FRESH, Duration::ZERO] {
            let found = self.look(fresh).await?;
            let found = found.into_iter().find(|computer| computer.environment_id == *id);
            if found.as_ref().is_some_and(|computer| computer.address.is_some())
                || fresh.is_zero()
            {
                return Ok(found);
            }
        }
        Ok(None)
    }

    /// What it was last called, without asking anybody.
    ///
    /// # Errors
    /// When the database cannot be used.
    pub async fn label(&self, id: &EnvironmentId) -> Result<Option<String>, Error> {
        let id = id.as_str().to_owned();
        let work = move |conn: &vanish_db::rusqlite::Connection| {
            let sql = "SELECT label FROM peer_computers WHERE environment_id = ?1";
            Ok::<_, Error>(conn.query_row(sql, [id], |row| row.get(0)).optional()?)
        };
        self.0.db.read(work).await
    }
}
