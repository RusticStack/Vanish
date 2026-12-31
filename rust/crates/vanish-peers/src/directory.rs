//! The other computers of the same person, as the apps find them: Tailscale lists them, and the
//! server there says who it is. Looked at only when somebody asks; nothing watches them.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use http::Method;
use serde::Deserialize;
use tokio::sync::watch;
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
const PROBES: usize = 8;
/// Starts the name of a computer that only an app has a way to.
const OFFERED: &str = "ssh:";

pub(crate) const SCHEMA: Schema = Schema {
    owner: "peers",
    steps: &[
        "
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
",
        "
-- A missing pending turn on a new import means it was consumed, possibly by Stop.
ALTER TABLE peer_moves ADD COLUMN turn_saved INTEGER NOT NULL DEFAULT 0;
",
        "
-- Older uploads occupy in-<move>. New uploads have their own immutable generation.
ALTER TABLE peer_moves ADD COLUMN upload TEXT;
ALTER TABLE peer_moves ADD COLUMN checkout_identity TEXT;
CREATE INDEX peer_moves_committed_worktree ON peer_moves(worktree)
  WHERE state IN ('imported', 'landed') AND worktree IS NOT NULL;
",
    ],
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
            match look(vanish_tailnet::program().as_deref(), None).await {
                Ok(Tailnet::On { peers, .. }) => {
                    let place = |peer: Peer| Place {
                        name: peer.name,
                        address: Address {
                            host: peer.address,
                            port: PORT,
                        },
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

pub(crate) struct Look {
    at: Instant,
    /// Which offers it knew.
    offers: u64,
    complete: bool,
    pub(crate) found: Vec<Computer>,
}

impl Look {
    fn heard(&mut self, place: &Place, environment: &Environment) {
        let next = Computer {
            environment_id: environment.environment_id.clone(),
            label: environment.label.clone(),
            address: Some(place.address.clone()),
        };
        if let Some(known) = self
            .found
            .iter_mut()
            .find(|c| c.environment_id == environment.environment_id)
        {
            if !place.name.starts_with(OFFERED) {
                *known = next;
            }
        } else {
            self.found.push(next);
        }
    }
}

struct Inner {
    here: EnvironmentId,
    db: Database,
    neighbours: Arc<dyn Neighbours>,
    /// Held while looking, so that two who ask at once share one look.
    looking: tokio::sync::Mutex<()>,
    /// Complete and in-progress answers are readable without queuing behind slow peers.
    last: watch::Sender<Option<Look>>,
    /// What the connected apps offer, by the number of the offer.
    offers: Mutex<BTreeMap<u64, Offered>>,
    /// The number of changes to `offers`.
    changed: watch::Sender<u64>,
}

struct Offered {
    environment_id: EnvironmentId,
    /// On 127.0.0.1.
    port: u16,
}

/// A way to a server that only an app has, such as its connection over SSH. Dropping this
/// withdraws it.
pub struct Offer {
    directory: Directory,
    number: u64,
}

impl Drop for Offer {
    fn drop(&mut self) {
        self.directory
            .change_offers(|offers| offers.remove(&self.number));
    }
}

/// Clones share what was found.
#[derive(Clone)]
pub struct Directory(Arc<Inner>);

async fn ask(place: &Place) -> Option<Environment> {
    let path = "/.well-known/vanish/environment";
    call(
        &place.address,
        Method::GET,
        path,
        None::<&()>,
        ANSWERS_WITHIN,
    )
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
            looking: tokio::sync::Mutex::default(),
            last: watch::Sender::new(None),
            offers: Mutex::default(),
            changed: watch::Sender::new(0),
        }))
    }

    fn change_offers<T>(&self, change: impl FnOnce(&mut BTreeMap<u64, Offered>) -> T) {
        let mut offers = self.0.offers.lock().unwrap_or_else(PoisonError::into_inner);
        change(&mut offers);
        self.0.changed.send_modify(|changes| *changes += 1);
    }

    /// Counts the server that answers at `port` of 127.0.0.1 among the other computers for as long
    /// as the offer is held.
    #[must_use]
    pub fn offer(&self, environment_id: EnvironmentId, port: u16) -> Offer {
        let mut number = 0;
        self.change_offers(|offers| {
            number = offers.last_key_value().map_or(0, |(last, _)| last + 1);
            offers.insert(
                number,
                Offered {
                    environment_id,
                    port,
                },
            )
        });
        Offer {
            directory: self.clone(),
            number,
        }
    }

    /// Tells when an app offers or withdraws a way.
    pub(crate) fn offers_changed(&self) -> watch::Receiver<u64> {
        self.0.changed.subscribe()
    }

    fn offered(&self) -> Vec<Place> {
        let offers = self.0.offers.lock().unwrap_or_else(PoisonError::into_inner);
        let place = |offered: &Offered| Place {
            name: format!("{OFFERED}{}", offered.environment_id),
            address: Address {
                host: "127.0.0.1".to_owned(),
                port: offered.port,
            },
            online: true,
        };
        offers.values().map(place).collect()
    }

    /// Every other computer that answers, and those known from before that do not.
    ///
    /// # Errors
    /// When the database cannot be used.
    pub async fn all(&self) -> Result<Vec<Computer>, Error> {
        self.look(None).await
    }

    pub(crate) fn progress(&self) -> watch::Receiver<Option<Look>> {
        self.0.last.subscribe()
    }

    /// Labels are only hints. A previous address never authorizes a move.
    pub(crate) async fn known(&self) -> Result<Vec<Computer>, Error> {
        self.0
            .db
            .read(move |conn| {
                let mut query = conn.prepare(
                    "SELECT environment_id, label FROM peer_computers ORDER BY seen_at DESC LIMIT 128"
                )?;
                let rows =
                    query.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get(1)?)))?;
                let mut names = Vec::new();
                for row in rows {
                    let (id, label) = row?;
                    if let Ok(environment_id) = EnvironmentId::new(id) {
                        names.push(Computer {
                            environment_id,
                            label,
                            address: None,
                        });
                    }
                }
                Ok::<_, Error>(names)
            })
            .await
    }

    async fn look(
        &self,
        since: Option<watch::Receiver<Option<Look>>>,
    ) -> Result<Vec<Computer>, Error> {
        let _one_scan = self.0.looking.lock().await;
        loop {
            let offers = *self.0.changed.borrow();
            if let Some(known) = self.0.last.borrow().as_ref()
                && known.complete
                && known.offers == offers
                && known.at.elapsed() < FRESH
                && since
                    .as_ref()
                    .is_none_or(|start| start.has_changed().unwrap_or(false))
            {
                return Ok(known.found.clone());
            }
            let found = self.scan(offers).await?;
            if *self.0.changed.borrow() == offers {
                self.0.last.send_replace(Some(Look {
                    at: Instant::now(),
                    offers,
                    complete: true,
                    found: found.clone(),
                }));
                return Ok(found);
            }
        }
    }

    async fn scan(&self, offers: u64) -> Result<Vec<Computer>, Error> {
        self.0.last.send_replace(Some(Look {
            at: Instant::now(),
            offers,
            complete: false,
            found: Vec::new(),
        }));
        let mut neighbours = self.0.neighbours.places();
        let mut listed = false;
        let mut names = None;
        let mut pending = std::collections::VecDeque::from(self.offered());
        let mut asked = JoinSet::new();
        let mut answered = Vec::new();
        loop {
            while asked.len() < PROBES
                && let Some(place) = pending.pop_front()
            {
                asked.spawn(
                    async move { ask(&place).await.map(|environment| (place, environment)) },
                );
            }
            tokio::select! {
                places = &mut neighbours, if !listed => {
                    listed = true;
                    if let Some(places) = places {
                        names = Some(places.iter().map(|place| place.name.clone()).collect());
                        pending.extend(places.into_iter().filter(|place| place.online));
                    }
                }
                next = asked.join_next(), if !asked.is_empty() => {
                    let Some(Ok(Some((place, environment)))) = next else { continue };
                    if *self.0.changed.borrow() != offers
                        || environment.environment_id == self.0.here
                        || place.name.strip_prefix(OFFERED).is_some_and(|id| id != environment.environment_id.as_str())
                    {
                        continue;
                    }
                    self.0.last.send_modify(|current| {
                        if let Some(look) = current {
                            look.heard(&place, &environment);
                        }
                    });
                    answered.push((place, environment));
                }
                else => break,
            }
        }
        // A computer that is reached both ways needs no app in between.
        answered.sort_by_key(|(place, _)| place.name.starts_with(OFFERED));
        let mut seen = HashSet::new();
        answered.retain(|(_, environment)| seen.insert(environment.environment_id.clone()));
        let mut found = self.remember(answered, names).await?;
        found.sort_by(|a, b| {
            (a.label.to_lowercase(), &a.environment_id)
                .cmp(&(b.label.to_lowercase(), &b.environment_id))
        });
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
                    params![
                        environment.environment_id.as_str(),
                        place.name,
                        environment.label,
                        now
                    ],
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
            let mut known =
                conn.prepare("SELECT environment_id, label, name FROM peer_computers")?;
            let known = known.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
            for row in known {
                let (id, label, name): (String, String, String) = row?;
                let Ok(environment_id) = EnvironmentId::new(id) else {
                    continue;
                };
                let gone = names.as_ref().is_some_and(|names| !names.contains(&name));
                if gone || name.starts_with(OFFERED) {
                    continue;
                }
                if found
                    .iter()
                    .all(|computer| computer.environment_id != environment_id)
                {
                    found.push(Computer {
                        environment_id,
                        label,
                        address: None,
                    });
                }
            }
            Ok::<_, Error>(found)
        };
        self.0.db.write(work).await
    }

    /// The computer with this id: where it is now, or that it does not answer. `None` when it
    /// is none of the user's computers.
    ///
    /// # Errors
    /// When the database cannot be used.
    pub async fn find(&self, id: &EnvironmentId) -> Result<Option<Computer>, Error> {
        let start = self.progress();
        // A click can arrive while a different peer is still being checked.
        let offers = *self.0.changed.borrow();
        if let Some(latest) = start.borrow().as_ref()
            && latest.offers == offers
            && latest.at.elapsed() < FRESH
            && let Some(known) = latest
                .found
                .iter()
                .find(|one| one.environment_id == *id && one.address.is_some())
        {
            return Ok(Some(known.clone()));
        }
        // A miss needs one completed scan since this lookup started. Other callers
        // waiting for the same scan share it, but a later retry can reconnect at once.
        let found = self.look(Some(start)).await?;
        if let Some(computer) = found.into_iter().find(|one| one.environment_id == *id) {
            return Ok(Some(computer));
        }
        self.withdrawn(id).await
    }

    /// A computer that an app had a way to, and may have again.
    async fn withdrawn(&self, id: &EnvironmentId) -> Result<Option<Computer>, Error> {
        let environment_id = id.clone();
        let work = move |conn: &vanish_db::rusqlite::Connection| {
            let sql = "SELECT label FROM peer_computers WHERE environment_id = ?1 AND name = ?2";
            let name = format!("{OFFERED}{environment_id}");
            let label = conn.query_row(sql, [environment_id.as_str(), &name], |row| row.get(0));
            let label: Option<String> = label.optional()?;
            Ok::<_, Error>(label.map(|label| Computer {
                environment_id,
                label,
                address: None,
            }))
        };
        self.0.db.read(work).await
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

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU16, AtomicUsize, Ordering};

    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;
    use tokio::sync::Notify;

    use super::*;

    #[derive(Default)]
    struct Counted {
        scans: AtomicUsize,
        first: Notify,
        port: AtomicU16,
    }

    impl Neighbours for Counted {
        fn places(&self) -> BoxFuture<'_, Option<Vec<Place>>> {
            Box::pin(async {
                if self.scans.fetch_add(1, Ordering::SeqCst) == 0 {
                    self.first.notified().await;
                }
                let port = self.port.load(Ordering::SeqCst);
                if port == 0 {
                    return Some(Vec::new());
                }
                Some(vec![Place {
                    name: "laptop".into(),
                    address: Address {
                        host: "127.0.0.1".into(),
                        port,
                    },
                    online: true,
                }])
            })
        }
    }

    #[tokio::test]
    async fn concurrent_misses_share_one_scan_and_a_new_lookup_can_reconnect() {
        let root = tempfile::tempdir().unwrap();
        let db = Database::open(root.path().join("peers")).unwrap();
        db.update(&[SCHEMA]).await.unwrap();
        let counted = Arc::new(Counted::default());
        let here = EnvironmentId::new("desk").unwrap();
        let id = EnvironmentId::new("laptop").unwrap();
        let directory = Directory::new(here, db, counted.clone());
        let (one, two, three, four, ()) = tokio::join!(
            biased;
            directory.find(&id),
            directory.find(&id),
            directory.find(&id),
            directory.find(&id),
            async { counted.first.notify_one() },
        );
        for result in [one, two, three, four] {
            assert_eq!(result.unwrap(), None);
        }
        assert_eq!(counted.scans.load(Ordering::SeqCst), 1);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let reply = async |withdraw: Option<Offer>| {
            let (mut socket, _) = listener.accept().await.unwrap();
            assert_ne!(socket.read(&mut [0; 1024]).await.unwrap(), 0);
            drop(withdraw);
            let body = r#"{"environmentId":"laptop","label":"Laptop"}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        };
        let probe = async |withdraw| {
            let mut found = std::pin::pin!(directory.find(&id));
            tokio::select! {
                () = reply(withdraw) => found.await.unwrap(),
                early = &mut found => panic!("expected a new probe, got {early:?}"),
            }
        };
        counted.port.store(port, Ordering::SeqCst);
        let direct = probe(None).await.unwrap();
        assert_eq!(direct.address.unwrap().port, port);
        assert_eq!(counted.scans.load(Ordering::SeqCst), 2);

        counted.port.store(0, Ordering::SeqCst);
        let offer = directory.offer(id.clone(), port);
        let found = probe(None).await.unwrap();
        assert_eq!(found.address.as_ref().unwrap().port, port);
        assert_eq!(directory.find(&id).await.unwrap(), Some(found));
        assert_eq!(counted.scans.load(Ordering::SeqCst), 3);
        drop(offer);
        let withdrawn = directory.find(&id).await.unwrap().unwrap();
        assert_eq!(withdrawn.label, "Laptop");
        assert_eq!(withdrawn.address, None);
        assert_eq!(counted.scans.load(Ordering::SeqCst), 4);

        // A tunnel can close while its reply is still on the way.
        let offer = directory.offer(id.clone(), port);
        assert_eq!(probe(Some(offer)).await, Some(withdrawn));
        assert_eq!(counted.scans.load(Ordering::SeqCst), 6);
    }
}
