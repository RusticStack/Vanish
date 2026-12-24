//! REST and GraphQL requests through `gh api`, with one view of each host's quota and pause.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use crate::error::{Error, GqlError, Result};
use crate::gh::{self, GhProgram, RunError};
use crate::limits::{Limits, lock};
use crate::time;

/// GitHub's secondary limits penalize concurrent bursts.
const CONCURRENCY: usize = 4;
const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(30);
/// How long an answer is held for a conditional request, and how many.
const HELD_FOR: Duration = Duration::from_secs(60 * 60);
const HELD_ANSWERS: usize = 256;

tokio::task_local! {
    static INTERACTIVE: ();
}

/// Marks the requests inside as something a person or agent is waiting for, so they may spend the
/// reserve kept back from background polling.
pub async fn interactive<F: Future>(future: F) -> F::Output {
    INTERACTIVE.scope((), future).await
}

fn is_interactive() -> bool {
    INTERACTIVE.try_with(|()| ()).is_ok()
}

#[derive(Debug)]
struct Held {
    etag: String,
    body: String,
    at: Instant,
}

#[derive(Debug)]
pub(crate) struct Shared {
    pub(crate) gh: GhProgram,
    limits: Limits,
    slots: Semaphore,
    held: Mutex<HashMap<(String, String), Held>>,
}

/// The GitHub of the signed-in `gh`. Clones share quotas and held answers.
#[derive(Debug, Clone)]
pub struct GitHub {
    pub(crate) shared: Arc<Shared>,
}

pub(crate) struct Response {
    pub(crate) status: u16,
    pub(crate) headers: HashMap<String, String>,
    pub(crate) body: String,
}

enum Call<'a> {
    Get {
        path: &'a str,
        etag: Option<&'a str>,
    },
    Graphql(Vec<u8>),
}

fn names_limit(text: &str) -> bool {
    let text = text.to_lowercase();
    text.contains("rate limit") || text.contains("abuse detection mechanism")
}

/// `Some(secondary)` when the answer is a rate limit. A 403 is one only when its quota, body or
/// GraphQL errors name it: a proxy in front of an Enterprise server can refuse with
/// `Retry-After` alone.
fn rate_limit(response: &Response, errors: &[GqlError]) -> Option<bool> {
    let Response {
        status,
        headers,
        body,
    } = response;
    let spent = headers
        .get("x-ratelimit-remaining")
        .is_some_and(|v| v == "0");
    let exceeded = |message: &str| {
        let message = message.to_lowercase();
        message.contains("rate limit exceeded") || message.contains("rate limit already exceeded")
    };
    let limited = *status == 429
        || (!errors.is_empty()
            && (spent
                || errors.iter().any(|error| {
                    error.kind.as_deref() == Some("RATE_LIMITED") || exceeded(&error.message)
                })))
        || (*status == 403
            && (spent || names_limit(body) || errors.iter().any(|e| names_limit(&e.message))));
    let secondary = |text: &str| {
        let text = text.to_lowercase();
        text.contains("secondary rate limit") || text.contains("abuse detection mechanism")
    };
    limited.then(|| {
        headers.contains_key("retry-after")
            || secondary(body)
            || errors.iter().any(|e| secondary(&e.message))
    })
}

fn retry_at(headers: &HashMap<String, String>, now: i64) -> Option<i64> {
    let after = headers.get("retry-after").and_then(|value| {
        match value.parse::<i64>() {
            Ok(seconds) => seconds
                .checked_mul(1_000)
                .and_then(|ms| now.checked_add(ms)),
            Err(_) => time::parse_http_date(value),
        }
        .filter(|at| *at > now)
    });
    after.or_else(|| {
        headers
            .get("x-ratelimit-reset")?
            .parse::<i64>()
            .ok()?
            .checked_mul(1_000)
            .filter(|at| *at > now)
    })
}

/// The host as the key of its quota, refusing anything that is not a host name.
fn normalize_host(host: &str) -> Result<String> {
    let host = host.trim().to_ascii_lowercase();
    let (name, port) = host.split_once(':').unwrap_or((&host, ""));
    let valid = port.chars().all(|c| c.is_ascii_digit())
        && name.split('.').all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        });
    if valid {
        Ok(host)
    } else {
        Err(Error::NotSignedIn { host })
    }
}

/// What `gh api --include` prints: the status line, the headers, an empty line and the body.
pub(crate) fn parse_included(text: &str) -> Option<Response> {
    let (first, mut rest) = text.split_once('\n')?;
    let status = first
        .strip_prefix("HTTP/")?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()?;
    let mut headers = HashMap::new();
    loop {
        let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
        rest = after;
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    Some(Response {
        status,
        headers,
        body: rest.to_owned(),
    })
}

fn graphql_errors(body: &str) -> Vec<GqlError> {
    #[derive(Deserialize)]
    struct Body {
        #[serde(default)]
        errors: Vec<GqlError>,
    }
    // A body without `errors` is the common case and may be large; skip the second parse.
    if !body.contains("\"errors\"") {
        return Vec::new();
    }
    serde_json::from_str::<Body>(body).map_or_else(|_| Vec::new(), |body| body.errors)
}

/// GitHub's `message` and `errors` of a refused request.
pub(crate) fn rest_errors(body: &str) -> Vec<String> {
    let Ok(body) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    let message = |value: &Value| {
        value
            .as_str()
            .or_else(|| value.get("message")?.as_str())
            .map(str::to_owned)
    };
    let details = body["errors"].as_array().into_iter().flatten();
    message(&body)
        .into_iter()
        .chain(details.filter_map(message))
        .collect()
}

impl GitHub {
    #[must_use]
    pub fn new(program: GhProgram) -> Self {
        Self {
            shared: Arc::new(Shared {
                gh: program,
                limits: Limits::default(),
                slots: Semaphore::new(CONCURRENCY),
                held: Mutex::default(),
            }),
        }
    }

    /// Admits the request, sends it once and settles the quota.
    async fn exchange(&self, host: &str, call: Call<'_>) -> Result<Response> {
        let host = normalize_host(host)?;
        let graphql = matches!(call, Call::Graphql(_));
        let resource = if graphql { "graphql" } else { "core" };
        // The semaphore is never closed, so a failed acquire cannot happen.
        let _slot = self.shared.slots.acquire().await;
        let allow_reserve = is_interactive();
        let now = time::now_ms();
        let limits = &self.shared.limits;
        let paused = |retry_at| Error::Paused {
            host: host.clone(),
            retry_at,
        };
        if let Some(retry_at) = limits.reserved_until(&host, resource, allow_reserve, now) {
            return Err(paused(retry_at));
        }
        let lease = limits.check(&host, allow_reserve, now).map_err(paused)?;

        let mut args: Vec<String> = ["api", "--hostname", &host, "--include"]
            .map(str::to_owned)
            .into();
        let mut input = None;
        match call {
            Call::Graphql(body) => {
                args.extend(["graphql", "--input", "-"].map(str::to_owned));
                input = Some(body);
            }
            Call::Get { path, etag } => {
                for header in [
                    Some("accept: application/vnd.github+json".to_owned()),
                    Some("x-github-api-version: 2022-11-28".to_owned()),
                    etag.map(|etag| format!("if-none-match: {etag}")),
                ]
                .into_iter()
                .flatten()
                {
                    args.extend(["-H".to_owned(), header]);
                }
                // `gh` would fill `{owner}` and friends in from the working directory.
                args.push(path.replace('{', "%7B").replace('}', "%7D"));
            }
        }
        let request_error = |detail: String| Error::Request {
            host: host.clone(),
            detail,
        };
        let output = gh::run(
            &self.shared.gh,
            args,
            input,
            TIMEOUT,
            MAX_RESPONSE_BYTES + 16 * 1024,
        )
        .await
        .map_err(|error| match error {
            RunError::Missing => Error::CliMissing { host: host.clone() },
            RunError::Failed(detail) => request_error(detail),
            RunError::Timeout => request_error("timed out".into()),
        })?;
        if output.truncated {
            return Err(request_error("the answer was too large".into()));
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let Some(response) = parse_included(&text) else {
            return Err(
                if output.code == Some(4) || output.stderr.contains("gh auth login") {
                    Error::NotSignedIn { host }
                } else {
                    request_error(output.stderr.trim().to_owned())
                },
            );
        };

        let exhausted = limits.observe(&host, &response.headers, time::now_ms());
        let errors = if graphql {
            graphql_errors(&response.body)
        } else {
            Vec::new()
        };
        if let Some(secondary) = rate_limit(&response, &errors) {
            let now = time::now_ms();
            let retry_at = retry_at(&response.headers, now);
            // Only a spent primary quota is fully enforced by the reserve.
            if secondary || exhausted.as_deref() != Some(resource) {
                limits.record_rate_limit(&host, lease, retry_at, now);
            }
            return Err(Error::RateLimit { host, retry_at });
        }
        if response.status == 401 {
            return Err(Error::Authentication { host });
        }
        limits.record_success(&host, lease, time::now_ms());
        Ok(response)
    }

    /// One REST read by a path under the API root. It is revalidated with the ETag of the last
    /// answer: a 304 spends no quota.
    pub(crate) async fn get(&self, host: &str, path: &str) -> Result<Value> {
        let key = (host.to_ascii_lowercase(), path.to_owned());
        let held = lock(&self.shared.held)
            .get(&key)
            .filter(|held| held.at.elapsed() < HELD_FOR)
            .map(|held| (held.etag.clone(), held.body.clone()));
        let etag = held.as_ref().map(|(etag, _)| etag.as_str());
        let response = self.exchange(host, Call::Get { path, etag }).await?;
        let body = match (response.status, held) {
            (304, Some((_, body))) => body,
            (200..300, _) => {
                if let Some(etag) = response.headers.get("etag") {
                    let mut all = lock(&self.shared.held);
                    if all.len() >= HELD_ANSWERS {
                        all.clear();
                    }
                    all.insert(
                        key,
                        Held {
                            etag: etag.clone(),
                            body: response.body.clone(),
                            at: Instant::now(),
                        },
                    );
                }
                response.body
            }
            (404, _) => {
                return Err(Error::NotFound {
                    host: host.to_owned(),
                    github_errors: Vec::new(),
                });
            }
            (status, _) => {
                return Err(Error::Response {
                    status,
                    errors: rest_errors(&response.body),
                });
            }
        };
        serde_json::from_str(&body).map_err(|_| Error::Read {
            operation: "workflow runs",
        })
    }

    /// Sends a query and returns its data with any errors in it.
    pub(crate) async fn graphql(
        &self,
        host: &str,
        query: &str,
        variables: Value,
    ) -> Result<(Value, Vec<GqlError>)> {
        let body = json!({ "query": query, "variables": variables }).to_string();
        let response = self
            .exchange(host, Call::Graphql(body.into_bytes()))
            .await?;
        let errors = graphql_errors(&response.body);
        let body = serde_json::from_str::<Value>(&response.body).ok();
        match body {
            Some(mut body) if (200..300).contains(&response.status) => Ok((
                body.get_mut("data").map(Value::take).unwrap_or_default(),
                errors,
            )),
            _ => Err(Error::Response {
                status: response.status,
                errors: if errors.is_empty() {
                    rest_errors(&response.body)
                } else {
                    errors.into_iter().map(|error| error.message).collect()
                },
            }),
        }
    }
}

/// The errors of an answer as the failure they mean.
pub(crate) fn answer_error(host: &str, errors: &[GqlError]) -> Error {
    let messages = errors.iter().map(|error| error.message.clone()).collect();
    if errors.is_empty() || !errors.iter().all(GqlError::is_not_found) {
        return Error::Response {
            status: 200,
            errors: messages,
        };
    }
    // The repository answered, so it is the pull request that is not there.
    if errors
        .iter()
        .all(|error| error.path.iter().any(|part| part == "pullRequest"))
    {
        Error::PullRequestMissing
    } else {
        Error::NotFound {
            host: host.to_owned(),
            github_errors: messages,
        }
    }
}
