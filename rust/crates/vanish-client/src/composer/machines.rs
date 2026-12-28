//! The machines a new chat can start on.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tokio::task::JoinSet;
use tokio::time::{Instant, timeout_at};
use vanish_contracts::{HostResourcesSnapshot, ServerProvider, ServerProviderAuthStatus, methods};

use super::models::{
    Selection, default_runtime_mode, default_selection, is_enabled, provider, provider_problem,
};
use super::wire::{Reply, call, run};
use crate::{Client, Id, Phase, ServerKey, ServerSnapshot, SyncStatus};

/// A machine that does not say in this time how busy it is, is not chosen.
const ANSWERS_WITHIN: Duration = Duration::from_secs(5);
/// Allow cold CPU readings (200 ms) to compete with warm readings.
const COMPARISON_WINDOW: Duration = Duration::from_millis(450);
const ASK_AT_ONCE: usize = 8;
const GIB: u64 = 1024 * 1024 * 1024;
/// The share of a machine the user set none for.
const USUAL_SHARE: u8 = 50;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    pub server: ServerKey,
    pub label: String,
    pub connected: bool,
    /// The same repository on that machine.
    pub project: Option<Id>,
}

fn repository<'a>(server: &'a ServerSnapshot, project: &str) -> Option<&'a str> {
    let identity = server
        .chats
        .projects
        .get(project)?
        .repository_identity
        .as_ref()?;
    Some(identity.as_ref()?.canonical_key.as_str())
}

/// Every machine, with where it has the project of the new chat.
#[must_use]
pub fn machines(
    servers: &[Arc<ServerSnapshot>],
    here: &ServerKey,
    project: Option<&Id>,
) -> Vec<Machine> {
    let wanted = project.and_then(|project| {
        let server = servers.iter().find(|server| server.key == *here)?;
        repository(server, project)
    });
    servers
        .iter()
        .map(|server| {
            let project = if server.key == *here {
                project.cloned()
            } else {
                wanted.and_then(|wanted| {
                    let mut ids = server
                        .chats
                        .projects
                        .keys()
                        .filter(|id| repository(server, id) == Some(wanted));
                    let found = ids.next()?;
                    ids.next().is_none().then(|| found.clone())
                })
            };
            Machine {
                server: server.key.clone(),
                label: server.label.clone(),
                connected: server.connection.phase == Phase::Connected,
                project,
            }
        })
        .collect()
}

/// WSL shares physical resources with its Windows host. It still has its own limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    pub host: ServerKey,
    pub share: u8,
}

struct Choice {
    here: ServerKey,
    project: Id,
    selection: Selection,
    shares: HashMap<ServerKey, Placement>,
}

fn same_account(source: &ServerProvider, other: &ServerProvider) -> bool {
    let a = &source.auth;
    let b = &other.auth;
    source.driver == other.driver
        && a.status == ServerProviderAuthStatus::Authenticated
        && b.status == ServerProviderAuthStatus::Authenticated
        && a.email
            .as_deref()
            .zip(b.email.as_deref())
            .is_some_and(|(a, b)| !a.trim().is_empty() && a.trim().eq_ignore_ascii_case(b.trim()))
        && a.workspace_id == b.workspace_id
        && a.endpoint == b.endpoint
        && a.endpoint_unknown != Some(true)
        && b.endpoint_unknown != Some(true)
}

impl Choice {
    fn host<'a>(&'a self, key: &'a ServerKey) -> &'a ServerKey {
        self.shares.get(key).map_or(key, |place| &place.host)
    }

    fn share(&self, key: &ServerKey) -> u8 {
        self.shares
            .get(key)
            .map_or(USUAL_SHARE, |place| place.share)
    }

    /// The new composer opens with the defaults of the other project. Moving automatically
    /// must never switch accounts, lose model options or grant different permissions.
    fn accepts(&self, source: &ServerSnapshot, server: &ServerSnapshot, project: &Id) -> bool {
        if server.connection.phase != Phase::Connected
            || server.chats.status != SyncStatus::Live
            || self.share(&server.key) == 0
        {
            return false;
        }
        let (Some(from), Some(config), Some(target)) = (
            source.config.as_deref(),
            server.config.as_deref(),
            server.chats.projects.get(project),
        ) else {
            return false;
        };
        let instance = &self.selection.instance;
        let (Some(own), Some(account)) = (provider(from, instance), provider(config, instance))
        else {
            return false;
        };
        if !is_enabled(config, Some(project), account)
            || provider_problem(account).is_some()
            || !account
                .models
                .iter()
                .any(|model| model.slug == self.selection.model)
        {
            return false;
        }
        server.key == self.here
            || (same_account(own, account)
                && default_runtime_mode(from, Some(&self.project))
                    == default_runtime_mode(config, Some(project))
                && default_selection(config, Some(target), &server.chats.threads, None).as_ref()
                    == Some(&self.selection))
    }

    fn candidates(&self, servers: &[Arc<ServerSnapshot>]) -> Vec<Machine> {
        let Some(source) = servers.iter().find(|s| {
            s.key == self.here
                && s.chats.status == SyncStatus::Live
                && s.connection.phase == Phase::Connected
        }) else {
            return Vec::new();
        };
        machines(servers, &self.here, Some(&self.project))
            .into_iter()
            .zip(servers)
            .filter_map(|(place, server)| {
                self.accepts(source, server, place.project.as_ref()?)
                    .then_some(place)
            })
            .collect()
    }
}

/// A fractional reading alone can make a tiny machine look almost empty.
fn room(resources: &HostResourcesSnapshot, now: i64) -> Option<f64> {
    let age = now.saturating_sub(i64::try_from(resources.sampled_at).ok()?);
    let free = resources.available_memory_bytes;
    let total = resources.total_memory_bytes;
    let busy = resources.cpu_utilization?;
    if !(-1_000..=7_000).contains(&age)
        || free < GIB
        || free > total
        || !(0.0..0.95).contains(&busy)
    {
        return None;
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "comparing memory shares and processor counts"
    )]
    let (memory, reserve, processors) = (
        free as f64 / total as f64,
        free.min(8 * GIB) as f64 / (8 * GIB) as f64,
        resources.cpu_count as f64,
    );
    (memory > 0.05 && processors > 0.0).then_some(processors * (1.0 - busy) * memory * reserve)
}

fn score(
    key: &ServerKey,
    placement: &Choice,
    samples: &HashMap<ServerKey, f64>,
    running: &HashMap<ServerKey, u32>,
) -> Option<f64> {
    let host = placement.host(key);
    let headroom = samples.get(key)?.min(*samples.get(host)?);
    let already = f64::from(running.get(host).copied().unwrap_or_default());
    let weight = f64::from(placement.share(key));
    (weight > 0.0).then_some(weight * headroom / (1.0 + already))
}

fn unchanged(before: &ServerSnapshot, after: &ServerSnapshot, project: &str) -> bool {
    before.connection.generation == after.connection.generation
        && before
            .config
            .as_ref()
            .map(|c| &c.environment.environment_id)
            == after.config.as_ref().map(|c| &c.environment.environment_id)
        && repository(before, project) == repository(after, project)
}

async fn pick<'a, F: Future<Output = Option<f64>> + 'static>(
    choice: &Choice,
    before: &[Arc<ServerSnapshot>],
    places: &'a [Machine],
    ask: impl Fn(ServerKey, i64) -> F,
) -> Option<&'a Machine> {
    let mut running = HashMap::<ServerKey, u32>::new();
    for server in before {
        let count = server
            .chats
            .threads
            .values()
            .filter(|row| row.active_run_id.is_some())
            .count();
        let working = running.entry(choice.host(&server.key).clone()).or_default();
        *working = working.saturating_add(u32::try_from(count).unwrap_or(u32::MAX));
    }
    let wanted = places
        .iter()
        .flat_map(|p| [&p.server, choice.host(&p.server)])
        .collect::<BTreeSet<_>>();
    let mut waiting = before
        .iter()
        .filter(|s| wanted.contains(&s.key) && s.connection.phase == Phase::Connected);
    let mut asked = JoinSet::new();
    let mut deadline = Instant::now() + ANSWERS_WITHIN;
    let mut samples = HashMap::new();
    let mut best: Option<(f64, &Machine)> = None;
    loop {
        while asked.len() < ASK_AT_ONCE
            && let Some(server) = waiting.next()
        {
            let key = server.key.clone();
            let offset = server.clock_ahead;
            let measure = ask(key.clone(), offset);
            asked.spawn_local(async move { Some((key, measure.await?)) });
        }
        let Ok(Some(answer)) = timeout_at(deadline, asked.join_next()).await else {
            break;
        };
        let Ok(Some((server, available))) = answer else {
            continue;
        };
        samples.insert(server, available);
        for place in places {
            let Some(rank) = score(&place.server, choice, &samples, &running) else {
                continue;
            };
            if best.is_none() {
                deadline = deadline.min(Instant::now() + COMPARISON_WINDOW);
            }
            if best.is_none_or(|(top, current)| {
                rank > top
                    || (rank.total_cmp(&top).is_eq()
                        && (place.server == choice.here
                            || (current.server != choice.here && place.server < current.server)))
            }) {
                best = Some((rank, place));
            }
        }
    }
    drop(asked);

    best.map(|(_, place)| place)
}

/// Only called for untouched new chats, which have nothing to upload.
pub fn least_busy(
    client: &Client,
    here: ServerKey,
    project: Id,
    selection: Selection,
    shares: HashMap<ServerKey, Placement>,
) -> Reply<Option<ServerKey>> {
    let choice = Choice {
        here,
        project,
        selection,
        shares,
    };
    run(client, move |core| async move {
        let snapshots = || {
            core.shared
                .read(|p| p.servers.values().cloned().collect::<Vec<_>>())
        };
        let before = snapshots();
        let places = choice.candidates(&before);
        if !places.iter().any(|place| place.server != choice.here) {
            return Ok(None);
        }
        let chosen = pick(&choice, &before, &places, |key, offset| {
            let client = core.clone();
            async move {
                let input = json!({"placementOnly": true});
                let reading = call::<methods::ServerGetHostResources>(&client, &key, &input, false)
                    .await
                    .ok()?;
                let now = crate::time::now().epoch_millis().saturating_add(offset);
                room(&reading, now)
            }
        })
        .await;
        let Some(chosen) = chosen else {
            return Ok(None);
        };
        let after = snapshots();
        let unchanged_host = |key: &ServerKey, project: &str| {
            let first = before.iter().find(|server| server.key == *key);
            let last = after.iter().find(|server| server.key == *key);
            first
                .zip(last)
                .is_some_and(|(a, b)| unchanged(a, b, project))
        };
        let valid = unchanged_host(&choice.here, &choice.project)
            && chosen
                .project
                .as_ref()
                .is_some_and(|project| unchanged_host(&chosen.server, project))
            && choice.candidates(&after).contains(chosen);
        Ok(valid.then(|| chosen.server.clone()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places() -> (Choice, Vec<Arc<ServerSnapshot>>) {
        use crate::sidebar::sample::{home, with_projects};
        let identity = json!({ "repositoryIdentity": {
            "canonicalKey": "github.com/acme/demo",
            "locator": { "source": "git-remote", "remoteName": "origin", "remoteUrl": "https://github.com/acme/demo" }
        } });
        let home = with_projects(home(&[]), &[("demo", identity.clone())]);
        let mut fast = with_projects(home.clone(), &[("copy", identity.clone())]);
        fast.key = ServerKey::new("fast");
        let mut slow = fast.clone();
        slow.key = ServerKey::new("slow");
        let mut ambiguous = with_projects(
            home.clone(),
            &[("one", identity.clone()), ("two", identity)],
        );
        ambiguous.key = ServerKey::new("ambiguous");
        let choice = Choice {
            here: home.key.clone(),
            project: "demo".into(),
            selection: Selection::default(),
            shares: HashMap::new(),
        };
        (
            choice,
            vec![home.into(), fast.into(), slow.into(), ambiguous.into()],
        )
    }

    #[tokio::test(start_paused = true)]
    async fn ambiguity_is_not_a_choice_and_one_silent_route_cannot_delay_the_others() {
        let (choice, before) = places();
        let routes = machines(&before, &choice.here, Some(&choice.project));
        assert_eq!(routes[3].project, None);
        let start = Instant::now();
        let ask = |key: ServerKey, _| async move {
            match key.as_str() {
                "slow" => std::future::pending().await,
                "fast" => Some(8.0),
                _ => Some(1.0),
            }
        };
        let chosen = tokio::task::LocalSet::new()
            .run_until(pick(&choice, &before, &routes[..3], ask))
            .await
            .unwrap();
        assert_eq!(chosen.server.as_str(), "fast");
        assert_eq!(start.elapsed(), COMPARISON_WINDOW);
        let mut replaced = (*before[1]).clone();
        replaced.connection.generation += 1;
        assert!(!unchanged(&before[1], &replaced, "copy"));
    }

    #[test]
    fn matching_instance_names_do_not_replace_account_checks() {
        let config: crate::ServerConfig =
            serde_json::from_str(include_str!("../../tests/fixtures/server-config.json")).unwrap();
        let mut own = config.providers[0].clone();
        own.auth.status = ServerProviderAuthStatus::Authenticated;
        own.auth.email = Some("one@example.test".into());
        let mut target = own.clone();
        assert!(same_account(&own, &target));
        target.auth.workspace_id = Some("different".into());
        assert!(!same_account(&own, &target));
        target.auth = own.auth.clone();
        target.auth.email = None;
        assert!(!same_account(&own, &target));
        target.auth.email = Some("other@example.test".into());
        assert!(!same_account(&own, &target));
    }

    fn machine(busy: f64, free: u64) -> HostResourcesSnapshot {
        HostResourcesSnapshot {
            sampled_at: 20_000,
            cpu_utilization: Some(busy),
            cpu_count: 8,
            available_memory_bytes: free,
            total_memory_bytes: 32 * GIB,
            disk_free_bytes: None,
            disk_total_bytes: None,
            disks: None,
        }
    }

    #[test]
    fn ignore_stale_unknown_busy_and_full_even_if_the_free_fraction_looks_good() {
        let mut small = machine(0.1, GIB / 2);
        small.total_memory_bytes = GIB;
        assert_eq!(room(&small, 20_000), None);
        assert_eq!(room(&machine(0.96, 16 * GIB), 20_000), None);
        assert_eq!(room(&machine(0.1, GIB), 20_000), None);
        let mut fresh = machine(0.1, 16 * GIB);
        assert_eq!(room(&fresh, 28_000), None);
        assert_eq!(room(&fresh, 15_000), None);
        assert!(room(&fresh, 25_000) > room(&machine(0.5, 16 * GIB), 25_000));
        fresh.cpu_utilization = None;
        assert_eq!(room(&fresh, 20_000), None);
    }

    #[test]
    fn a_guest_needs_headroom_on_its_host_and_shares_its_work() {
        let local = ServerKey::new("local");
        let wsl = ServerKey::new("debian");
        let other = ServerKey::new("workstation");
        let mut choice = Choice {
            here: local.clone(),
            project: "project".into(),
            selection: Selection::default(),
            shares: HashMap::from([(
                wsl.clone(),
                Placement {
                    host: local.clone(),
                    share: 100,
                },
            )]),
        };
        let mut samples = HashMap::from([(wsl.clone(), 32.0), (other.clone(), 6.0)]);
        let mut work = HashMap::new();
        assert_eq!(score(&wsl, &choice, &samples, &work), None);
        samples.insert(local.clone(), 4.0);
        assert!(score(&wsl, &choice, &samples, &work) > score(&other, &choice, &samples, &work));
        work.insert(local, 1);
        assert!(score(&wsl, &choice, &samples, &work) < score(&other, &choice, &samples, &work));
        choice.shares.get_mut(&wsl).unwrap().share = 0;
        assert_eq!(score(&wsl, &choice, &samples, &work), None);
    }
}
