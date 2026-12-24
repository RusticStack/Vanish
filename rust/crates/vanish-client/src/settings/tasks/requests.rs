//! The requests that came to a webhook's address, and what became of each.

use vanish_contracts::{ScheduledTaskWebhookDelivery, ScheduledTaskWebhookDeliverySummary};

use super::millis;

/// How good or bad an outcome is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Success,
    Warning,
    Error,
    Outline,
}

/// A request in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    pub id: String,
    pub label: String,
    pub tone: Tone,
    pub method: String,
    /// Epoch milliseconds.
    pub at: i64,
    pub note: Option<String>,
}

/// All that is kept of a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detail {
    pub label: String,
    pub tone: Tone,
    pub method: String,
    /// Epoch milliseconds.
    pub at: i64,
    pub verified: bool,
    pub error: Option<String>,
    pub prompt_title: String,
    pub prompt: String,
    /// The names in the prompt that the request had no value for.
    pub missing: String,
    /// One in each line.
    pub headers: String,
    pub query: String,
    pub body: String,
    pub body_cut: bool,
}

/// `waits`: the time to join further requests to this one is not over.
fn outcome(outcome: &str, waits: bool) -> (String, Tone) {
    let (label, tone) = match outcome {
        "accepted" if waits => ("Waiting", Tone::Outline),
        "accepted" => ("Ran", Tone::Success),
        "dispatch_failed" => ("Run failed", Tone::Error),
        "duplicate" => ("Repeated", Tone::Warning),
        "coalesced" => ("Joined", Tone::Warning),
        "filtered" => ("Filtered", Tone::Outline),
        "rejected_signature" => ("Wrong signature", Tone::Error),
        "disabled" => ("Task paused", Tone::Warning),
        "rate_limited" => ("Too many requests", Tone::Warning),
        // One of a newer server.
        other => return (other.replace('_', " "), Tone::Outline),
    };
    (label.to_owned(), tone)
}

/// A request as the list shows it.
#[must_use]
pub fn delivery(summary: &ScheduledTaskWebhookDeliverySummary) -> Delivery {
    let (label, tone) = outcome(&summary.outcome, summary.pending_window == Some(true));
    let note = summary
        .error
        .clone()
        .or_else(|| match summary.missing_fields.len() {
            0 => None,
            1 => Some("1 placeholder was empty".to_owned()),
            count => Some(format!("{count} placeholders were empty")),
        });
    Delivery {
        id: summary.id.as_str().to_owned(),
        label,
        tone,
        method: summary.method.clone(),
        at: millis(&summary.received_at).unwrap_or_default(),
        note,
    }
}

/// A request with all that is kept of it.
#[must_use]
pub fn detail(delivery: &ScheduledTaskWebhookDelivery) -> Detail {
    let waits = delivery.pending_window == Some(true);
    let (label, tone) = outcome(&delivery.outcome, waits);
    let (title, prompt) = match &delivery.rendered_prompt {
        _ if waits => (
            "Run",
            "It starts when the time to join requests is over, with the newest of them.",
        ),
        Some(prompt) => ("Prompt sent to the agent", prompt.as_str()),
        None => ("Run", "No run was started for this request."),
    };
    let headers = delivery.headers.iter();
    let headers: Vec<String> = headers
        .map(|(name, value)| format!("{name}: {value}"))
        .collect();
    Detail {
        label,
        tone,
        method: delivery.method.clone(),
        at: millis(&delivery.received_at).unwrap_or_default(),
        verified: delivery.signature_verified,
        error: delivery.error.clone(),
        prompt_title: title.to_owned(),
        prompt: prompt.to_owned(),
        missing: delivery.missing_fields.join(", "),
        headers: headers.join("\n"),
        query: delivery.query.clone(),
        body: delivery.body.clone(),
        body_cut: delivery.body_truncated,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use serde_json::{Value, json};
    use vanish_contracts::ScheduledTaskWebhookDelivery;

    use super::{Tone, detail};

    fn request(outcome: &str, waits: bool, prompt: Value) -> ScheduledTaskWebhookDelivery {
        serde_json::from_value(json!({
            "id": "d1",
            "taskId": "t1",
            "receivedAt": "2026-01-01T00:00:00.000Z",
            "method": "POST",
            "contentType": null,
            "bodyBytes": 2,
            "outcome": outcome,
            "signatureVerified": false,
            "pendingWindow": waits,
            "missingFields": ["body.id", "query.ref"],
            "error": null,
            "query": "",
            "headers": { "content-type": "text/plain", "x-id": "4" },
            "body": "{}",
            "bodyTruncated": false,
            "renderedPrompt": prompt,
        }))
        .unwrap()
    }

    #[test]
    fn a_request_says_whether_it_ran() {
        let ran = detail(&request("accepted", false, json!("Handle {}")));
        assert_eq!((ran.label.as_str(), ran.tone), ("Ran", Tone::Success));
        assert_eq!(ran.prompt, "Handle {}");
        assert_eq!(ran.missing, "body.id, query.ref");
        assert_eq!(ran.headers, "content-type: text/plain\nx-id: 4");

        let waits = detail(&request("accepted", true, json!("Handle {}")));
        assert_eq!(waits.label, "Waiting");
        assert!(waits.prompt.starts_with("It starts when"));

        let unknown = detail(&request("held_back", false, Value::Null));
        assert_eq!(unknown.label, "held back");
        assert_eq!(unknown.tone, Tone::Outline);
        assert_eq!(unknown.prompt, "No run was started for this request.");
    }
}
