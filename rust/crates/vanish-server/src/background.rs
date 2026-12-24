//! Which background work is worth doing now: somebody has to be looking.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use vanish_contracts::{
    BackgroundActivityProfile as Profile, BackgroundActivityProfileSelection as Selection,
    BackgroundBooleanState, BackgroundScope, ClientActivityReportInput, ServerSettings,
};

const DEFAULT_LEASE: f64 = 45_000.0;
const LEASES_PER_CONNECTION: usize = 16;

/// What a window said about itself, until it expires.
struct Lease {
    foreground: bool,
    low_power: bool,
    scopes: Vec<BackgroundScope>,
    updated: Instant,
    expires: Instant,
}

/// The windows that are open, by connection and client id.
#[derive(Default)]
pub(crate) struct Background {
    leases: Mutex<HashMap<(String, String), Lease>>,
}

struct Preset {
    fetch: Duration,
    pause_when_client_low_power: bool,
}

fn preset(profile: Profile) -> Preset {
    match profile {
        Profile::Performance => Preset {
            fetch: Duration::from_secs(15),
            pause_when_client_low_power: false,
        },
        Profile::Balanced => Preset {
            fetch: Duration::from_secs(30),
            pause_when_client_low_power: true,
        },
        Profile::BatterySaver => Preset {
            fetch: Duration::ZERO,
            pause_when_client_low_power: true,
        },
    }
}

/// The part of the background settings that something here uses.
pub(crate) struct Activity {
    pub(crate) always_when_open: bool,
    /// Zero for never.
    pub(crate) git_fetch_interval: Duration,
    pause_when_client_low_power: bool,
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
            pause_when_client_low_power: overrides
                .and_then(|set| set.pause_when_client_low_power)
                .unwrap_or(preset.pause_when_client_low_power),
        }
    }
}

impl Background {
    fn leases(&self) -> MutexGuard<'_, HashMap<(String, String), Lease>> {
        self.leases.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn report(&self, connection: &str, input: ClientActivityReportInput) {
        let now = Instant::now();
        let millis = input
            .ttl_ms
            .unwrap_or(DEFAULT_LEASE)
            .clamp(1_000.0, 120_000.0);
        let lease = Lease {
            foreground: input.visible && (input.focused || input.recently_interacted),
            low_power: input.low_power_mode == Some(BackgroundBooleanState::True),
            scopes: input.scopes,
            updated: now,
            expires: now + Duration::from_secs_f64(millis / 1000.0),
        };
        let mut leases = self.leases();
        leases.retain(|_, lease| lease.expires > now);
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
    }

    pub(crate) fn forget(&self, connection: &str) {
        self.leases().retain(|(of, _), _| of != connection);
    }

    fn any(&self, settings: &ServerSettings, wants: impl Fn(&BackgroundScope) -> bool) -> bool {
        let activity = Activity::of(settings);
        let now = Instant::now();
        self.leases().values().any(|lease| {
            lease.expires > now
                && !(activity.pause_when_client_low_power && lease.low_power)
                && (activity.always_when_open || lease.foreground)
                && lease.scopes.iter().any(&wants)
        })
    }

    /// Whether somebody looks at the Git status of `cwd`.
    pub(crate) fn wants_git_status(&self, settings: &ServerSettings, cwd: &str) -> bool {
        self.any(
            settings,
            |scope| matches!(scope, BackgroundScope::VcsStatus(scope) if scope.cwd == cwd),
        )
    }

    /// Whether any window is in front of somebody.
    pub(crate) fn somebody_looks(&self, settings: &ServerSettings) -> bool {
        let activity = Activity::of(settings);
        let now = Instant::now();
        self.leases().values().any(|lease| {
            lease.expires > now
                && lease.foreground
                && !(activity.pause_when_client_low_power && lease.low_power)
        })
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
