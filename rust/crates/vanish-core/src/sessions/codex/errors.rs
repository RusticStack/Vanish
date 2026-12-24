//! What a failed turn is: Codex's error values, the service codes it wraps and when a used-up limit
//! resets.

use serde_json::Value;
use vanish_codex::{FailureClass, active_limit, error_code, needs_evidence, reset_from_message};
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2ProviderFailure, OrchestrationV2ProviderFailureClass,
};

use crate::sessions::bridge::{Failure, provider_failure};

/// Codex reports it inside its generic turn error.
const LOST_HISTORY: &str = "invalid_encrypted_content";
const LOST_HISTORY_MESSAGE: &str = "Codex could not verify this session's encrypted conversation history. Send another message to continue in a fresh session with the visible conversation history.";

/// JSON in a string is read, and an `error` member stands for the whole.
fn unwrap(value: &Value) -> Value {
    let value = match value.as_str() {
        Some(text) => serde_json::from_str(text).unwrap_or_else(|_| value.clone()),
        None => value.clone(),
    };
    match value.get("error") {
        Some(error) => error.clone(),
        None => value,
    }
}

fn is_lost_history(value: &Value) -> bool {
    let has_code = |value: &Value| {
        let error = unwrap(value);
        error.get("code").unwrap_or(&error).as_str() == Some(LOST_HISTORY)
    };
    let error = unwrap(value);
    has_code(&error)
        || ["message", "additionalDetails"]
            .iter()
            .filter_map(|key| error.get(*key))
            .any(has_code)
}

/// A failure with the class `codexErrorInfo` gives, or the one inside it.
pub(super) fn turn_failure(
    message: Option<&str>,
    code: Option<&str>,
    class: OrchestrationV2ProviderFailureClass,
    retryable: Option<bool>,
    native: &Value,
) -> OrchestrationV2ProviderFailure {
    let mut failure = provider_failure(&Failure {
        class: Some(class),
        message,
        code,
        retryable,
        reset_at: None,
    });
    if is_lost_history(native) {
        LOST_HISTORY_MESSAGE.clone_into(&mut failure.message);
        failure.code = Some(LOST_HISTORY.to_owned());
    }
    failure
}

pub(super) fn code_of(info: &Value) -> Option<&str> {
    error_code(info)
}

/// `codexTerminalFailureClass`: what an error value says about the failure.
pub(super) fn class_of(
    info: Option<&Value>,
    code: Option<&str>,
) -> OrchestrationV2ProviderFailureClass {
    use OrchestrationV2ProviderFailureClass as Class;
    match info {
        Some(info) if !info.is_null() => match vanish_codex::failure_class(info) {
            FailureClass::UsageLimit => Class::UsageLimit,
            FailureClass::TransportError => Class::TransportError,
            _ => Class::ProviderError,
        },
        _ if matches!(code, Some("usageLimitExceeded" | "rateLimitExceeded")) => Class::UsageLimit,
        _ => Class::ProviderError,
    }
}

pub(super) fn needs_more_evidence(info: Option<&Value>, code: Option<&str>) -> bool {
    match info {
        Some(info) if !info.is_null() => needs_evidence(info),
        _ => matches!(code, Some("other" | "responseTooManyFailedAttempts")),
    }
}

/// The reset of the plan limit in the snapshot: `None` when none is used up.
pub(super) fn limit(snapshot: &Value, now: Option<DateTimeUtc>) -> Option<Option<String>> {
    active_limit(snapshot, now.map(DateTimeUtc::epoch_millis))
}

/// `failureResetAt`: from the snapshot, else from the failure's text when `failed_at` is given.
pub(super) fn reset_at(
    failure: &OrchestrationV2ProviderFailure,
    snapshot: &Value,
    failed_at: Option<DateTimeUtc>,
    tz: Option<&str>,
) -> Option<String> {
    limit(snapshot, failed_at)
        .flatten()
        .or_else(|| reset_from_message(&failure.message, failed_at?.epoch_millis(), tz))
}
