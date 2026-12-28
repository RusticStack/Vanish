//! What the server does by the clock, see [`crate::clock`].

use std::collections::{BTreeSet, HashMap};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use tokio::task::JoinSet;
use tokio::time::Instant;
use vanish_contracts::{ProjectId, ServerSettings};
use vanish_core::model::SettingsSource as _;
use vanish_machine::PowerState;
use vanish_providers::autoupdate::{AutoUpdates, Held, Quiet};
use vanish_providers::registry::Providers;

use super::records::{Records, project_settings};
use super::source::{ProjectPull, Source};
use crate::awake;
use crate::background::{Activity, Background};
use crate::clock::{Job, Jobs};
use crate::rpc::blocking;

const PULLS_AT_ONCE: usize = 4;
/// Projects nobody pushes to are asked less and less often, up to this.
const QUIET_PULL: Duration = Duration::from_secs(5 * 60);
/// While nobody uses Vanish.
const PULL_ALONE: Duration = Duration::from_secs(30 * 60);
const FAILED_PULL: Duration = Duration::from_secs(30);
const LONGEST_WAIT: Duration = Duration::from_secs(15 * 60);
/// Keeps huge repositories from being busy all the time.
const REST_FACTOR: u32 = 4;

pub(crate) struct Upkeep {
    resources: vanish_machine::HostResources,
    records: Records,
    background: Arc<Background>,
    source: Arc<Source>,
    providers: Providers,
    /// Nothing on development servers, which must leave the programs alone.
    updates: Option<AutoUpdates>,
    pulls: Mutex<Pulls>,
}

/// Says when no agent of the user works.
pub(crate) struct NobodyWorks(pub(crate) Records);

impl Quiet for NobodyWorks {
    fn quiet<'a>(&'a self) -> Pin<Box<dyn Future<Output = Option<Held>> + Send + 'a>> {
        Box::pin(async {
            let settings = self.0.settings.settings();
            if !(settings.auto_update_providers && settings.enable_provider_update_checks) {
                return None;
            }
            let works = self.0.store.read(awake::needs_programs).await;
            if works.unwrap_or(true) {
                return None;
            }
            let home = self.0.home.clone();
            let alone = blocking(move || awake::nobody_works(&home)).await?;
            Some(Box::new(alone) as Held)
        })
    }
}

/// Which projects are pulled automatically, as the settings say it.
type Wanted = (bool, BTreeSet<(ProjectId, bool)>);

fn wanted(settings: &ServerSettings) -> Option<(Wanted, Duration)> {
    let interval = Activity::of(settings).git_fetch_interval;
    if interval.is_zero() {
        return None;
    }
    let own: BTreeSet<_> = settings
        .project_settings_overrides
        .iter()
        .filter_map(|(id, project)| Some((id.clone(), project.default_auto_pull?)))
        .collect();
    let any = settings.default_auto_pull || own.iter().any(|(_, on)| *on);
    any.then_some(((settings.default_auto_pull, own), interval))
}

/// The projects that are pulled automatically, and when each was.
#[derive(Default)]
struct Pulls {
    /// The settings the projects were last looked up with, and when that was.
    looked_up: Option<(Wanted, Instant)>,
    roots: HashMap<String, Root>,
}

/// The checkout of a project after it was looked at.
#[derive(Debug, Clone, PartialEq)]
struct Root {
    ended: Instant,
    /// Keep the backoff, so changing the interval takes effect before the next fetch.
    quiet: u32,
    /// Not sooner than this, whoever is there.
    rest: Duration,
    failures: u32,
}

impl Root {
    fn after(
        known: Option<&Self>,
        took: Duration,
        pull: Option<ProjectPull>,
        ended: Instant,
    ) -> Self {
        let failed = matches!(pull, None | Some(ProjectPull::NoRepository));
        let failures = if failed {
            known.map_or(0, |root| root.failures) + 1
        } else {
            0
        };
        let quiet = match known {
            Some(root) if pull != Some(ProjectPull::Pulled) => (root.quiet + 1).min(31),
            _ => 0,
        };
        let mut rest = took.saturating_mul(REST_FACTOR).min(LONGEST_WAIT);
        if failed {
            let doubled = FAILED_PULL.saturating_mul(1 << (failures - 1).min(10));
            rest = rest.max(doubled.min(LONGEST_WAIT));
        }
        Self {
            ended,
            quiet,
            rest,
            failures,
        }
    }

    fn due(&self, interval: Duration, somebody_is_here: bool) -> Option<Instant> {
        let pace = if somebody_is_here {
            interval.saturating_mul(1 << self.quiet).min(QUIET_PULL)
        } else {
            PULL_ALONE
        };
        self.ended.checked_add(interval.max(pace).max(self.rest))
    }
}

impl Pulls {
    fn next(&self, settings: &ServerSettings, somebody_is_here: bool) -> Option<Instant> {
        let (wanted, interval) = wanted(settings)?;
        let looked_up = match &self.looked_up {
            Some((known, at)) if *known == wanted => *at,
            _ => return Some(Instant::now()),
        };
        // A project can have been added since.
        let pace = if somebody_is_here {
            QUIET_PULL
        } else {
            PULL_ALONE
        };
        let look_up = looked_up.checked_add(interval.max(pace));
        let roots = self
            .roots
            .values()
            .filter_map(|root| root.due(interval, somebody_is_here));
        roots.chain(look_up).min()
    }
}

impl Upkeep {
    pub(crate) fn new(
        resources: vanish_machine::HostResources,
        records: Records,
        background: Arc<Background>,
        source: Arc<Source>,
        providers: Providers,
        updates: Option<AutoUpdates>,
    ) -> Self {
        Self {
            resources,
            records,
            background,
            source,
            providers,
            updates,
            pulls: Mutex::default(),
        }
    }

    fn pulls(&self) -> MutexGuard<'_, Pulls> {
        self.pulls.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn pull(&self, somebody_is_here: bool) {
        let settings = self.records.settings.settings();
        let Some((wanted, interval)) = wanted(&settings) else {
            return;
        };
        let projects = match self.records.projects().await {
            Ok(projects) => projects,
            Err(error) => {
                tracing::warn!(%error, "could not read which projects to pull");
                Vec::new()
            }
        };
        let roots: BTreeSet<String> = projects
            .into_iter()
            .filter(|project| {
                project_settings(&settings, &project.project_id)
                    .and_then(|own| own.default_auto_pull)
                    .unwrap_or(settings.default_auto_pull)
            })
            .map(|project| project.workspace_root)
            .collect();
        let now = Instant::now();
        let due: Vec<String> = {
            let mut pulls = self.pulls();
            pulls.looked_up = Some((wanted, now));
            pulls.roots.retain(|root, _| roots.contains(root));
            let is_due = |root: &String| {
                let known = pulls.roots.get(root);
                known.is_none_or(|known| {
                    known
                        .due(interval, somebody_is_here)
                        .is_some_and(|at| at <= now)
                })
            };
            roots.into_iter().filter(is_due).collect()
        };
        let mut due = due.into_iter();
        let mut running = JoinSet::new();
        loop {
            while running.len() < PULLS_AT_ONCE
                && let Some(root) = due.next()
            {
                // Who watches a status has it fetched, and pulled, already.
                let is_watched = self.background.wants_git_status(&settings, &root);
                let source = Arc::clone(&self.source);
                running.spawn(async move {
                    let began = Instant::now();
                    let pull = if is_watched {
                        Ok(ProjectPull::NotNeeded)
                    } else {
                        source.pull_project(&root).await
                    };
                    (root, pull, began.elapsed())
                });
            }
            let Some(done) = running.join_next().await else {
                break;
            };
            match done {
                Ok((root, pull, took)) => {
                    let pull = pull
                        .inspect_err(
                            |error| tracing::warn!(%error, root, "could not pull a project"),
                        )
                        .ok();
                    let mut pulls = self.pulls();
                    let known = pulls.roots.get(&root);
                    let state = Root::after(known, took, pull, Instant::now());
                    pulls.roots.insert(root, state);
                }
                Err(error) => tracing::error!(%error, "pulling a project broke off"),
            }
        }
    }
}

impl Jobs for Upkeep {
    async fn background_busy(&self) -> bool {
        self.resources.background_busy().await
    }

    fn settings(&self) -> Arc<ServerSettings> {
        self.records.settings.settings()
    }

    async fn power(&self) -> PowerState {
        let background = Arc::clone(&self.background);
        blocking(move || background.computer()).await
    }

    fn can_update(&self) -> bool {
        self.updates.is_some()
    }

    fn next_pull(&self, settings: &ServerSettings, somebody_is_here: bool) -> Option<Instant> {
        self.pulls().next(settings, somebody_is_here)
    }

    async fn run(&self, job: Job, somebody_is_here: bool) {
        match job {
            Job::Accounts => self.providers.check_on_time().await,
            Job::Updates => {
                if let Some(updates) = &self.updates {
                    updates.run(SystemTime::now()).await;
                }
            }
            Job::Pulls => self.pull(somebody_is_here).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    #[tokio::test(start_paused = true)]
    async fn a_quiet_project_is_asked_less_and_less_often() {
        let interval = 30 * SECOND;
        let mut root = None;
        let mut waits = Vec::new();
        let mut look = |took, pull, is_here| {
            let now = Instant::now();
            let next = Root::after(root.as_ref(), took, pull, now);
            waits.push((next.due(interval, is_here).unwrap() - now).as_secs());
            root = Some(next);
        };
        for _ in 0..6 {
            look(SECOND, Some(ProjectPull::NotNeeded), true);
        }
        look(SECOND, Some(ProjectPull::NotNeeded), false);
        look(SECOND, Some(ProjectPull::Pulled), true);
        look(100 * SECOND, Some(ProjectPull::Pulled), true);
        assert_eq!(waits, [30, 60, 120, 240, 300, 300, 1800, 30, 400]);
        let mut root = None;
        let mut waits = Vec::new();
        for _ in 0..7 {
            let now = Instant::now();
            let next = Root::after(root.as_ref(), SECOND, None, now);
            waits.push((next.due(interval, true).unwrap() - now).as_secs());
            root = Some(next);
        }
        assert_eq!(waits, [30, 60, 120, 240, 480, 900, 900]);
    }

    #[tokio::test(start_paused = true)]
    async fn changing_the_interval_reschedules_existing_checkouts_and_lookups() {
        let settings = |millis| {
            serde_json::from_value::<ServerSettings>(json!({
                "defaultAutoPull": true,
                "backgroundActivity": {
                    "profile": "custom",
                    "overrides": {"automaticGitFetchInterval": millis},
                },
            }))
            .unwrap()
        };
        let now = Instant::now();
        let mut pulls = Pulls {
            looked_up: wanted(&settings(30_000)).map(|(wanted, _)| (wanted, now)),
            ..Pulls::default()
        };
        let root = Root::after(None, SECOND, Some(ProjectPull::Pulled), now);
        pulls.roots.insert("checkout".into(), root);
        assert_eq!(pulls.next(&settings(30_000), true), Some(now + 30 * SECOND));
        assert_eq!(
            pulls.next(&settings(3_600_000), true),
            Some(now + 3600 * SECOND)
        );
        assert_eq!(
            pulls.next(&settings(3_600_000), false),
            Some(now + 3600 * SECOND)
        );
        assert_eq!(pulls.next(&settings(0), true), None);
        assert_eq!(pulls.next(&settings(15_000), true), Some(now + 15 * SECOND));
    }

    #[tokio::test(start_paused = true)]
    async fn zero_interval_disables_even_the_first_lookup_and_pull() {
        for enabled in [false, true] {
            for activity in [
                json!({"profile": "battery-saver"}),
                json!({"profile": "custom", "overrides": {"automaticGitFetchInterval": 0}}),
            ] {
                let mut settings: ServerSettings = serde_json::from_value(json!({
                    "backgroundActivity": activity,
                    "defaultAutoPull": enabled,
                }))
                .unwrap();
                let pulls = Pulls::default();
                assert_eq!(pulls.next(&settings, false), None);
                assert_eq!(pulls.next(&settings, true), None);
                assert_eq!(wanted(&settings), None, "a queued job must also stop");
                settings.background_activity = Default::default();
                assert_eq!(pulls.next(&settings, true).is_some(), enabled);
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn projects_are_looked_up_only_with_the_setting_on() {
        let settings = |value| serde_json::from_value::<ServerSettings>(value).unwrap();
        let mut pulls = Pulls::default();
        assert_eq!(pulls.next(&settings(json!({})), true), None);
        let off = json!({ "projectSettingsOverrides": { "a": { "defaultAutoPull": false } } });
        assert_eq!(pulls.next(&settings(off), true), None);
        let on =
            settings(json!({ "projectSettingsOverrides": { "a": { "defaultAutoPull": true } } }));
        let now = Instant::now();
        assert_eq!(pulls.next(&on, true), Some(now), "the start has a look");
        pulls.looked_up = wanted(&on).map(|(wanted, _)| (wanted, now));
        assert_eq!(pulls.next(&on, true), Some(now + QUIET_PULL));
        assert_eq!(pulls.next(&on, false), Some(now + PULL_ALONE));
        let all = settings(json!({ "defaultAutoPull": true }));
        assert_eq!(
            pulls.next(&all, false),
            Some(now),
            "another choice of projects"
        );
        let mut saving = on.clone();
        saving.background_activity.profile =
            vanish_contracts::BackgroundActivityProfileSelection::BatterySaver;
        assert_eq!(
            Pulls::default().next(&saving, true),
            None,
            "no initial lookup"
        );
        assert_eq!(pulls.next(&saving, true), None, "no later lookup either");
    }
}
