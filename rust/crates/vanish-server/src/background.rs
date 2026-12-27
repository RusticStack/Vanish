//! Which background work is worth doing now: somebody has to be looking, and the computer must not
//! be locked or save power, as far as the user wants that.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::{Notify, watch};
use tokio::time::Instant;
use vanish_contracts::{
    BackgroundActivityProfile as Profile, BackgroundActivityProfileSelection as Selection,
    BackgroundBooleanState, BackgroundScope, ClientActivityReportInput, ServerSettings,
};
use vanish_core::model::AtComputer;
use vanish_machine::PowerState;

use crate::host::records::now as clock;

const DEFAULT_LEASE: f64 = 45_000.0;
const LEASES_PER_CONNECTION: usize = 16;
/// Whoever did not use the window in front for this long has left the computer.
const UNUSED: Duration = Duration::from_secs(120);

/// What a window said about itself, until it expires.
struct Lease {
    foreground: bool,
    low_power: bool,
    /// In front of somebody at a computer until then.
    used_until: Option<Instant>,
    scopes: Vec<BackgroundScope>,
    updated: Instant,
    expires: Instant,
}

/// The windows that are open, by connection and client id.
pub(crate) struct Background {
    leases: Mutex<HashMap<(String, String), Lease>>,
    arrived: Notify,
    at_computer: watch::Sender<AtComputer>,
    computer: Box<dyn Fn() -> PowerState + Send + Sync>,
}

/// On a computer that is neither locked nor saves power.
impl Default for Background {
    fn default() -> Self {
        Self::new(PowerState::default)
    }
}

struct Preset {
    fetch: Duration,
    provider_check: Duration,
    pause_when_client_low_power: bool,
    pause_when_saving_power: bool,
    pause_on_battery: bool,
}

fn preset(profile: Profile) -> Preset {
    match profile {
        Profile::Performance => Preset {
            fetch: Duration::from_secs(15),
            provider_check: Duration::from_secs(60),
            pause_when_client_low_power: false,
            pause_when_saving_power: false,
            pause_on_battery: false,
        },
        Profile::Balanced => Preset {
            fetch: Duration::from_secs(30),
            provider_check: Duration::from_secs(5 * 60),
            pause_when_client_low_power: true,
            pause_when_saving_power: true,
            pause_on_battery: false,
        },
        Profile::BatterySaver => Preset {
            fetch: Duration::ZERO,
            provider_check: Duration::from_secs(15 * 60),
            pause_when_client_low_power: true,
            pause_when_saving_power: true,
            pause_on_battery: true,
        },
    }
}

/// The part of the background settings that something here uses.
pub(crate) struct Activity {
    pub(crate) always_when_open: bool,
    /// Zero for never.
    pub(crate) git_fetch_interval: Duration,
    /// Between two checks of the accounts. Zero for never.
    pub(crate) provider_check_interval: Duration,
    pause_when_client_low_power: bool,
    pause_when_locked: bool,
    pause_when_saving_power: bool,
    pause_on_battery: bool,
}

impl Activity {
    pub(crate) fn of(settings: &ServerSettings) -> Self {
        let chosen = &settings.background_activity;
        let profile = match chosen.profile {
            Selection::Balanced => Profile::Balanced,
            Selection::Performance => Profile::Performance,
            Selection::BatterySaver => Profile::BatterySaver,
            Selection::Custom => chosen.base_profile.unwrap_or(Profile::Balanced),
        };
        let preset = preset(profile);
        let overrides = (chosen.profile == Selection::Custom).then_some(&chosen.overrides);
        Self {
            always_when_open: profile == Profile::Performance,
            git_fetch_interval: overrides
                .and_then(|set| set.automatic_git_fetch_interval)
                .map_or(preset.fetch, |interval| interval.as_duration()),
            provider_check_interval: overrides
                .and_then(|set| set.provider_health_refresh_interval)
                .map_or(preset.provider_check, |interval| interval.as_duration()),
            pause_when_client_low_power: overrides
                .and_then(|set| set.pause_when_client_low_power)
                .unwrap_or(preset.pause_when_client_low_power),
            pause_when_locked: overrides
                .and_then(|set| set.pause_when_host_locked)
                .unwrap_or(true),
            pause_when_saving_power: overrides
                .and_then(|set| set.pause_when_host_low_power)
                .unwrap_or(preset.pause_when_saving_power),
            pause_on_battery: overrides
                .and_then(|set| set.pause_when_on_battery)
                .unwrap_or(preset.pause_on_battery),
        }
    }

    /// Whether work that can wait should, to save power.
    pub(crate) fn saves_power(&self, computer: PowerState) -> bool {
        (self.pause_when_saving_power && computer.saves_power)
            || (self.pause_on_battery && computer.on_battery)
    }

    /// Whether work for somebody at the computer should wait.
    pub(crate) fn pauses(&self, computer: PowerState) -> bool {
        self.saves_power(computer) || (self.pause_when_locked && computer.locked)
    }
}

impl Background {
    pub(crate) fn new(computer: impl Fn() -> PowerState + Send + Sync + 'static) -> Self {
        Self {
            leases: Mutex::default(),
            arrived: Notify::new(),
            at_computer: watch::Sender::default(),
            computer: Box::new(computer),
        }
    }

    pub(crate) fn computer(&self) -> PowerState {
        (self.computer)()
    }

    fn leases(&self) -> MutexGuard<'_, HashMap<(String, String), Lease>> {
        self.leases.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn report(&self, connection: &str, input: ClientActivityReportInput) {
        let now = Instant::now();
        let millis = input
            .ttl_ms
            .unwrap_or(DEFAULT_LEASE)
            .clamp(1_000.0, 120_000.0);
        let idle = input
            .idle_ms
            .and_then(|idle| Duration::try_from_secs_f64(idle / 1000.0).ok());
        let is_in_front = input.visible && input.focused;
        let lease = Lease {
            used_until: idle
                .filter(|_| is_in_front)
                .and_then(|idle| Some(now + UNUSED.checked_sub(idle)?)),
            foreground: input.visible && (input.focused || input.recently_interacted),
            low_power: input.low_power_mode == Some(BackgroundBooleanState::True),
            scopes: input.scopes,
            updated: now,
            expires: now + Duration::from_secs_f64(millis / 1000.0),
        };
        let mut leases = self.leases();
        leases.retain(|_, lease| lease.expires > now);
        // Whether a window counts depends on the settings, so each way to count is told apart.
        let ways = |lease: &Lease| {
            let (foreground, awake) = (lease.foreground, !lease.low_power);
            [true, foreground, awake, foreground && awake]
        };
        let is_new =
            |way: usize| ways(&lease)[way] && !leases.values().any(|known| ways(known)[way]);
        if (0..4).any(is_new) {
            self.arrived.notify_one();
        }
        let key = (connection.to_owned(), input.client_id);
        if !leases.contains_key(&key) {
            let mut own: Vec<_> = leases
                .iter()
                .filter(|((of, _), _)| of == connection)
                .map(|(key, lease)| (lease.updated, key.clone()))
                .collect();
            if own.len() >= LEASES_PER_CONNECTION {
                own.sort();
                leases.remove(&own[0].1);
            }
        }
        leases.insert(key, lease);
        self.say_who_is_there(&leases, idle);
    }

    pub(crate) fn forget(&self, connection: &str) {
        let mut leases = self.leases();
        leases.retain(|(of, _), _| of != connection);
        self.say_who_is_there(&leases, None);
    }

    /// Whether the user is at a computer with Vanish in front, for what a phone need not say then.
    pub(crate) fn at_computer(&self) -> watch::Receiver<AtComputer> {
        self.at_computer.subscribe()
    }

    /// `idle` is how long ago the window that reports was used.
    fn say_who_is_there(&self, leases: &HashMap<(String, String), Lease>, idle: Option<Duration>) {
        let until = leases.values().filter_map(|lease| lease.used_until).max();
        let used = idle.and_then(|idle| {
            let idle = i64::try_from(idle.as_millis()).ok()?;
            Some(clock().epoch_millis() - idle)
        });
        self.at_computer.send_if_modified(|known| {
            let used = used.unwrap_or(known.used).max(known.used);
            let next = AtComputer { until, used };
            std::mem::replace(known, next) != next
        });
    }

    fn any(&self, settings: &ServerSettings, wants: impl Fn(&BackgroundScope) -> bool) -> bool {
        let activity = Activity::of(settings);
        let now = Instant::now();
        let is_wanted = self.leases().values().any(|lease| {
            lease.expires > now
                && !(activity.pause_when_client_low_power && lease.low_power)
                && (activity.always_when_open || lease.foreground)
                && lease.scopes.iter().any(&wants)
        });
        is_wanted && !activity.pauses(self.computer())
    }

    /// Whether somebody looks at the Git status of `cwd`.
    pub(crate) fn wants_git_status(&self, settings: &ServerSettings, cwd: &str) -> bool {
        self.any(
            settings,
            |scope| matches!(scope, BackgroundScope::VcsStatus(scope) if scope.cwd == cwd),
        )
    }

    /// Whether anybody uses a client, so that its accounts and projects should be kept current. Who
    /// asks looks at the computer too.
    pub(crate) fn somebody_is_here(&self, settings: &ServerSettings) -> bool {
        let activity = Activity::of(settings);
        let now = Instant::now();
        self.leases().values().any(|lease| {
            lease.expires > now
                && !(activity.pause_when_client_low_power && lease.low_power)
                && (activity.always_when_open || lease.foreground)
        })
    }

    /// Ends when somebody opened a client or came back to it. For one waiting task.
    pub(crate) async fn somebody_arrives(&self) {
        self.arrived.notified().await;
    }

    /// Whether any window is in front of somebody, on a computer that may work for it.
    pub(crate) fn somebody_looks(&self, settings: &ServerSettings) -> bool {
        let activity = Activity::of(settings);
        let now = Instant::now();
        let is_seen = self.leases().values().any(|lease| {
            lease.expires > now
                && lease.foreground
                && !(activity.pause_when_client_low_power && lease.low_power)
        });
        is_seen && !activity.pauses(self.computer())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(cwd: &str, focused: bool) -> ClientActivityReportInput {
        serde_json::from_value(serde_json::json!({
            "clientId": "window",
            "clientKind": "desktop-renderer",
            "visible": true,
            "focused": focused,
            "recentlyInteracted": false,
            "scopes": [{"type": "vcs-status", "cwd": cwd}],
            "observedAt": "2026-12-23T00:00:00.000Z",
        }))
        .unwrap()
    }

    #[tokio::test(start_paused = true)]
    async fn tells_when_somebody_comes_back() {
        let background = Background::default();
        let settings = ServerSettings::default();
        let told = async || {
            let wait = Duration::from_millis(1);
            tokio::time::timeout(wait, background.somebody_arrives())
                .await
                .is_ok()
        };
        background.report("one", report("/a", true));
        assert!(told().await && background.somebody_is_here(&settings));
        background.report("one", report("/b", true));
        assert!(!told().await, "nobody came");
        background.report("one", report("/b", false));
        assert!(!told().await && !background.somebody_is_here(&settings));
        background.report("one", report("/b", true));
        assert!(told().await);
        tokio::time::advance(Duration::from_secs(60)).await;
        assert!(
            !background.somebody_is_here(&settings),
            "it stopped to report"
        );
        background.report("one", report("/b", true));
        assert!(told().await);
    }

    #[tokio::test(start_paused = true)]
    async fn knows_when_somebody_is_at_a_computer() {
        let background = Background::default();
        let there = background.at_computer();
        let is_there = || there.borrow().is_there();
        let say = |connection: &str, focused: bool, idle: Option<f64>| {
            let mut said = report("/a", focused);
            said.idle_ms = idle;
            background.report(connection, said);
        };
        say("phone", true, None);
        assert!(!is_there(), "a phone in front is not a computer");
        say("desk", true, Some(5_000.0));
        assert!(is_there());
        tokio::time::advance(Duration::from_secs(114)).await;
        assert!(is_there());
        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(!is_there(), "nobody touched it for two minutes");
        say("desk", true, Some(130_000.0));
        assert!(!is_there(), "in front, but nobody is there");
        say("desk", true, Some(0.0));
        say("laptop", true, Some(0.0));
        background.forget("desk");
        assert!(is_there());
        say("laptop", false, Some(0.0));
        assert!(!is_there(), "another program is in front");
        say("laptop", true, Some(0.0));
        background.forget("laptop");
        assert!(!is_there(), "the app ended or its connection broke");
    }

    #[test]
    fn leaves_a_locked_or_saving_computer_alone() {
        let computer = std::sync::Arc::new(Mutex::new(PowerState::default()));
        let background = Background::new({
            let computer = computer.clone();
            move || *computer.lock().unwrap()
        });
        background.report("one", report("/a", true));
        let works = |computer_is: PowerState, activity: serde_json::Value| {
            *computer.lock().unwrap() = computer_is;
            let settings = serde_json::json!({ "backgroundActivity": activity });
            let settings = serde_json::from_value(settings).unwrap();
            let looks = background.somebody_looks(&settings);
            assert_eq!(background.wants_git_status(&settings, "/a"), looks);
            looks
        };
        let profile = |name: &str| serde_json::json!({ "schemaVersion": 1, "profile": name });
        let (mut locked, mut saves, mut battery) =
            <(PowerState, PowerState, PowerState)>::default();
        locked.locked = true;
        saves.saves_power = true;
        battery.on_battery = true;
        for (computer_is, name, expected) in [
            (locked, "balanced", false),
            (locked, "performance", false),
            (saves, "balanced", false),
            (saves, "performance", true),
            (battery, "balanced", true),
            (battery, "battery-saver", false),
        ] {
            assert_eq!(
                works(computer_is, profile(name)),
                expected,
                "{computer_is:?} {name}"
            );
        }
        let own = serde_json::json!({
            "schemaVersion": 1,
            "profile": "custom",
            "overrides": { "pauseWhenHostLocked": false },
        });
        assert!(works(locked, own));
    }

    #[test]
    fn works_only_for_what_somebody_looks_at() {
        let background = Background::default();
        let settings = ServerSettings::default();
        assert!(!background.wants_git_status(&settings, "/a"));
        background.report("one", report("/a", true));
        assert!(background.wants_git_status(&settings, "/a"));
        assert!(!background.wants_git_status(&settings, "/b"));
        background.report("one", report("/b", false));
        assert!(!background.wants_git_status(&settings, "/b"));
        assert!(!background.somebody_looks(&settings));
        background.report("one", report("/a", true));
        background.forget("one");
        assert!(!background.somebody_looks(&settings));
    }
}
