//! REST and GraphQL requests through `gh api`, with one view of each quota and pause.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokio::sync::{Semaphore, oneshot};

use crate::cache::lock;
use crate::error::{Error, GqlError, Result, is_not_found_only};
use crate::gh::{Gh, GhProgram, Run, RunError};
use crate::limits::Limits;
use crate::{documents, time};

const SLOTS: usize = 4;
const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

tokio::task_local! {
    static INTERACTIVE: ();
}

/// Marks the requests inside as something a person is waiting for, so they may spend the reserve
/// kept back from background polling.
pub async fn interactive<F: Future>(future: F) -> F::Output {
    INTERACTIVE.scope((), future).await
}

#[must_use]
pub fn is_interactive() -> bool {
    INTERACTIVE.try_with(|()| ()).is_ok()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Method {
    #[default]
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl Method {
    fn name(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }
}

/// One REST request, by a path relative to the API root.
#[derive(Debug, Clone)]
pub struct Rest {
    pub host: String,
    pub operation: &'static str,
    pub method: Method,
    pub path: String,
    pub body: Option<Value>,
    pub accept: &'static str,
    /// Revalidates a held answer; a 304 then succeeds without spending quota.
    pub if_none_match: Option<String>,
    pub max_bytes: usize,
    pub timeout: Duration,
    pub allow_reserve: bool,
}

impl Rest {
    #[must_use]
    pub fn get(host: &str, operation: &'static str, path: impl Into<String>) -> Self {
        Self {
            host: host.to_owned(),
            operation,
            method: Method::Get,
            path: path.into(),
            body: None,
            accept: "application/vnd.github+json",
            if_none_match: None,
            max_bytes: MAX_RESPONSE_BYTES,
            timeout: Duration::from_secs(30),
            allow_reserve: is_interactive(),
        }
    }

    #[must_use]
    pub fn send(
        host: &str,
        operation: &'static str,
        method: Method,
        path: impl Into<String>,
    ) -> Self {
        Self {
            method,
            ..Self::get(host, operation, path)
        }
    }

    #[must_use]
    pub fn body(mut self, body: Value) -> Self {
        self.body = Some(body);
        self
    }
}

#[derive(Debug, Clone, Default)]
pub struct RestResponse {
    pub status: u16,
    pub headers: HashMap<String, String>,
    pub body: String,
    pub truncated: bool,
    /// Invalid UTF-8 marks a binary raw file.
    pub invalid_utf8: bool,
}

impl RestResponse {
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(|value| value.trim())
    }

    #[must_use]
    pub fn has_next_page(&self) -> bool {
        self.header("link")
            .is_some_and(|link| link.contains("rel=\"next\""))
    }

    /// The body as JSON.
    pub fn json<T: serde::de::DeserializeOwned>(&self, operation: &'static str) -> Result<T> {
        serde_json::from_str(&self.body).map_err(|error| Error::read(operation, error))
    }
}

/// A GraphQL answer, errors and all.
#[derive(Debug, Default)]
pub struct GraphQlAnswer {
    pub data: Value,
    pub errors: Vec<GqlError>,
    pub status: u16,
    /// The server's clock when it answered.
    pub date: Option<i64>,
    pub account: Option<String>,
}

#[derive(Debug)]
struct Shared {
    gh: Gh,
    limits: Limits,
    slots: Semaphore,
    batches: Mutex<HashMap<BatchKey, Waiting>>,
}

/// Host, document and whether the lookups may spend the reserve.
type BatchKey = (String, &'static str, bool);
type Waiting = Vec<(Map<String, Value>, oneshot::Sender<Result<Value>>)>;

/// The GitHub of the signed-in `gh`. Clones share quotas and caches.
#[derive(Debug, Clone)]
pub struct GitHub {
    shared: Arc<Shared>,
}

/// The raw answer of one request.
struct Exchange {
    response: RestResponse,
    account: Option<String>,
}

#[derive(PartialEq)]
enum Limit {
    Primary,
    Secondary,
}

fn names_limit(text: &str) -> bool {
    let text = text.to_lowercase();
    text.contains("rate limit") || text.contains("abuse detection mechanism")
}

/// A 403 is a limit only when its quota, body or GraphQL errors name one: a proxy in front of an
/// Enterprise server can refuse with `Retry-After` alone.
fn rate_limit(
    status: u16,
    headers: &HashMap<String, String>,
    errors: Option<&[GqlError]>,
    body: &str,
) -> Option<Limit> {
    let spent = headers
        .get("x-ratelimit-remaining")
        .is_some_and(|v| v == "0");
    let exceeded = |message: &str| {
        let message = message.to_lowercase();
        message.contains("rate limit exceeded") || message.contains("rate limit already exceeded")
    };
    let limited = status == 429
        || errors.is_some_and(|errors| {
            !errors.is_empty()
                && (spent
                    || errors.iter().any(|error| {
                        error.kind.as_deref() == Some("RATE_LIMITED") || exceeded(&error.message)
                    }))
        })
        || (status == 403
            && (spent
                || names_limit(body)
                || errors.is_some_and(|errors| errors.iter().any(|e| names_limit(&e.message)))));
    if !limited {
        return None;
    }
    let secondary = |text: &str| {
        let text = text.to_lowercase();
        text.contains("secondary rate limit") || text.contains("abuse detection mechanism")
    };
    let secondary = headers.contains_key("retry-after")
        || secondary(body)
        || errors.is_some_and(|errors| errors.iter().any(|e| secondary(&e.message)));
    Some(if secondary {
        Limit::Secondary
    } else {
        Limit::Primary
    })
}

fn retry_at(headers: &HashMap<String, String>, now: i64) -> Option<i64> {
    let after = headers.get("retry-after").and_then(|value| {
        let value = value.trim();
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
            .trim()
            .parse::<i64>()
            .ok()?
            .checked_mul(1_000)
            .filter(|at| *at > now)
    })
}

/// Splits what `gh api --include` prints: a status line, headers, a blank line, the body.
fn parse_included(output: &[u8]) -> Option<(u16, HashMap<String, String>, &[u8])> {
    if !output.starts_with(b"HTTP/") {
        return None;
    }
    let mut headers = HashMap::new();
    let mut status = None;
    let mut rest = output;
    loop {
        let end = rest.iter().position(|byte| *byte == b'\n')?;
        let line = String::from_utf8_lossy(&rest[..end]);
        let line = line.trim_end_matches('\r');
        rest = &rest[end + 1..];
        if status.is_none() {
            status = line.split_whitespace().nth(1)?.parse().ok();
        } else if line.is_empty() {
            return Some((status?, headers, rest));
        } else if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
}

fn normalize_host(host: &str) -> String {
    host.trim().to_ascii_lowercase()
}

fn valid_host(host: &str) -> bool {
    let (name, port) = host.split_once(':').unwrap_or((host, ""));
    port.chars().all(|c| c.is_ascii_digit())
        && !name.is_empty()
        && name.split('.').all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

/// The errors of an answer as the failure they mean.
#[must_use]
pub fn answer_error(host: &str, operation: &'static str, answer: GraphQlAnswer) -> Error {
    let host = normalize_host(host);
    if is_not_found_only(&answer.errors) {
        let repository_visible = answer
            .errors
            .iter()
            .all(|error| error.path.len() > 1 && error.path[0] == "repository");
        return Error::NotFound {
            host,
            operation,
            github_errors: answer
                .errors
                .iter()
                .map(|error| {
                    if error.path.is_empty() {
                        error.message.clone()
                    } else {
                        format!("{} (at {})", error.message, error.path_text())
                    }
                })
                .collect(),
            account: answer.account,
            repository_visible,
        };
    }
    Error::Response {
        host,
        operation,
        status: answer.status,
        errors: answer.errors,
        data: Some(Box::new(answer.data)),
    }
}

impl GitHub {
    #[must_use]
    pub fn new(program: GhProgram) -> Self {
        Self {
            shared: Arc::new(Shared {
                gh: Gh::new(program),
                limits: Limits::default(),
                slots: Semaphore::new(SLOTS),
                batches: Mutex::default(),
            }),
        }
    }

    #[must_use]
    pub fn gh(&self) -> &Gh {
        &self.shared.gh
    }

    /// Names the account a quota, cache entry or batch belongs to.
    pub async fn scope(&self, host: &str) -> Result<String> {
        let host = normalize_host(host);
        let account = self.shared.gh.account(&host).await?;
        Ok(format!("{host}/{}", account.unwrap_or_default()))
    }

    /// Whether a background read would go out now, past both quota reserves and any pause.
    pub async fn admits_read(&self, host: &str) -> bool {
        let Ok(scope) = self.scope(host).await else {
            return false;
        };
        let now = time::now_ms();
        let limits = &self.shared.limits;
        ["graphql", "core"].iter().all(|resource| {
            limits
                .reserved_until(&scope, resource, false, now)
                .is_none()
        }) && limits.check(&scope, false, now).is_ok()
    }

    /// Admits, sends through `gh api` and settles the quota. `graphql` answers are judged by
    /// their errors as well as their status.
    async fn exchange(&self, rest: &Rest, resource: &str) -> Result<Exchange> {
        let host = normalize_host(&rest.host);
        if !valid_host(&host) {
            return Err(Error::NotSignedIn { host });
        }
        let account = self.shared.gh.account(&host).await?;
        let scope = format!("{host}/{}", account.as_deref().unwrap_or_default());
        // The semaphore is never closed, so a failed acquire cannot happen.
        let _slot = self.shared.slots.acquire().await;
        let now = time::now_ms();
        let limits = &self.shared.limits;
        if let Some(retry_at) = limits.reserved_until(&scope, resource, rest.allow_reserve, now) {
            return Err(Error::Paused {
                host,
                retry_at,
                resource: Some(resource.to_owned()),
            });
        }
        let lease = limits
            .check(&scope, rest.allow_reserve, now)
            .map_err(|retry_at| Error::Paused {
                host: host.clone(),
                retry_at,
                resource: None,
            })?;

        let mut args: Vec<String> = vec![
            "api".into(),
            "--hostname".into(),
            host.clone(),
            "--include".into(),
        ];
        if resource != "graphql" {
            args.extend([
                "--method".into(),
                rest.method.name().into(),
                "-H".into(),
                format!("accept: {}", rest.accept),
            ]);
            args.extend(["-H".into(), "x-github-api-version: 2022-11-28".into()]);
        }
        if let Some(etag) = &rest.if_none_match {
            args.extend(["-H".into(), format!("if-none-match: {etag}")]);
        }
        // Braces would be read by gh as placeholders of the current repository.
        args.push(
            rest.path
                .trim_start_matches('/')
                .replace('{', "%7B")
                .replace('}', "%7D"),
        );
        let stdin = rest.body.as_ref().map(|body| {
            args.extend(["--input".into(), "-".into()]);
            body.to_string().into_bytes()
        });
        let mut run = Run::new(args);
        run.stdin = stdin;
        run.timeout = rest.timeout;
        // Headers come first and are not part of the caller's cap.
        run.max_output_bytes = rest.max_bytes.saturating_add(16 * 1024);
        let request_error = |detail: String| Error::Request {
            host: host.clone(),
            operation: rest.operation,
            detail,
        };
        let output = self.shared.gh.run(run).await.map_err(|error| match error {
            RunError::Missing => Error::CliMissing { host: host.clone() },
            RunError::Spawn(detail) => request_error(detail),
            RunError::Timeout => request_error("gh timed out".into()),
        })?;
        let Some((status, headers, body)) = parse_included(&output.stdout) else {
            return Err(
                if output.code == Some(4) || output.stderr.contains("gh auth login") {
                    self.shared.gh.forget_account(&host);
                    Error::NotSignedIn { host }
                } else {
                    request_error(output.stderr.trim().to_owned())
                },
            );
        };
        let truncated = output.stdout_truncated || body.len() > rest.max_bytes;
        let body = &body[..body.len().min(rest.max_bytes)];
        let (body, invalid_utf8) = match std::str::from_utf8(body) {
            Ok(text) => (text.to_owned(), false),
            // A byte cap can cut the last character; that is not a binary file.
            Err(error) if truncated && error.error_len().is_none() => (
                String::from_utf8_lossy(&body[..error.valid_up_to()]).into_owned(),
                false,
            ),
            Err(_) => (String::from_utf8_lossy(body).into_owned(), true),
        };

        let exhausted = limits.observe(&scope, &headers, time::now_ms());
        let errors = (resource == "graphql").then(|| graphql_errors(&body));
        if let Some(limit) = rate_limit(status, &headers, errors.as_deref(), &body) {
            let now = time::now_ms();
            let retry_at = retry_at(&headers, now);
            // Only a spent primary quota is fully enforced by the reserve.
            let primary = limit == Limit::Primary && exhausted.as_deref() == Some(resource);
            if !primary {
                limits.record_rate_limit(&scope, lease, retry_at, now);
            }
            return Err(Error::RateLimit {
                host,
                retry_at,
                resource: primary.then(|| resource.to_owned()),
            });
        }
        if status == 401 {
            self.shared.gh.forget_account(&host);
            return Err(Error::Authentication { host });
        }
        limits.record_success(&scope, lease, time::now_ms());
        Ok(Exchange {
            response: RestResponse {
                status,
                headers,
                body,
                truncated,
                invalid_utf8,
            },
            account,
        })
    }

    pub async fn rest(&self, rest: Rest) -> Result<RestResponse> {
        let Exchange { response, account } = self.exchange(&rest, "core").await?;
        let status = response.status;
        let host = normalize_host(&rest.host);
        if status == 404 {
            return Err(Error::NotFound {
                host,
                operation: rest.operation,
                github_errors: Vec::new(),
                account,
                repository_visible: false,
            });
        }
        if (200..300).contains(&status) || (status == 304 && rest.if_none_match.is_some()) {
            return Ok(response);
        }
        Err(Error::Response {
            host,
            operation: rest.operation,
            status,
            errors: rest_errors(&response.body),
            data: None,
        })
    }

    /// Sends a document and returns its answer with any errors in it. Every query also asks its
    /// cost, so that one batch reports it once.
    pub async fn graphql(
        &self,
        host: &str,
        operation: &'static str,
        query: String,
        variables: Value,
        allow_reserve: bool,
    ) -> Result<GraphQlAnswer> {
        let mut rest = Rest::send(host, operation, Method::Post, "graphql");
        rest.body = Some(json!({ "query": query, "variables": variables }));
        rest.allow_reserve = allow_reserve || is_interactive();
        let Exchange { response, account } = self.exchange(&rest, "graphql").await?;
        let body: Option<Value> = serde_json::from_str(&response.body).ok();
        let errors = graphql_errors(&response.body);
        if !(200..300).contains(&response.status) || response.truncated || body.is_none() {
            let host = normalize_host(host);
            return Err(match response.status {
                404 => Error::NotFound {
                    host,
                    operation,
                    github_errors: Vec::new(),
                    account,
                    repository_visible: false,
                },
                status => Error::Response {
                    host,
                    operation,
                    status,
                    errors: if errors.is_empty() {
                        rest_errors(&response.body)
                    } else {
                        errors
                    },
                    data: None,
                },
            });
        }
        let data = body
            .and_then(|mut body| body.get_mut("data").map(Value::take))
            .unwrap_or_default();
        Ok(GraphQlAnswer {
            data,
            errors,
            status: response.status,
            date: response.header("date").and_then(time::parse_http_date),
            account,
        })
    }

    /// Runs a named operation; any error in the answer fails it.
    pub async fn query(
        &self,
        host: &str,
        operation: &'static str,
        document: &str,
        variables: Value,
    ) -> Result<Value> {
        let answer = self
            .graphql(
                host,
                operation,
                documents::document(document),
                variables,
                false,
            )
            .await?;
        if answer.errors.is_empty() {
            Ok(answer.data)
        } else {
            Err(answer_error(host, operation, answer))
        }
    }

    /// Joins the lookups of one document asked within `window` into one request per host.
    pub async fn batched(
        &self,
        host: &str,
        operation: &'static str,
        document: &'static str,
        input: Map<String, Value>,
        window: Duration,
        size: usize,
    ) -> Result<Value> {
        let reserve = is_interactive();
        let key = (normalize_host(host), document, reserve);
        let (send, receive) = oneshot::channel();
        let first = {
            let mut batches = lock(&self.shared.batches);
            let waiting = batches.entry(key.clone()).or_default();
            waiting.push((input, send));
            waiting.len() == 1
        };
        if first {
            let github = self.clone();
            tokio::spawn(async move {
                tokio::time::sleep(window).await;
                let waiting = lock(&github.shared.batches)
                    .remove(&key)
                    .unwrap_or_default();
                let (inputs, senders): (Vec<_>, Vec<_>) = waiting.into_iter().unzip();
                let request = github.query_batch(&key.0, operation, document, &inputs, size);
                let results = if reserve {
                    interactive(request).await
                } else {
                    request.await
                };
                for (sender, result) in senders.into_iter().zip(results) {
                    let _ = sender.send(result);
                }
            });
        }
        receive
            .await
            .unwrap_or_else(|_| Err(Error::read(operation, "the batched request was abandoned")))
    }

    /// Runs `document` for every input in as few requests as `size` allows. Each input gets its
    /// own outcome: an alias GitHub could not resolve fails alone.
    pub async fn query_batch(
        &self,
        host: &str,
        operation: &'static str,
        document: &str,
        inputs: &[Map<String, Value>],
        size: usize,
    ) -> Vec<Result<Value>> {
        let mut out = Vec::with_capacity(inputs.len());
        for chunk in inputs.chunks(size.max(1)) {
            let (query, variables) = documents::batch(document, chunk);
            match self
                .graphql(host, operation, query, Value::Object(variables), false)
                .await
            {
                Err(error) => out.extend(chunk.iter().map(|_| Err(error.clone()))),
                Ok(answer) => {
                    for index in 0..chunk.len() {
                        let prefix = format!("_{index}_");
                        let errors: Vec<GqlError> = answer
                            .errors
                            .iter()
                            .filter_map(|error| {
                                let root = error.path.first()?.as_str()?.strip_prefix(&prefix)?;
                                let mut own = error.clone();
                                own.path[0] = Value::from(root);
                                Some(own)
                            })
                            .collect();
                        // An error without a path belongs to the whole request.
                        let global = answer.errors.iter().any(|error| error.path.is_empty());
                        let data = documents::unbatch(&answer.data, index);
                        out.push(if errors.is_empty() && !global {
                            Ok(data)
                        } else {
                            Err(answer_error(
                                host,
                                operation,
                                GraphQlAnswer {
                                    data,
                                    errors: if errors.is_empty() {
                                        answer.errors.clone()
                                    } else {
                                        errors
                                    },
                                    status: answer.status,
                                    date: answer.date,
                                    account: answer.account.clone(),
                                },
                            ))
                        });
                    }
                }
            }
        }
        out
    }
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

/// GitHub's `message` and `errors` of a refused REST request.
fn rest_errors(body: &str) -> Vec<GqlError> {
    let Ok(body) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    let text = |value: &Value, key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    let details = body["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|error| {
            error
                .as_str()
                .map(str::to_owned)
                .or_else(|| text(error, "message"))
                .or_else(|| {
                    Some(format!(
                        "{} {}",
                        text(error, "field")?,
                        text(error, "code")?
                    ))
                })
        });
    text(&body, "message")
        .into_iter()
        .chain(details)
        .map(|message| GqlError {
            message,
            ..GqlError::default()
        })
        .collect()
}
