//! Whether this computer saves its battery.

/// Whether energy or battery saver is on, when the system says so.
#[cfg(windows)]
#[expect(unsafe_code, reason = "std does not know about batteries")]
pub fn saves_power() -> Option<bool> {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: `status` is a live structure of the type the call fills in.
    let known = unsafe { GetSystemPowerStatus(&raw mut status) } != 0;
    known.then_some(status.SystemStatusFlag == 1)
}

/// Whether the power saving profile is chosen, on computers whose firmware has profiles.
#[cfg(target_os = "linux")]
pub fn saves_power() -> Option<bool> {
    let profile = std::fs::read_to_string("/sys/firmware/acpi/platform_profile").ok()?;
    Some(profile.trim() == "low-power")
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn saves_power() -> Option<bool> {
    None
}
