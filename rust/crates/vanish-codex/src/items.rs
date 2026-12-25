//! Maps thread items and error details to the neutral event types.

use std::sync::LazyLock;

use regex_lite::Regex;
use serde_json::Value;

use crate::event::FailureClass;

#[expect(clippy::unwrap_used, reason = "the pattern is a constant")]
static RETRY_PROGRESS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(\d+)\s*/\s*(\d+)\b").unwrap());

pub(crate) fn or_else(value: &str, fallback: impl FnOnce() -> String) -> String {
    match value.trim() {
        "" => fallback(),
        trimmed => trimmed.to_owned(),
    }
}

/// The variant name of a `codexErrorInfo` value.
pub fn error_code(info: &Value) -> Option<&str> {
    info.as_str()
        .or_else(|| info.as_object()?.keys().next().map(String::as_str))
}

pub fn http_status(info: &Value) -> Option<u16> {
    let status = info.as_object()?.values().next()?["httpStatusCode"].as_u64()?;
    u16::try_from(status).ok()
}

/// The status of the last attempt when Codex gave up retrying.
fn exhaustion_status(info: &Value) -> Option<u64> {
    info["responseTooManyFailedAttempts"]["httpStatusCode"].as_u64()
}

/// Exhaustion on 429 is a usage or rate limit too.
pub fn usage_limit(info: &Value) -> bool {
    matches!(
        error_code(info),
        Some("usageLimitExceeded" | "rateLimitExceeded")
    ) || exhaustion_status(info) == Some(429)
}

pub fn failure_class(info: &Value) -> FailureClass {
    if usage_limit(info) {
        return FailureClass::UsageLimit;
    }
    let dropped = [
        "responseStreamDisconnected",
        "responseStreamConnectionFailed",
        "httpConnectionFailed",
    ]
    .iter()
    .find_map(|key| info.get(key))
    .is_some_and(|detail| detail["httpStatusCode"].is_null());
    if dropped {
        FailureClass::TransportError
    } else {
        FailureClass::ProviderError
    }
}

/// Whether a failure says too little to decide its class on its own.
pub fn needs_evidence(info: &Value) -> bool {
    match error_code(info) {
        Some("other") => true,
        Some("responseTooManyFailedAttempts") => exhaustion_status(info).is_none(),
        _ => false,
    }
}

/// `(attempt, max attempts)` from a message such as "Reconnecting... 2/5".
pub fn retry_progress(message: &str) -> Option<(u32, u32)> {
    let captures = RETRY_PROGRESS.captures(message)?;
    let number = |index| captures.get(index)?.as_str().parse::<u32>().ok();
    Some((number(1)?, number(2)?)).filter(|&(attempt, max)| attempt >= 1 && max >= 1)
}
