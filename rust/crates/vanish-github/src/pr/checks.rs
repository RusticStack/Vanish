//! Check logs, re-runs and the cheap revalidation of an open pull request's checks.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;

use super::api::{PullApi, Target};
use crate::api::{Method, Rest};
use crate::cache::{Bounded, lock};
use crate::error::{Error, Result};
use crate::model::*;
use crate::value::*;

const LOG_MAX_BYTES: usize = 16 * 1024 * 1024;
const LOG_TAIL_MAX_CHARS: usize = 32_000;
const HELD_AGE: Duration = Duration::from_secs(5 * 60);
const ENTRY_AGE: Duration = Duration::from_secs(30 * 60);
const MAX_PAGES: usize = 100;

const NOT_A_JOB: &str = "This check is not a GitHub Actions job, so GitHub cannot re-run it.";
const ONE_JOB_AT_A_TIME: &str =
    "GitHub re-runs one job of a run at a time. Re-run this one after the other finishes.";

/// The job id of a check's GitHub Actions URL.
#[must_use]
pub fn actions_job_id(url: &str) -> Option<&str> {
    let digits = |text: &str| -> Option<usize> {
        let length = text.bytes().take_while(u8::is_ascii_digit).count();
        (length > 0).then_some(length)
    };
    let ends = |text: &str| text.is_empty() || text.starts_with(['/', '?', '#']);
    let job = url.match_indices("/runs/").find_map(|(at, marker)| {
        let rest = &url[at + marker.len()..];
        let rest = &rest[digits(rest)?..];
        let rest = rest.strip_prefix("/job")?;
        let rest = rest.strip_prefix('s').unwrap_or(rest).strip_prefix('/')?;
        let length = digits(rest)?;
        ends(&rest[length..]).then(|| &rest[..length])
    });
    job.or_else(|| {
        // A check run's own page: https://host/owner/repo/runs/{id}.
        let mut parts = url.strip_prefix("https://")?.splitn(5, '/');
        let (_host, _owner, _repo) = (parts.next()?, parts.next()?, parts.next()?);
        if parts.next()? != "runs" {
            return None;
        }
        let rest = parts.next()?;
        let length = digits(rest)?;
        ends(&rest[length..]).then(|| &rest[..length])
    })
}

/// The last `lines` lines of a log, where a failure usually is.
#[must_use]
pub fn tail_lines(text: &str, lines: usize) -> (String, bool) {
    let body = text.strip_suffix('\n').unwrap_or(text);
    let mut starts = body.rmatch_indices('\n');
    let start = match lines {
        0 => 0,
        _ => starts.nth(lines - 1).map_or(0, |(at, _)| at + 1),
    };
    let log = &body[start..];
    match log.char_indices().rev().nth(LOG_TAIL_MAX_CHARS - 1) {
        Some((at, _)) if at > 0 => (log[at..].to_owned(), true),
        _ => (log.to_owned(), start > 0),
    }
}

#[derive(Debug, Default)]
struct Validator {
    etag: Option<String>,
    next: bool,
    body: Value,
}

#[derive(Debug, Default)]
struct Entry {
    validators: HashMap<String, Validator>,
    head_sha: Option<String>,
    value: Option<(Checks, tokio::time::Instant)>,
    unsupported: bool,
}

/// What a revalidation hands the full read: workflow runs it already holds for the head.
pub type KnownRuns = Option<(String, Vec<Value>)>;

/// Answers a checks read with conditional requests, which cost no quota while nothing moved.
#[derive(Debug, Clone)]
pub struct Revalidator {
    api: PullApi,
    entries: Arc<Mutex<Bounded<Arc<tokio::sync::Mutex<Entry>>>>>,
}

enum Fetched {
    /// The endpoint cannot be read this way; fall back to the full read.
    Unavailable,
    Page {
        next: bool,
        changed: bool,
    },
}

impl Revalidator {
    #[must_use]
    pub fn new(api: PullApi) -> Self {
        Self {
            api,
            entries: Arc::new(Mutex::new(Bounded::new(128, Some(ENTRY_AGE)))),
        }
    }

    async fn get(&self, host: &str, entry: &mut Entry, path: &str) -> Result<Fetched> {
        let operation = "revalidateChecks";
        let mut rest = Rest::get(host, operation, path);
        rest.if_none_match = entry.validators.get(path).and_then(|v| v.etag.clone());
        let response = match self.api.github().rest(rest).await {
            Ok(response) => response,
            Err(Error::NotFound { .. }) => {
                entry.unsupported = true;
                entry.value = None;
                return Ok(Fetched::Unavailable);
            }
            Err(Error::Response { status, .. }) => {
                entry.unsupported |= matches!(status, 404 | 405 | 501);
                entry.value = None;
                return Ok(Fetched::Unavailable);
            }
            Err(error) => return Err(error),
        };
        if response.status == 304
            && let Some(held) = entry.validators.get(path)
        {
            return Ok(Fetched::Page {
                next: held.next,
                changed: false,
            });
        }
        if response.status != 200 || response.truncated {
            return Err(Error::Response {
                host: host.to_owned(),
                operation,
                status: response.status,
                errors: Vec::new(),
                data: None,
            });
        }
        let next = response.has_next_page();
        let validator = Validator {
            etag: response.header("etag").map(str::to_owned),
            next,
            body: response.json(operation)?,
        };
        entry.validators.insert(path.to_owned(), validator);
        entry.value = None;
        Ok(Fetched::Page {
            next,
            changed: true,
        })
    }

    /// Runs `read` unless every endpoint answered "not modified" and a recent value is held.
    pub async fn checks<F>(&self, t: &Target, read: F) -> Result<Checks>
    where
        F: AsyncFnOnce(KnownRuns) -> Result<(Checks, Option<String>)>,
    {
        let key = format!(
            "{}\0{}\0{}",
            self.api.github().scope(&t.host).await?,
            t.repository,
            t.number
        );
        let entry = {
            let mut entries = lock(&self.entries);
            entries.get(&key).unwrap_or_else(|| {
                let entry = Arc::default();
                entries.put(key, Arc::clone(&entry));
                entry
            })
        };
        let mut entry = entry.lock().await;
        let plain = async |read: F| read(None).await.map(|(checks, _)| checks);
        if entry.unsupported {
            return plain(read).await;
        }
        let root = format!("repos/{}", t.repository);
        let pull = format!("{root}/pulls/{}", t.number);
        let changed = match self.get(&t.host, &mut entry, &pull).await? {
            Fetched::Unavailable => return plain(read).await,
            Fetched::Page { changed, .. } => changed,
        };
        let sha = entry
            .validators
            .get(&pull)
            .and_then(|held| held.body.pointer("/head/sha"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let Some(sha) = sha else {
            return Err(Error::read("revalidateChecks", "no head revision"));
        };
        if changed && entry.head_sha.as_deref() != Some(&sha) {
            entry.validators.retain(|path, _| path == &pull);
            entry.head_sha = Some(sha.clone());
        }
        let runs_path = format!("{root}/actions/runs?head_sha={sha}&event=pull_request");
        let endpoints = [
            format!("{root}/commits/{sha}/check-runs?filter=all"),
            format!("{root}/commits/{sha}/status"),
            runs_path.clone(),
        ];
        let mut run_pages = Vec::new();
        for endpoint in &endpoints {
            for page in 1.. {
                if page > MAX_PAGES {
                    return Err(Error::read("revalidateChecks", "too many pages"));
                }
                let join = if endpoint.contains('?') { '&' } else { '?' };
                let path = format!("{endpoint}{join}per_page=100&page={page}");
                let next = match self.get(&t.host, &mut entry, &path).await? {
                    Fetched::Unavailable => return plain(read).await,
                    Fetched::Page { next, .. } => next,
                };
                if endpoint == &runs_path {
                    run_pages.push(path);
                }
                if !next {
                    break;
                }
            }
        }
        if let Some((held, at)) = &entry.value
            && at.elapsed() < HELD_AGE
        {
            return Ok(held.clone());
        }
        let known = run_pages
            .iter()
            .map(|path| {
                entry
                    .validators
                    .get(path)
                    .and_then(|held| held.body.get("workflow_runs"))
                    .and_then(Value::as_array)
            })
            .collect::<Option<Vec<_>>>()
            .map(|pages| {
                let runs = pages.into_iter().flatten().cloned().collect();
                (sha.clone(), runs)
            });
        let (fresh, head) = read(known).await?;
        // Only a complete read of this very head may answer the next unchanged round.
        entry.value = (fresh.workflow_approvals_required.is_some()
            && head.as_deref() == Some(&sha))
        .then(|| (fresh.clone(), tokio::time::Instant::now()));
        Ok(fresh)
    }
}

struct LocatedJob<'a> {
    check: &'a CheckReference,
    job: Option<&'a str>,
    run: Option<u64>,
    detail: Option<String>,
}

impl PullApi {
    async fn missing_log(&self, t: &Target, job: &str, fallback: String) -> Result<String> {
        let operation = "readCheckRun";
        let root = format!("{}/check-runs/{job}", t.rest_root());
        let read = async |path: String| -> Result<Value> {
            self.github()
                .rest(Rest::get(&t.host, operation, path))
                .await?
                .json(operation)
        };
        let both = tokio::try_join!(
            read(root.clone()),
            read(format!("{root}/annotations?per_page=50"))
        );
        let (run, annotations) = match both {
            Ok(both) => both,
            Err(Error::NotFound { .. } | Error::Response { .. } | Error::Read { .. }) => {
                return Ok(fallback);
            }
            Err(error) => return Err(error),
        };
        let conclusion =
            trimmed(&run, "conclusion").map_or_else(String::new, |c| format!("; it concluded {c}"));
        let mut lines = vec![format!("GitHub returned no log for this job{conclusion}.")];
        let output = run.get("output").unwrap_or(&Value::Null);
        lines.extend([owned(output, "title"), owned(output, "summary")]);
        lines.extend(
            annotations
                .as_array()
                .into_iter()
                .flatten()
                .map(|annotation| {
                    let level = trimmed(annotation, "annotation_level")
                        .map_or_else(String::new, |level| format!("{level}: "));
                    format!("{level}{}", text(annotation, "message"))
                }),
        );
        lines.retain(|line| !line.trim().is_empty());
        Ok(lines.join("\n"))
    }

    async fn check_log(
        &self,
        t: &Target,
        check: &CheckReference,
        lines: usize,
    ) -> Result<CheckLog> {
        let mut out = CheckLog {
            name: check.name.clone(),
            url: check.url.clone(),
            ..CheckLog::default()
        };
        let Some(job) = check.url.as_deref().and_then(actions_job_id) else {
            out.detail = Some(
                "This check is not a GitHub Actions job, so GitHub holds no log for it.".to_owned(),
            );
            return Ok(out);
        };
        let mut rest = Rest::get(
            &t.host,
            "readCheckLog",
            format!("{}/actions/jobs/{job}/logs", t.rest_root()),
        );
        rest.max_bytes = LOG_MAX_BYTES;
        rest.timeout = Duration::from_secs(60);
        match self.github().rest(rest).await {
            Ok(response) => {
                let (log, cut) = tail_lines(&response.body, lines);
                out.log = Some(log);
                out.truncated = cut || response.truncated;
                out.detail = response
                    .truncated
                    .then(|| "The log is too large; this is from its start.".to_owned());
            }
            Err(error @ (Error::NotFound { .. } | Error::Response { .. })) => {
                out.detail = Some(self.missing_log(t, job, error.to_string()).await?);
            }
            Err(error) => return Err(error),
        }
        Ok(out)
    }

    /// The end of each failed job's log.
    pub async fn check_logs(
        &self,
        t: &Target,
        checks: &[CheckReference],
        lines: usize,
    ) -> Result<Vec<CheckLog>> {
        let mut out = Vec::with_capacity(checks.len());
        for chunk in checks.chunks(4) {
            let mut reads = Vec::with_capacity(4);
            for check in chunk {
                reads.push(self.check_log(t, check, lines));
            }
            for read in join_all(reads).await {
                out.push(read?);
            }
        }
        Ok(out)
    }

    async fn post_rerun(&self, t: &Target, path: String) -> Result<Option<String>> {
        let rest = Rest::send(&t.host, "rerunChecks", Method::Post, path);
        match self.github().rest(rest).await {
            Ok(_) => Ok(None),
            Err(error @ (Error::NotFound { .. } | Error::Response { .. })) => {
                Ok(Some(error.to_string()))
            }
            Err(error) => Err(error),
        }
    }

    /// The failed jobs of a run; empty when they cannot all be seen.
    async fn failed_jobs(&self, t: &Target, run: u64) -> Result<HashSet<String>> {
        let operation = "readRunJobs";
        let path = format!(
            "{}/actions/runs/{run}/jobs?filter=latest&per_page=100",
            t.rest_root()
        );
        let body: Result<Value> = match self
            .github()
            .rest(Rest::get(&t.host, operation, path))
            .await
        {
            Ok(response) => response.json(operation),
            Err(error) => Err(error),
        };
        match body {
            Ok(body) => {
                let jobs: Vec<&Value> = list(&body, "jobs").collect();
                if count(&body, "total_count") > jobs.len() as u64 {
                    return Ok(HashSet::new());
                }
                Ok(jobs
                    .iter()
                    .filter(|job| {
                        matches!(
                            text(job, "conclusion"),
                            "failure" | "cancelled" | "timed_out" | "startup_failure"
                        )
                    })
                    .map(|job| count(job, "id").to_string())
                    .collect())
            }
            Err(Error::NotFound { .. } | Error::Response { .. } | Error::Read { .. }) => {
                Ok(HashSet::new())
            }
            Err(error) => Err(error),
        }
    }

    pub async fn rerun_checks(
        &self,
        t: &Target,
        checks: &[CheckReference],
    ) -> Result<Vec<CheckRerun>> {
        let operation = "readCheckJob";
        let mut located = Vec::with_capacity(checks.len());
        for check in checks {
            let job = check.url.as_deref().and_then(actions_job_id);
            let (run, detail) = match job {
                None => (None, Some(NOT_A_JOB.to_owned())),
                Some(job) => {
                    let path = format!("{}/actions/jobs/{job}", t.rest_root());
                    match self
                        .github()
                        .rest(Rest::get(&t.host, operation, path))
                        .await
                    {
                        Ok(response) => match response
                            .json::<Value>(operation)
                            .ok()
                            .and_then(|job| job.get("run_id").and_then(Value::as_u64))
                        {
                            Some(run) => (Some(run), None),
                            None => (None, Some(NOT_A_JOB.to_owned())),
                        },
                        Err(error @ (Error::NotFound { .. } | Error::Response { .. })) => {
                            (None, Some(error.to_string()))
                        }
                        Err(error) => return Err(error),
                    }
                }
            };
            located.push(LocatedJob {
                check,
                job,
                run,
                detail,
            });
        }
        let mut runs: Vec<u64> = Vec::new();
        for run in located.iter().filter_map(|entry| entry.run) {
            if !runs.contains(&run) {
                runs.push(run);
            }
        }
        let mut outcomes: HashMap<&str, Option<String>> = HashMap::new();
        for run in runs {
            let jobs: Vec<&str> = located
                .iter()
                .filter(|entry| entry.run == Some(run))
                .filter_map(|entry| entry.job)
                .collect();
            let Some((first, rest)) = jobs.split_first() else {
                continue;
            };
            if !rest.is_empty() {
                let failed = self.failed_jobs(t, run).await?;
                if failed.len() == jobs.len() && jobs.iter().all(|job| failed.contains(*job)) {
                    let path = format!("{}/actions/runs/{run}/rerun-failed-jobs", t.rest_root());
                    let detail = self.post_rerun(t, path).await?;
                    for job in &jobs {
                        outcomes.insert(job, detail.clone());
                    }
                    continue;
                }
            }
            let path = format!("{}/actions/jobs/{first}/rerun", t.rest_root());
            outcomes.insert(first, self.post_rerun(t, path).await?);
            for job in rest {
                outcomes.insert(job, Some(ONE_JOB_AT_A_TIME.to_owned()));
            }
        }
        Ok(located
            .into_iter()
            .map(|entry| {
                let outcome = match entry.run {
                    None => entry.detail,
                    Some(_) => entry
                        .job
                        .and_then(|job| outcomes.get(job).cloned().flatten()),
                };
                CheckRerun {
                    name: entry.check.name.clone(),
                    rerun: entry.run.is_some() && outcome.is_none(),
                    detail: outcome,
                }
            })
            .collect())
    }
}

/// Runs a handful of futures together, in order.
pub(crate) async fn join_all<F: Future>(futures: Vec<F>) -> Vec<F::Output> {
    let mut pending: Vec<_> = futures.into_iter().map(|f| Some(Box::pin(f))).collect();
    let mut done: Vec<Option<F::Output>> = pending.iter().map(|_| None).collect();
    std::future::poll_fn(|context| {
        let mut waiting = false;
        for (slot, output) in pending.iter_mut().zip(&mut done) {
            if let Some(future) = slot {
                match future.as_mut().poll(context) {
                    std::task::Poll::Ready(value) => {
                        *output = Some(value);
                        *slot = None;
                    }
                    std::task::Poll::Pending => waiting = true,
                }
            }
        }
        if waiting {
            std::task::Poll::Pending
        } else {
            std::task::Poll::Ready(())
        }
    })
    .await;
    done.into_iter().flatten().collect()
}
