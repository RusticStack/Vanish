//! What the user and agents are told when something with a device does not work.

use vanish_contracts::{DeviceError, DeviceErrorReason as Reason, lit};

use crate::adb::AdbError;

/// The end of a program's output says why it failed.
const DETAILS: usize = 2000;

pub(crate) fn problem(reason: Reason, message: impl Into<String>) -> DeviceError {
    DeviceError {
        tag: lit::DeviceError,
        reason,
        message: message.into(),
        details: None,
    }
}

pub(crate) fn with_details(mut error: DeviceError, details: &str) -> DeviceError {
    let details = details.trim();
    if !details.is_empty() {
        error.details = Some(last(details, DETAILS).to_owned());
    }
    error
}

pub(crate) fn last(text: &str, bytes: usize) -> &str {
    let mut from = text.len().saturating_sub(bytes);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    &text[from..]
}

pub(crate) fn not_found(device: &str) -> DeviceError {
    problem(
        Reason::NotFound,
        format!("There is no device {device}. Refresh the list of devices."),
    )
}

/// `what` completes "Could not".
pub(crate) fn failed(what: &str, error: &AdbError) -> DeviceError {
    match error {
        AdbError::Missing => problem(
            Reason::MissingTools,
            "Android SDK Platform-Tools are missing. Install them in Android Studio's SDK Manager.",
        ),
        AdbError::Refused(text) if text.contains("unauthorized") => problem(
            Reason::NotReady,
            "The phone has not allowed this computer yet. Unlock it and confirm \"Allow USB debugging\".",
        ),
        AdbError::Refused(text) if text.contains("offline") || text.contains("not found") => {
            with_details(
                problem(
                    Reason::NotReady,
                    format!("Could not {what}: the device is not connected any more."),
                ),
                text,
            )
        }
        AdbError::Exit { output, .. } => with_details(
            problem(
                Reason::Failed,
                format!("Could not {what}: the device refused."),
            ),
            output,
        ),
        other => with_details(
            problem(Reason::Failed, format!("Could not {what}.")),
            &other.to_string(),
        ),
    }
}
