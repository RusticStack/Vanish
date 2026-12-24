//! Whether the computer is locked or saves power, for work that can wait.

/// What cannot be told counts as no.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PowerState {
    /// The screen of the person whose session this is.
    pub locked: bool,
    /// The battery saver is on.
    pub saves_power: bool,
    pub on_battery: bool,
}

/// Asks the system each time.
#[cfg(windows)]
#[must_use]
pub fn power_state() -> PowerState {
    let (saves_power, on_battery) = crate::sys::power().unwrap_or_default();
    PowerState {
        locked: crate::sys::is_locked().unwrap_or_default(),
        saves_power,
        on_battery,
    }
}

/// Asks the system each time.
#[cfg(target_os = "linux")]
#[must_use]
pub fn power_state() -> PowerState {
    let is = |path: std::path::PathBuf, wanted: &str| {
        std::fs::read_to_string(path).is_ok_and(|text| text.trim() == wanted)
    };
    let supplies: Vec<_> = std::fs::read_dir("/sys/class/power_supply")
        .into_iter()
        .flatten()
        .flatten()
        .map(|supply| supply.path())
        .collect();
    let any =
        |file: &str, wanted: &str| supplies.iter().any(|supply| is(supply.join(file), wanted));
    PowerState {
        locked: false,
        saves_power: is("/sys/firmware/acpi/platform_profile".into(), "low-power"),
        on_battery: any("status", "Discharging") && !any("online", "1"),
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
#[must_use]
pub fn power_state() -> PowerState {
    PowerState::default()
}
