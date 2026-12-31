//! Workflows and scheduled tasks.
//!
//! The server opens [`tasks::ScheduledTasks`] and [`workflow::Workflows`] over its database
//! with one `Notify` shared between them, spawns [`run_timer`] once, keeps
//! [`workflow::Workflows::watch_files`], and sends `/api/hooks/{id}/{token}` to [`handle_hook`].

mod expr;
pub mod hook;
pub mod host;
pub mod schedule;
pub mod schema;
pub mod tasks;
pub mod time;
pub mod workflow;
mod yaml;

use std::sync::Arc;
use std::time::Duration;

use indexmap::IndexMap;
use serde_json::{Value, json};
use tokio::sync::Notify;

use tasks::{Delivered, HookCall, ScheduledTasks};
use time::Clock;
use workflow::{HookRequest, Started, Workflows};
pub use yaml::{Pos, Problem};

/// Check the wall clock this often while a deadline is pending, in case the machine slept.
const LONGEST_SLEEP: Duration = Duration::from_secs(60);
/// The shortest, so that something that stays due cannot keep a core busy.
const SHORTEST_SLEEP: Duration = Duration::from_millis(50);

/// The one timer: sleeps until the next thing is due, or until something changes. With nothing
/// waiting for time it does not wake at all.
pub async fn run_timer(
    tasks: ScheduledTasks,
    workflows: Workflows,
    clock: Arc<dyn Clock>,
    wake: Arc<Notify>,
) {
    loop {
        let cutoff = clock.now();
        let next = [
            tasks.run_due_at(&cutoff).await,
            workflows.run_due_at(&cutoff).await,
        ]
        .into_iter()
        .flatten()
        .min();
        let Some(next) = next else {
            wake.notified().await;
            continue;
        };
        loop {
            let now = clock.now().timestamp();
            if next > cutoff.timestamp() && now >= next {
                break;
            }
            let left = time::millis(next) - time::millis(now);
            let left = Duration::from_millis(u64::try_from(left).unwrap_or(0));
            tokio::select! {
                () = wake.notified() => break,
                () = tokio::time::sleep(left.clamp(SHORTEST_SLEEP, LONGEST_SLEEP)) => {
                    if next <= cutoff.timestamp() {
                        break;
                    }
                }
            }
        }
    }
}

/// A request to a webhook URL, as the server received it.
#[derive(Debug, Clone)]
pub struct HookHttpRequest {
    pub hook_id: String,
    pub token: String,
    pub method: String,
    pub path: String,
    pub query: String,
    pub headers: IndexMap<String, String>,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HookHttpResponse {
    pub status: u16,
    pub headers: Vec<(&'static str, &'static str)>,
    pub body: Value,
}

fn respond(status: u16, body: Value) -> HookHttpResponse {
    HookHttpResponse {
        status,
        headers: Vec::new(),
        body,
    }
}

fn refuse(status: u16, error: &str) -> HookHttpResponse {
    respond(status, json!({ "error": error }))
}

fn not_found() -> HookHttpResponse {
    refuse(404, "hook_not_found")
}

/// What a webhook request does and what to answer it with.
pub async fn handle_hook(
    tasks: &ScheduledTasks,
    workflows: &Workflows,
    request: HookHttpRequest,
) -> HookHttpResponse {
    if request.method.eq_ignore_ascii_case("HEAD") {
        let mut response = refuse(405, "method_not_allowed");
        response.headers.push(("allow", "GET, POST, PUT, PATCH"));
        return response;
    }
    if request.body.len() > hook::MAX_BODY_BYTES {
        return refuse(413, "body_too_large");
    }
    let headers: IndexMap<String, String> = request
        .headers
        .into_iter()
        .map(|(name, value)| (name.to_ascii_lowercase(), value))
        .filter(|(name, _)| name != "cookie")
        .collect();
    if request.hook_id.starts_with(workflow::HOOK_PREFIX) {
        let request = HookRequest {
            hook_id: request.hook_id,
            token: request.token,
            method: request.method,
            headers,
            query: request.query,
            body: String::from_utf8_lossy(&request.body).into_owned(),
        };
        return match workflows.deliver(request).await {
            Ok(Started::Run(run_id)) => respond(202, json!({ "runId": run_id })),
            Ok(Started::NotFound) => not_found(),
            Err(workflow::Error::Invalid(problem)) => respond(
                400,
                json!({ "error": "invalid_request", "problem": problem }),
            ),
            Err(workflow::Error::HookBusy(_)) => {
                let mut response = refuse(429, "rate_limited");
                response.headers.push(("retry-after", "60"));
                response
            }
            Err(error) => {
                tracing::warn!(%error, "a workflow webhook failed");
                refuse(500, "internal_error")
            }
        };
    }
    let call = HookCall {
        task_id: request.hook_id,
        token: request.token,
        method: request.method,
        path: request.path,
        query: request.query,
        headers,
        body: request.body,
    };
    match tasks.trigger_webhook(call).await {
        Ok(Delivered::Accepted {
            delivery_id,
            outcome,
        }) => {
            let mut response = respond(202, json!({ "deliveryId": delivery_id }));
            response.headers.push(("x-vanish-hook-outcome", outcome));
            response
        }
        Ok(Delivered::NotFound) => not_found(),
        Ok(Delivered::Disabled) => refuse(409, "hook_disabled"),
        Ok(Delivered::RejectedSignature) => refuse(401, "invalid_signature"),
        Ok(Delivered::RateLimited { queue_full }) => {
            let mut response = refuse(
                429,
                if queue_full {
                    "queue_full"
                } else {
                    "rate_limited"
                },
            );
            response.headers.push(("retry-after", "60"));
            response
        }
        Err(error) => {
            tracing::warn!(error = error.message, "a task webhook failed");
            refuse(500, "internal_error")
        }
    }
}
