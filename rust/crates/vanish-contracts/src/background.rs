//! Background activity as used by both the server clock and the app's settings.

use std::time::Duration;

use crate::{
    BackgroundActivityProfile as Profile, BackgroundActivityProfileSelection as Selection,
    BackgroundActivitySettings, ServerSettings,
};

/// Intervals of zero disable the corresponding automatic work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackgroundRules {
    pub always_when_open: bool,
    pub git_fetch_interval: Duration,
    pub provider_check_interval: Duration,
    pub pause_when_client_low_power: bool,
    pub pause_when_locked: bool,
    pub pause_when_saving_power: bool,
    pub pause_on_battery: bool,
}

impl BackgroundRules {
    /// What a server with these settings does.
    #[must_use]
    pub fn of(settings: &ServerSettings) -> Self {
        settings.background_activity.effective()
    }
}

impl BackgroundActivitySettings {
    /// Custom profiles inherit every rule the user has left alone.
    #[must_use]
    pub fn effective(&self) -> BackgroundRules {
        let profile = match self.profile {
            Selection::Balanced => Profile::Balanced,
            Selection::Performance => Profile::Performance,
            Selection::BatterySaver => Profile::BatterySaver,
            Selection::Custom => self.base_profile.unwrap_or(Profile::Balanced),
        };
        let (git, providers) = match profile {
            Profile::Performance => (15, 60),
            Profile::Balanced => (30, 5 * 60),
            Profile::BatterySaver => (0, 15 * 60),
        };
        let always_when_open = profile == Profile::Performance;
        let custom = (self.profile == Selection::Custom).then_some(&self.overrides);
        BackgroundRules {
            always_when_open,
            git_fetch_interval: custom
                .and_then(|set| set.automatic_git_fetch_interval)
                .map_or(Duration::from_secs(git), |interval| interval.as_duration()),
            provider_check_interval: custom
                .and_then(|set| set.provider_health_refresh_interval)
                .map_or(Duration::from_secs(providers), |interval| {
                    interval.as_duration()
                }),
            pause_when_client_low_power: custom
                .and_then(|set| set.pause_when_client_low_power)
                .unwrap_or(!always_when_open),
            pause_when_locked: custom
                .and_then(|set| set.pause_when_host_locked)
                .unwrap_or(true),
            pause_when_saving_power: custom
                .and_then(|set| set.pause_when_host_low_power)
                .unwrap_or(!always_when_open),
            pause_on_battery: custom
                .and_then(|set| set.pause_when_on_battery)
                .unwrap_or(profile == Profile::BatterySaver),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DurationMillis;

    #[test]
    fn only_a_custom_profile_applies_overrides() {
        let mut settings = BackgroundActivitySettings::default();
        settings.overrides.automatic_git_fetch_interval = Some(DurationMillis::default());
        settings.overrides.pause_when_host_locked = Some(false);
        for (profile, git, providers) in [
            (Selection::Balanced, 30, 300),
            (Selection::BatterySaver, 0, 900),
            (Selection::Performance, 15, 60),
        ] {
            settings.profile = profile;
            let rules = settings.effective();
            assert_eq!(rules.git_fetch_interval, Duration::from_secs(git));
            assert_eq!(
                rules.provider_check_interval,
                Duration::from_secs(providers)
            );
            assert!(rules.pause_when_locked);
        }
        settings.profile = Selection::Custom;
        let rules = settings.effective();
        assert_eq!(rules.git_fetch_interval, Duration::ZERO);
        assert!(!rules.pause_when_locked);
        assert_eq!(rules.provider_check_interval, Duration::from_secs(300));
        settings.base_profile = Some(Profile::Performance);
        let rules = settings.effective();
        assert!(rules.always_when_open && !rules.pause_when_client_low_power);
        assert_eq!(rules.provider_check_interval, Duration::from_secs(60));
    }
}
