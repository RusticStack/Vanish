//! What a failed turn is: Codex's error values, the service codes it wraps
//! (`CodexManagedErrors.ts`) and when a used-up limit resets.

use serde_json::Value;
use vanish_codex::{FailureClass, active_limit, error_code, needs_evidence, reset_from_message};
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2ProviderFailure, OrchestrationV2ProviderFailureClass,
};

use crate::sessions::bridge::{Failure, provider_failure};

/// A failure ChatGPT reports inside Codex's generic turn error.
pub(super) struct Managed {
    pub code: &'static str,
    pub message: &'static str,
    pub usage_limit: bool,
}

const SHARING_LIMIT: &str = "subscription_sharing_usage_limit_exceeded";

const MANAGED: [(&str, &str); 16] = [
    (
        "invalid_encrypted_content",
        "Codex could not verify this session's encrypted conversation history. Send another message to continue in a fresh session with the visible conversation history.",
    ),
    ("subscription_sharing_v2_user_not_eligible", NOT_ELIGIBLE),
    ("subscription_sharing_user_not_eligible", NOT_ELIGIBLE),
    (
        SHARING_LIMIT,
        "Your ChatGPT usage limit was reached. Check ChatGPT Usage settings for your available allowance.",
    ),
    (
        "subscription_sharing_workplace_individual_usage_limit_exceeded",
        "You reached your workspace's limit for using ChatGPT in other apps. Ask your workspace admin to increase it.",
    ),
    (
        "subscription_sharing_usage_unavailable",
        "ChatGPT usage is temporarily unavailable. Try again shortly.",
    ),
    (
        "subscription_sharing_unsupported_capability",
        "Codex used a feature that ChatGPT sharing does not support. Use another provider for this request.",
    ),
    (
        "subscription_sharing_v2_client_not_enabled",
        "This app is not enabled for this ChatGPT connection. Use your existing CLI or another provider.",
    ),
    ("subscription_sharing_v2_route_not_supported", ROUTE),
    ("subscription_sharing_route_not_supported", ROUTE),
    ("subscription_sharing_v2_invalid_user", INVALID_USER),
    ("subscription_sharing_invalid_user", INVALID_USER),
    ("subscription_sharing_v2_user_unavailable", UNAVAILABLE),
    ("subscription_sharing_user_unavailable", UNAVAILABLE),
    (
        "chatpass_v2_scope_not_authorized",
        "This ChatGPT grant does not authorize the request. Check the connection's sharing permissions.",
    ),
    (
        "chatpass_v2_invalid_authorization_context",
        "ChatGPT could not authorize this connection. Check the client and sharing permissions.",
    ),
];
const NOT_ELIGIBLE: &str = "ChatGPT sharing is unavailable for this account or workspace. Use another provider or check its sharing policy.";
const ROUTE: &str = "ChatGPT does not support this request route.";
const INVALID_USER: &str = "ChatGPT could not validate this connection. Check the selected account and sharing permissions.";
const UNAVAILABLE: &str = "ChatGPT is temporarily unavailable. Try again shortly.";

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

fn known(value: &Value) -> Option<&'static (&'static str, &'static str)> {
    let error = unwrap(value);
    let code = error.get("code").unwrap_or(&error).as_str()?;
    MANAGED.iter().find(|(known, _)| *known == code)
}

pub(super) fn classify(value: &Value) -> Option<Managed> {
    let error = unwrap(value);
    let messages: Vec<&str> = match &error {
        Value::String(text) => vec![text.as_str()],
        other => ["message", "additionalDetails"]
            .iter()
            .filter_map(|key| other.get(*key).and_then(Value::as_str))
            .collect(),
    };
    let &(code, message) = known(&error)
        .or_else(|| messages.iter().find_map(|text| known(&Value::from(*text))))
        .or_else(|| {
            messages
                .iter()
                .any(|text| text.contains("has reached their Subscription Sharing usage limit"))
                .then(|| known(&Value::from(SHARING_LIMIT)))
                .flatten()
        })?;
    let mut message = message;
    if code == "subscription_sharing_unsupported_capability" {
        let text = messages.join(" ");
        if text.contains("tool 'namespace'") {
            message = "Codex sent a tool namespace that ChatGPT sharing does not support. Use another provider for this request.";
        } else if text.contains("additional_tools") {
            message = "Codex sent an input item that ChatGPT sharing does not support. Use another provider for this request.";
        }
    }
    Some(Managed {
        code,
        message,
        usage_limit: code == SHARING_LIMIT
            || code == "subscription_sharing_workplace_individual_usage_limit_exceeded",
    })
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
    if let Some(managed) = classify(native) {
        managed.message.clone_into(&mut failure.message);
        failure.code = Some(managed.code.to_owned());
        if managed.usage_limit {
            failure.class = OrchestrationV2ProviderFailureClass::UsageLimit;
        }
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
    // A sharing cap has no reset in the plan's allowance.
    if failure
        .code
        .as_deref()
        .and_then(|code| classify(&Value::from(code)))
        .is_some_and(|managed| managed.usage_limit)
    {
        return None;
    }
    limit(snapshot, failed_at)
        .flatten()
        .or_else(|| reset_from_message(&failure.message, failed_at?.epoch_millis(), tz))
}
