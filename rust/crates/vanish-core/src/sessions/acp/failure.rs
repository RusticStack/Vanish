//! Why `agy` did not finish a prompt.
//!
//! Its private session log would say more, but is not a documented interface. `agy` says over ACP
//! only three things: the stop reason `refusal` for a used-up quota, the answer to a failed
//! request, and for an error of Google's servers a last message in the chat, after which the prompt
//! ends as if it were complete. What these texts name is shown; what they leave out stays unknown.

use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::Value;
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2ProviderFailure,
    OrchestrationV2ProviderFailureClass as FailureClass,
};

use crate::sessions::bridge::{Failure, provider_failure};

const FRESH: &str =
    "The next message starts a fresh Antigravity session with this thread's context.";

/// What a failure means for the conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Aftermath {
    /// It can go on.
    Reusable,
    /// Nobody knows: the reason was not given.
    Unknown,
    /// Something in its history fails every further prompt.
    Broken,
}

/// A prompt that failed.
#[derive(Debug)]
pub(super) struct Cut {
    pub failure: OrchestrationV2ProviderFailure,
    pub aftermath: Aftermath,
}

impl Cut {
    fn reusable(failure: &Failure<'_>) -> Self {
        Self {
            failure: provider_failure(failure),
            aftermath: Aftermath::Reusable,
        }
    }

    fn broken(what: &str, code: &str) -> Self {
        Self {
            failure: provider_failure(&Failure {
                class: Some(FailureClass::ProviderError),
                message: Some(&format!("Antigravity's saved conversation {what} {FRESH}")),
                code: Some(code),
                retryable: Some(true),
                ..Failure::default()
            }),
            aftermath: Aftermath::Broken,
        }
    }
}

struct Patterns {
    /// How a last message begins that is no answer. A model may quote one, but not lead with it.
    notice: Regex,
    quota: Regex,
    signature: Regex,
    media_budget: Regex,
    media_message: Regex,
    media_reason: Regex,
    verification: Regex,
    verification_link: Regex,
    error_json: Regex,
    api_error: Regex,
    api_status: Regex,
    status_error: Regex,
    idle: Regex,
    network: Regex,
    reset_at: Regex,
    /// The one that counts first.
    reset_after: Vec<Regex>,
    duration_part: Regex,
}

static PATTERNS: LazyLock<Option<Patterns>> = LazyLock::new(|| {
    let regex = |pattern: &str| Regex::new(pattern).ok();
    Some(Patterns {
        notice: regex(
            r"^[#*\s]*(?:Verification Required[*:]*\s*(?:\n|$)|There was a network issue connecting to the server, please try again\.\s*(?:\n|$)|Agent execution terminated due to error\b|(?i:agent executor error: )|API error \(attempt \d+\): |Error \d{3}, Message: |(?:[A-Z_]+|\d{3}) \(code \d{3}\): )",
        )?,
        quota: regex(r#"\breason"?\s*:\s*"?QUOTA_EXHAUSTED\b"#)?,
        // Claude refuses a saved thinking block without a valid signature.
        signature: regex(
            "\\bmessages\\.\\d+\\.content\\.\\d+(?:\\.thinking\\.signature: Field required|: Invalid `signature` in `thinking` block)",
        )?,
        media_budget: regex(r"\bmediaresolve: request inline media budget exceeded\b")?,
        media_message: regex(
            r"^Unable to process input: the file or media data is empty, corrupted, or malformed\.",
        )?,
        media_reason: regex(
            r#"Status: INVALID_ARGUMENT, Details: \[map\[[^\n]*\breason:INVALID_MEDIA\b|"reason"\s*:\s*"INVALID_MEDIA""#,
        )?,
        verification: regex(
            r#"\breason"?\s*:\s*"?VALIDATION_REQUIRED\b|^[#*\s]*Verification Required\b"#,
        )?,
        verification_link: regex(
            r#"https://accounts\.google\.com/(?:v3/)?signin/continue\?[^\s\p{Cc}\\#"'<>()\[\]]+"#,
        )?,
        error_json: regex(r#"\{\s*"error"\s*:"#)?,
        api_error: regex(r"Error (\d{3}), Message: ")?,
        api_status: regex(r"^, Status: ([A-Z_]+|\d{3}[^,\n]*)")?,
        status_error: regex(r"([A-Z_]+|\d{3}) \(code (\d{3})\): (\P{Cc}+)")?,
        idle: regex(r"\brequest failed: stream idle timeout\b")?,
        network: regex(
            r#"There was a network issue connecting to the server, please try again\.|\b(?:stream reading error|request failed: (?:Post|Get) "https?://[^"\n]{1,512}"): [^\n]{0,256}(?:\bEOF|connection reset by peer|broken pipe|network is unreachable|no such host|TLS handshake timeout|i/o timeout|context deadline exceeded|connection refused|use of closed network connection)\b"#,
        )?,
        reset_at: regex(r#"\bquotaResetTimeStamp"?\s*:\s*"?([^\s\]",}]+)"#)?,
        reset_after: [
            r#"\bquotaResetDelay"?\s*:\s*"?([\w.µμ]+)"#,
            r#"\bretryDelay"?\s*:\s*"?([\w.µμ]+)"#,
            r"(?i)\bresets? in ((?:\d+(?:\.\d+)?\s?[a-zµμ]+(?:,? and |,? )?)+)",
        ]
        .into_iter()
        .map(regex)
        .collect::<Option<_>>()?,
        duration_part: regex(r"(\d+(?:\.\d+)?)\s?([A-Za-zµμ]+)")?,
    })
});

/// The failure a last message reports; `None` for an answer.
pub(super) fn of_message(text: &str, worked: bool, now: DateTimeUtc) -> Option<Cut> {
    let patterns = PATTERNS.as_ref()?;
    let text = text.trim();
    patterns.notice.is_match(text).then(|| {
        classify(patterns, text, worked, now).unwrap_or_else(|| Cut {
            failure: provider_failure(&Failure {
                class: Some(FailureClass::ProviderError),
                message: Some("Antigravity stopped this turn because of an error."),
                ..Failure::default()
            }),
            aftermath: Aftermath::Unknown,
        })
    })
}

/// The failure the answer to a request names, when it is a known one.
pub(super) fn of_error(text: &str, worked: bool, now: DateTimeUtc) -> Option<Cut> {
    classify(PATTERNS.as_ref()?, text.trim(), worked, now)
}

/// The quota is used up. `text` is the last message, which may name the time it is reset.
pub(super) fn quota(text: &str, now: DateTimeUtc) -> Cut {
    let reset = PATTERNS
        .as_ref()
        .map(|patterns| (reset_at(patterns, text, now), api_error(patterns, text)));
    let (reset, error) = reset.unwrap_or_default();
    Cut::reusable(&Failure {
        class: Some(FailureClass::UsageLimit),
        message: Some("You have reached your Antigravity quota for this period."),
        code: Some(
            error
                .as_ref()
                .map_or("QUOTA_EXHAUSTED", |error| error.status),
        ),
        retryable: Some(true),
        reset_at: reset.as_deref(),
    })
}

/// The second failure in a row without a reason: a fresh session is the way out.
pub(super) fn repeated() -> Cut {
    let failure = provider_failure(&Failure {
        class: Some(FailureClass::ProviderError),
        message: Some(&format!(
            "Antigravity stopped this turn because of an error again. {FRESH}"
        )),
        retryable: Some(true),
        ..Failure::default()
    });
    Cut {
        failure,
        aftermath: Aftermath::Broken,
    }
}

/// `agy` ends when it cannot write its session.
pub(super) fn storage_full() -> Cut {
    Cut::reusable(&Failure {
        class: Some(FailureClass::ProviderError),
        message: Some(
            "Antigravity could not save the turn because its disk or database was full. Check \
             free space on the machine running Vanish before retrying.",
        ),
        code: Some("provider_storage_full"),
        retryable: Some(false),
        ..Failure::default()
    })
}

/// `worked`: the model answered before in this turn.
fn classify(patterns: &Patterns, text: &str, worked: bool, now: DateTimeUtc) -> Option<Cut> {
    if patterns.quota.is_match(text) {
        return Some(quota(text, now));
    }
    if patterns.signature.is_match(text) {
        return Some(Cut::broken(
            "can no longer be sent to the model.",
            "INVALID_THINKING_SIGNATURE",
        ));
    }
    if patterns.media_budget.is_match(text) {
        return Some(Cut::broken(
            "holds more images, audio or video than it can send to the model.",
            "INLINE_MEDIA_BUDGET_EXCEEDED",
        ));
    }
    if patterns.verification.is_match(text) {
        let mut cut = Cut::reusable(&Failure {
            class: Some(FailureClass::PermissionError),
            message: Some("Verify your Google account, then retry this turn."),
            code: Some("VALIDATION_REQUIRED"),
            retryable: Some(false),
            ..Failure::default()
        });
        cut.failure.verification_url = verification_link(patterns, text);
        return Some(cut);
    }
    let Some(error) = api_error(patterns, text) else {
        let idle = patterns.idle.is_match(text);
        return (idle || patterns.network.is_match(text)).then(|| {
            Cut::reusable(&Failure {
                class: Some(FailureClass::TransportError),
                message: Some(if idle {
                    "Antigravity timed out waiting for a response from the server. Retry this turn."
                } else {
                    "There was a network issue connecting to Antigravity. Retry this turn."
                }),
                code: Some(if idle {
                    "STREAM_IDLE_TIMEOUT"
                } else {
                    "NETWORK_ERROR"
                }),
                retryable: Some(true),
                ..Failure::default()
            })
        });
    };
    if error.http == "400"
        && error.status == "INVALID_ARGUMENT"
        && (patterns.media_message.is_match(error.message) || patterns.media_reason.is_match(text))
    {
        return Some(Cut::broken(
            "contains empty or corrupted media and can no longer be sent to the model.",
            "INVALID_MEDIA",
        ));
    }
    let limited = error.http == "429" || error.status == "RESOURCE_EXHAUSTED";
    // Before the model answered, a 404 is a model that does not exist or is not for this account.
    let passing = error.http.starts_with('5') || (error.http == "404" && worked);
    Some(Cut::reusable(&Failure {
        class: Some(if limited {
            FailureClass::UsageLimit
        } else {
            FailureClass::ProviderError
        }),
        message: Some(error.message),
        code: Some(error.status),
        retryable: Some(limited || passing),
        reset_at: reset_at(patterns, text, now).as_deref(),
    }))
}

struct ApiError<'a> {
    http: &'a str,
    status: &'a str,
    message: &'a str,
}

/// An error of Google's API as `agy` writes it: `Error 429, Message: …, Status: RESOURCE_EXHAUSTED`
/// or `RESOURCE_EXHAUSTED (code 429): …`.
fn api_error<'a>(patterns: &Patterns, text: &'a str) -> Option<ApiError<'a>> {
    let mut starts = patterns.api_error.captures_iter(text).peekable();
    while let Some(start) = starts.next() {
        let (whole, http) = (start.get(0)?, start.get(1)?);
        let end = starts
            .peek()
            .and_then(|next| next.get(0))
            .map_or(text.len(), |next| next.start());
        // The message ends where the status begins, or else the next error.
        let span = &text[whole.end()..end];
        let Some((message, _)) = span.split_once(", Status: ") else {
            continue;
        };
        if let Some(status) = patterns.api_status.captures(&span[message.len()..])
            && !message.trim().is_empty()
        {
            return Some(ApiError {
                http: http.as_str(),
                status: status.get(1)?.as_str(),
                message: message.trim(),
            });
        }
    }
    let found = patterns.status_error.captures(text)?;
    Some(ApiError {
        http: found.get(2)?.as_str(),
        status: found.get(1)?.as_str(),
        message: found.get(3)?.as_str().trim(),
    })
}

/// Google's page to verify the account: from the error's JSON, or else as the text has it.
fn verification_link(patterns: &Patterns, text: &str) -> Option<String> {
    let from_json = patterns.error_json.find_iter(text).find_map(|start| {
        let mut json = serde_json::Deserializer::from_str(&text[start.start()..]).into_iter();
        let body: Value = json.next()?.ok()?;
        let details = body["error"]["details"].as_array()?;
        let url = details
            .iter()
            .find_map(|detail| detail["metadata"]["validation_url"].as_str())?;
        let link = patterns.verification_link.find(url)?;
        (link.len() == url.len()).then(|| url.to_owned())
    });
    from_json
        .or_else(|| {
            let link = patterns.verification_link.find(text)?;
            let link = link.as_str().trim_end_matches(['.', ',', ';', ':']);
            Some(link.to_owned())
        })
        .filter(|link| link.len() <= 4_096)
}

fn reset_at(patterns: &Patterns, text: &str, now: DateTimeUtc) -> Option<String> {
    let named = patterns
        .reset_at
        .captures(text)
        .and_then(|found| DateTimeUtc::parse(found.get(1)?.as_str()));
    let at = match named {
        Some(at) => at,
        None => {
            let mut delays = patterns.reset_after.iter();
            let delay = delays.find_map(|named| named.captures(text)?.get(1))?;
            // Go's `4m42s`, or words such as `2 hours 5 minutes`.
            let seconds: f64 = patterns
                .duration_part
                .captures_iter(delay.as_str())
                .map_while(|part| {
                    let amount: f64 = part.get(1)?.as_str().parse().ok()?;
                    Some(amount * unit_seconds(part.get(2)?.as_str())?)
                })
                .sum();
            let delay = Duration::try_from_secs_f64(seconds).ok()?;
            let delay = i64::try_from(delay.as_millis()).ok().filter(|ms| *ms > 0)?;
            DateTimeUtc::from_epoch_millis(now.epoch_millis().checked_add(delay)?).ok()?
        }
    };
    serde_json::to_value(at).ok()?.as_str().map(str::to_owned)
}

fn unit_seconds(unit: &str) -> Option<f64> {
    Some(match unit.to_lowercase().as_str() {
        "ns" => 1e-9,
        "us" | "µs" | "μs" => 1e-6,
        "ms" => 1e-3,
        "s" | "sec" | "secs" | "second" | "seconds" => 1.0,
        "m" | "min" | "mins" | "minute" | "minutes" => 60.0,
        "h" | "hr" | "hrs" | "hour" | "hours" => 3_600.0,
        "d" | "day" | "days" => 86_400.0,
        _ => return None,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn now() -> DateTimeUtc {
        DateTimeUtc::parse("2026-11-09T00:00:00Z").unwrap()
    }

    /// Class, code, whether another try can help, the time of the reset and the aftermath.
    type Told = (String, Option<String>, Option<bool>, Value, Aftermath);

    fn told(text: &str) -> Option<Told> {
        let cut = of_message(text, false, now())?;
        let failure = serde_json::to_value(&cut.failure).unwrap();
        Some((
            failure["class"].as_str().unwrap().to_owned(),
            cut.failure.code,
            cut.failure.retryable,
            failure["resetAt"].clone(),
            cut.aftermath,
        ))
    }

    fn expect(text: &str, class: &str, code: &str, retryable: bool, reset: &str, after: Aftermath) {
        let reset = (!reset.is_empty()).then_some(reset);
        let expected = (
            class.to_owned(),
            Some(code.to_owned()),
            Some(retryable),
            reset.into(),
            after,
        );
        assert_eq!(told(text), Some(expected), "{text}");
    }

    #[test]
    fn a_last_message_that_reports_an_error_fails_the_turn() {
        use Aftermath::{Broken, Reusable};
        // Of two times the reset of the quota counts, and one that cannot be read does not.
        expect(
            "agent executor error: Error 429, Message: Quota exhausted for test model., Status: RESOURCE_EXHAUSTED, Details: [map[@type:type.googleapis.com/google.rpc.RetryInfo retryDelay:42s] map[@type:type.googleapis.com/google.rpc.ErrorInfo domain:googleapis.com metadata:map[quotaResetDelay:3600s quotaResetTimeStamp:soon] reason:QUOTA_EXHAUSTED]]",
            "usage_limit",
            "RESOURCE_EXHAUSTED",
            true,
            "2026-11-09T01:00:00.000Z",
            Reusable,
        );
        expect(
            "RESOURCE_EXHAUSTED (code 429): Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 4m42s.",
            "usage_limit",
            "RESOURCE_EXHAUSTED",
            true,
            "2026-11-09T00:04:42.000Z",
            Reusable,
        );
        expect(
            "Error 502, Message: Bad Gateway: Failed to connect to backend API, Status: 502 Bad Gateway, Details: []",
            "provider_error",
            "502 Bad Gateway",
            true,
            "",
            Reusable,
        );
        expect(
            "Error 404, Message: Requested entity was not found., Status: NOT_FOUND, Details: []",
            "provider_error",
            "NOT_FOUND",
            false,
            "",
            Reusable,
        );
        for (text, code) in [
            (
                "There was a network issue connecting to the server, please try again.",
                "NETWORK_ERROR",
            ),
            (
                "API error (attempt 1): stream reading error: unexpected EOF",
                "NETWORK_ERROR",
            ),
            (
                "API error (attempt 1): request failed: stream idle timeout (5m0s): context deadline exceeded",
                "STREAM_IDLE_TIMEOUT",
            ),
        ] {
            expect(text, "transport_error", code, true, "", Reusable);
        }
        for (text, code) in [
            (
                "Agent execution terminated due to error.\nError 400, Message: {\"message\":\"messages.3.content.0: Invalid `signature` in `thinking` block\"}, Status: INVALID_ARGUMENT, Details: []",
                "INVALID_THINKING_SIGNATURE",
            ),
            (
                "agent executor error: resolving message[47] media: mediaresolve: request inline media budget exceeded: request media exceeds limit 25165824",
                "INLINE_MEDIA_BUDGET_EXCEEDED",
            ),
            (
                "INVALID_ARGUMENT (code 400): Unable to process input: the file or media data is empty, corrupted, or malformed.",
                "INVALID_MEDIA",
            ),
            (
                "Error 400, Message: Media input rejected., Status: INVALID_ARGUMENT, Details: [map[metadata:map[error_number:2011] reason:INVALID_MEDIA]]",
                "INVALID_MEDIA",
            ),
        ] {
            expect(text, "provider_error", code, true, "", Broken);
        }
        expect(
            "Error 400, Message: Unknown field reason:INVALID_MEDIA, Status: INVALID_ARGUMENT, Details: []",
            "provider_error",
            "INVALID_ARGUMENT",
            false,
            "",
            Reusable,
        );
        let unknown = told("Agent execution terminated due to error.").unwrap();
        assert_eq!(
            (unknown.0.as_str(), unknown.4),
            ("provider_error", Aftermath::Unknown)
        );
        // An answer may name or quote any of this.
        for text in [
            "",
            "The log says: Agent execution terminated due to error.",
            "Usage Limit Reached\n\nYou have reached your current quota for this period.",
            "Error handling is complete.",
        ] {
            assert_eq!(told(text), None, "{text}");
        }
    }

    #[test]
    fn a_used_up_quota_names_its_reset() {
        let reset = |text: &str| quota(text, now()).failure.reset_at.flatten();
        let notice = "Usage Limit Reached\n\nYou have reached your current quota for this period. Your limit will reset in";
        assert!(
            reset(&format!("{notice} 1 hour."))
                .unwrap()
                .starts_with("2026-11-09T01:00:00")
        );
        assert!(
            reset(&format!("{notice} 2 days, 3 hours and 5 minutes."))
                .unwrap()
                .starts_with("2026-11-11T03:05:00")
        );
        assert_eq!(reset(&format!("{notice} 1 month.")), None);
        assert_eq!(reset("Here is the plan."), None);
        assert_eq!(
            quota("", now()).failure.code.as_deref(),
            Some("QUOTA_EXHAUSTED")
        );
    }

    #[test]
    fn an_account_to_verify_comes_with_googles_page() {
        let link = |text: &str| {
            let failure = of_message(text, false, now()).unwrap().failure;
            assert_eq!(failure.code.as_deref(), Some("VALIDATION_REQUIRED"));
            failure.verification_url
        };
        let url =
            "https://accounts.google.com/v3/signin/continue?plt=fixture&flowName=GlifWebSignIn";
        let json = |url: &str| {
            let body = serde_json::json!({"error": {"code": 403, "status": "PERMISSION_DENIED", "details": [
                {"links": []}, {"reason": "VALIDATION_REQUIRED", "metadata": {"validation_url": url}},
            ]}});
            format!(
                "Verification Required\nPERMISSION_DENIED (code 403): Verify your account to continue.\n{body:#}\n"
            )
        };
        assert_eq!(link(&json(url)).as_deref(), Some(url));
        assert_eq!(
            link(&format!(
                "Verification Required\n\nOpen [this page]({url})."
            ))
            .as_deref(),
            Some(url)
        );
        assert_eq!(
            link(&json(
                "https://accounts.example/signin/continue?plt=fixture"
            )),
            None
        );
        assert_eq!(link("Verification Required"), None);
    }
}
