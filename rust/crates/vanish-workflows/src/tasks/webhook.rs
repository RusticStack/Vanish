//! Tasks started by a webhook request: admission, dedupe, the queue and the delivery log.

use std::collections::{HashMap, hash_map::Entry};

use indexmap::IndexMap;
use vanish_contracts as wire;
use vanish_db::rusqlite::{Connection, OptionalExtension as _, Transaction, params};
use wire::ScheduledTaskSchedule as Schedule;
use wire::ScheduledTaskWebhookDeliveryOutcome as Outcome;

use super::run::{Ran, Trigger, command_id, message_id};
use super::store::{self, Record};
use super::{ScheduledTasks, TaskError, thread_mode};
use crate::hook::{self, Request, filter, template};
use crate::time;

/// What providers take in one message, counted as the clients count it (UTF-16).
const MAX_PROMPT: usize = 120_000;
const PROMPT_TOO_LONG: &str = "The filled-in prompt is too long.";
const PER_MINUTE: usize = 60;
const LOGS_PER_MINUTE: usize = 10;
const MAX_QUEUED: i64 = 20;
const DEFAULT_WINDOW_SECONDS: u64 = 120;
const REPLAY_KEPT_MS: i64 = 7 * 24 * 60 * 60 * 1000;
const LOG_BYTES: usize = 64 * 1024;

/// A request to a task's webhook URL.
#[derive(Debug, Clone)]
pub struct HookCall {
    pub task_id: String,
    pub token: String,
    pub method: String,
    pub path: String,
    pub query: String,
    pub headers: IndexMap<String, String>,
    pub body: Vec<u8>,
}

/// What became of a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Delivered {
    NotFound,
    Disabled,
    RejectedSignature,
    RateLimited {
        queue_full: bool,
    },
    Accepted {
        delivery_id: String,
        outcome: &'static str,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Limit {
    Run,
    Rejected,
    DedupeLog,
    FilteredLog,
}

#[derive(Default)]
struct Window {
    at: Vec<i64>,
    reported: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    Allowed,
    /// The first turned away since one was allowed, which is the one worth logging.
    FirstRejected,
    Rejected,
}

/// Sliding one-minute windows, one per task and kind.
#[derive(Default)]
pub struct Rates(HashMap<(String, Limit), Window>);

impl Rates {
    fn window(&mut self, task: &str, limit: Limit, now: i64) -> &mut Window {
        let window = self.0.entry((task.to_owned(), limit)).or_default();
        window.at.retain(|at| now - at < 60_000);
        window
    }

    fn take(&mut self, task: &str, limit: Limit, now: i64) -> Slot {
        let max = match limit {
            Limit::Run | Limit::Rejected => PER_MINUTE,
            Limit::DedupeLog | Limit::FilteredLog => LOGS_PER_MINUTE,
        };
        let window = self.window(task, limit, now);
        if window.at.len() < max {
            window.at.push(now);
            window.reported = false;
            Slot::Allowed
        } else if window.reported {
            Slot::Rejected
        } else {
            window.reported = true;
            Slot::FirstRejected
        }
    }

    fn refund(&mut self, task: &str, at: i64) {
        if let Some(window) = self.0.get_mut(&(task.to_owned(), Limit::Rejected))
            && let Some(index) = window.at.iter().position(|taken| *taken == at)
        {
            window.at.remove(index);
        }
    }

    pub fn forget(&mut self, task: &str) {
        self.0.retain(|(id, _), _| id != task);
    }
}

fn truncate_bytes(text: &str, max: usize) -> (&str, bool) {
    if text.len() <= max {
        return (text, false);
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (text.get(..end).unwrap_or_default(), true)
}

fn truncate_utf16(text: &str, max: usize) -> String {
    let mut units = 0;
    text.chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= max
        })
        .collect()
}

fn too_long(prompt: &str) -> bool {
    prompt.trim().encode_utf16().count() > MAX_PROMPT
}

fn outcome_name(outcome: Outcome) -> String {
    serde_json::to_value(outcome)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// One row of the delivery log.
#[derive(Default)]
struct Log<'a> {
    verified: bool,
    missing: &'a [String],
    prompt: Option<&'a str>,
    error: Option<&'a str>,
}

struct Logger {
    delivery_id: String,
    task_id: String,
    received_at: String,
    request: Request,
    body_bytes: usize,
}

impl Logger {
    fn log(&self, tx: &Transaction<'_>, outcome: Outcome, log: Log<'_>) -> Result<(), TaskError> {
        let headers = hook::redact_headers(&self.request.headers);
        let (body, body_truncated) = truncate_bytes(&self.request.body_text, LOG_BYTES);
        let bucket = match (outcome, log.error) {
            (Outcome::Filtered, _) => 1,
            (Outcome::Duplicate | Outcome::Coalesced | Outcome::RateLimited, _)
            | (_, Some(PROMPT_TOO_LONG)) => 2,
            _ => 0,
        };
        let record = serde_json::json!({
            "id": self.delivery_id,
            "taskId": self.task_id,
            "receivedAt": self.received_at,
            "method": self.request.method,
            "contentType": headers.get("content-type"),
            "bodyBytes": self.body_bytes,
            "outcome": outcome_name(outcome),
            "signatureVerified": log.verified,
            "pendingWindow": false,
            "missingFields": log.missing,
            "error": log.error,
            "query": hook::redact_query(&self.request.query),
            "headers": headers,
            "body": body,
            "bodyTruncated": body_truncated,
            "renderedPrompt": log.prompt.map(|p| truncate_utf16(p, LOG_BYTES)),
        });
        tx.prepare_cached(
            "INSERT OR REPLACE INTO scheduled_task_deliveries
             (id, task_id, received_at, bucket, record) VALUES (?1, ?2, ?3, ?4, ?5)",
        )?
        .execute(params![
            self.delivery_id,
            self.task_id,
            self.received_at,
            bucket,
            record.to_string()
        ])?;
        let keep = if bucket == 0 { 50 } else { 20 };
        tx.prepare_cached(
            "DELETE FROM scheduled_task_deliveries WHERE task_id = ?1 AND bucket = ?2 AND rowid NOT IN (
                SELECT rowid FROM scheduled_task_deliveries WHERE task_id = ?1 AND bucket = ?2
                ORDER BY received_at DESC, rowid DESC LIMIT ?3)",
        )?
        .execute(params![self.task_id, bucket, keep])?;
        Ok(())
    }
}

fn release_replay(tx: &Transaction<'_>, delivery_id: &str) -> Result<(), TaskError> {
    tx.prepare_cached("DELETE FROM scheduled_task_webhook_replay_keys WHERE delivery_id = ?1")?
        .execute([delivery_id])?;
    Ok(())
}

/// A delivery that will not run: says why in the log and lets the sender's retry in.
fn fail(tx: &Transaction<'_>, delivery_id: &str, reason: &str) -> Result<(), TaskError> {
    tx.prepare_cached(
        "UPDATE scheduled_task_deliveries
         SET record = json_set(record, '$.outcome', 'dispatch_failed', '$.error', ?2)
         WHERE id = ?1",
    )?
    .execute(params![delivery_id, reason])?;
    tx.prepare_cached("DELETE FROM scheduled_task_queue WHERE delivery_id = ?1")?
        .execute([delivery_id])?;
    release_replay(tx, delivery_id)
}

/// The dedupe key a template gives for a request; empty when a value is missing.
fn dedupe_key(template: Option<&str>, request: &Request) -> String {
    let Some(template) = template else {
        return String::new();
    };
    let rendered = template::render(template, request, "", true);
    if !rendered.missing.is_empty() || rendered.prompt.is_empty() {
        return String::new();
    }
    hook::sha256_hex(&rendered.prompt)
}

fn has_replay(tx: &Transaction<'_>, task: &str, key: &str, now: i64) -> Result<bool, TaskError> {
    if key.is_empty() {
        return Ok(false);
    }
    Ok(tx
        .prepare_cached(
            "SELECT 1 FROM scheduled_task_webhook_replay_keys
             WHERE task_id = ?1 AND replay_key = ?2 AND expires_at > ?3",
        )?
        .exists(params![task, key, now])?)
}

fn claim_replay(
    tx: &Transaction<'_>,
    task: &str,
    key: &str,
    delivery_id: &str,
    now: i64,
) -> Result<(), TaskError> {
    if key.is_empty() {
        return Ok(());
    }
    tx.prepare_cached("DELETE FROM scheduled_task_webhook_replay_keys WHERE expires_at <= ?1")?
        .execute([now])?;
    tx.prepare_cached(
        "INSERT INTO scheduled_task_webhook_replay_keys (task_id, replay_key, delivery_id, expires_at)
         VALUES (?1, ?2, ?3, ?4)",
    )?
    .execute(params![task, key, delivery_id, now + REPLAY_KEPT_MS])?;
    Ok(())
}

struct Queued {
    delivery_id: String,
    task_created_at: String,
    prompt: Option<String>,
    request: String,
}

fn next_queued(c: &Connection, task: &str) -> Result<Option<Queued>, TaskError> {
    Ok(c.prepare_cached(
        "SELECT delivery_id, task_created_at, prompt, request FROM scheduled_task_queue
         WHERE task_id = ?1 AND state = 'dispatching' ORDER BY due_at, rowid LIMIT 1",
    )?
    .query_row([task], |row| {
        Ok(Queued {
            delivery_id: row.get(0)?,
            task_created_at: row.get(1)?,
            prompt: row.get(2)?,
            request: row.get(3)?,
        })
    })
    .optional()?)
}

impl ScheduledTasks {
    /// Takes one request. It answers as soon as the delivery is stored; the run follows.
    pub async fn trigger_webhook(&self, call: HookCall) -> Result<Delivered, TaskError> {
        let now = self.now().timestamp();
        let (tasks, at) = (self.clone(), time::millis(now));
        let delivery_id = format!("delivery:{}", uuid::Uuid::new_v4());
        let delivered = self
            .inner
            .db
            .write(move |tx| {
                let logger = Logger {
                    delivery_id,
                    task_id: call.task_id.clone(),
                    received_at: time::iso(now),
                    body_bytes: call.body.len(),
                    request: Request {
                        method: call.method.clone(),
                        path: call.path.clone(),
                        query: call.query.clone(),
                        headers: call.headers.clone(),
                        body_text: String::from_utf8_lossy(&call.body).into_owned(),
                    },
                };
                tasks.admit(tx, &logger, &call, at)
            })
            .await?;
        // Accepted deliveries may wait in a queue or a window.
        self.start_worker(&delivered.1);
        self.inner.wake.notify_one();
        Ok(delivered.0)
    }

    fn take(&self, task: &str, limit: Limit, now: i64) -> Slot {
        self.memory().rates.take(task, limit, now)
    }

    fn admit(
        &self,
        tx: &Transaction<'_>,
        logger: &Logger,
        call: &HookCall,
        now: i64,
    ) -> Result<(Delivered, String), TaskError> {
        let id = call.task_id.as_str();
        let answer = |delivered: Delivered| Ok((delivered, id.to_owned()));
        // A wrong token reads like an unknown hook, so the URL does not say which exist.
        let Some(record) = store::load(tx, id)?.filter(|r| {
            r.token
                .as_ref()
                .is_some_and(|t| hook::same_secret(&call.token, t))
        }) else {
            return answer(Delivered::NotFound);
        };
        let task = &record.task;
        let Schedule::Webhook(webhook) = &task.schedule else {
            return answer(Delivered::NotFound);
        };
        let limited = |queue_full: bool| answer(Delivered::RateLimited { queue_full });
        let accepted = |outcome: &'static str| {
            answer(Delivered::Accepted {
                delivery_id: logger.delivery_id.clone(),
                outcome,
            })
        };
        // Floods are turned away before signature work or log writes; a valid request gives
        // its place back.
        let slot = self.take(id, Limit::Rejected, now);
        if slot != Slot::Allowed {
            if slot == Slot::FirstRejected {
                logger.log(tx, Outcome::RateLimited, Log::default())?;
            }
            return limited(false);
        }
        if !task.enabled {
            logger.log(tx, Outcome::Disabled, Log::default())?;
            return answer(Delivered::Disabled);
        }
        let verified = webhook.signature.is_some();
        if let Some(signature) = &webhook.signature {
            let fits = record.secret.as_ref().is_some_and(|secret| {
                hook::verify_signature(signature, secret, &call.headers, &call.body)
            });
            if !fits {
                logger.log(tx, Outcome::RejectedSignature, Log::default())?;
                return answer(Delivered::RejectedSignature);
            }
        }
        let refund = || self.memory().rates.refund(id, now);
        if let Some(reason) = filter::failed(
            webhook.filters.as_deref().unwrap_or_default(),
            &logger.request,
        ) {
            if self.take(id, Limit::FilteredLog, now) == Slot::Allowed {
                let log = Log {
                    verified,
                    error: Some(&reason),
                    ..Log::default()
                };
                logger.log(tx, Outcome::Filtered, log)?;
            }
            refund();
            return accepted("filtered");
        }
        let dedupe = webhook.dedupe.as_ref();
        let full = {
            let mut memory = self.memory();
            memory.rates.window(id, Limit::Run, now).at.len() >= PER_MINUTE
        };
        if dedupe.is_none() && full {
            if self.take(id, Limit::Run, now) == Slot::FirstRejected {
                logger.log(tx, Outcome::RateLimited, Log::default())?;
            }
            return limited(false);
        }
        let queued: i64 = tx
            .prepare_cached("SELECT COUNT(*) FROM scheduled_task_queue WHERE task_id = ?1")?
            .query_row([id], |row| row.get(0))?;
        // Capacity first, so a refused request takes no place in the minute.
        let reserve = || -> Result<Option<Delivered>, TaskError> {
            if queued >= MAX_QUEUED {
                return Ok(Some(Delivered::RateLimited { queue_full: true }));
            }
            let slot = self.take(id, Limit::Run, now);
            if slot == Slot::FirstRejected {
                logger.log(tx, Outcome::RateLimited, Log::default())?;
            }
            Ok((slot != Slot::Allowed).then_some(Delivered::RateLimited { queue_full: false }))
        };
        let request = serde_json::to_string(&logger.request)
            .map_err(|e| TaskError::new(format!("Could not store the webhook request: {e}"), id))?;
        let replay_key = dedupe_key(
            dedupe.and_then(|d| d.replay_key.as_deref()),
            &logger.request,
        );
        let log_duplicate = || -> Result<(), TaskError> {
            if self.take(id, Limit::DedupeLog, now) == Slot::Allowed {
                let log = Log {
                    verified,
                    ..Log::default()
                };
                logger.log(tx, Outcome::Duplicate, log)?;
            }
            Ok(())
        };
        if dedupe.is_some() && has_replay(tx, id, &replay_key, now)? {
            log_duplicate()?;
            refund();
            return accepted("duplicate");
        }
        let coalesce_key = dedupe_key(
            dedupe.and_then(|d| d.coalesce_key.as_deref()),
            &logger.request,
        );
        if let Some(dedupe) = dedupe.filter(|_| !coalesce_key.is_empty()) {
            let open: Option<String> = tx
                .prepare_cached(
                    "SELECT delivery_id FROM scheduled_task_queue
                     WHERE task_id = ?1 AND coalesce_key = ?2 AND state = 'pending' AND due_at > ?3",
                )?
                .query_row(params![id, coalesce_key, now], |row| row.get(0))
                .optional()?;
            if let Some(owner) = open {
                claim_replay(tx, id, &replay_key, &owner, now)?;
                tx.prepare_cached(
                    "UPDATE scheduled_task_queue SET request = ?2 WHERE delivery_id = ?1",
                )?
                .execute(params![owner, request])?;
                // The window's row shows the request that will run.
                let (body, truncated) = truncate_bytes(&logger.request.body_text, LOG_BYTES);
                tx.prepare_cached(
                    "UPDATE scheduled_task_deliveries SET record = json_set(record,
                        '$.body', ?2, '$.bodyTruncated', json(?3), '$.bodyBytes', ?4,
                        '$.query', ?5, '$.headers', json(?6)) WHERE id = ?1",
                )?
                .execute(params![
                    owner,
                    body,
                    truncated.to_string(),
                    logger.body_bytes as i64,
                    hook::redact_query(&logger.request.query),
                    serde_json::to_string(&hook::redact_headers(&logger.request.headers))
                        .unwrap_or_default(),
                ])?;
                if self.take(id, Limit::DedupeLog, now) == Slot::Allowed {
                    let log = Log {
                        verified,
                        ..Log::default()
                    };
                    logger.log(tx, Outcome::Coalesced, log)?;
                }
                return accepted("coalesced");
            }
            if let Some(refused) = reserve()? {
                refund();
                return answer(refused);
            }
            refund();
            claim_replay(tx, id, &replay_key, &logger.delivery_id, now)?;
            tx.prepare_cached(
                "UPDATE scheduled_task_queue SET state = 'dispatching'
                 WHERE task_id = ?1 AND coalesce_key = ?2 AND state = 'pending' AND due_at <= ?3",
            )?
            .execute(params![id, coalesce_key, now])?;
            let window = dedupe
                .coalesce_window_seconds
                .unwrap_or(DEFAULT_WINDOW_SECONDS);
            tx.prepare_cached(
                "INSERT INTO scheduled_task_queue
                 (delivery_id, task_id, task_created_at, coalesce_key, due_at, state, request)
                 VALUES (?1, ?2, ?3, ?4, ?5, 'pending', ?6)",
            )?
            .execute(params![
                logger.delivery_id,
                id,
                task.created_at,
                coalesce_key,
                now + i64::try_from(window * 1000).unwrap_or(i64::MAX / 2),
                request
            ])?;
            let log = Log {
                verified,
                ..Log::default()
            };
            logger.log(tx, Outcome::Accepted, log)?;
            return accepted("accepted");
        }
        let rendered =
            template::render(&task.prompt, &logger.request, &hook::new_frame_id(), false);
        let log = Log {
            verified,
            missing: &rendered.missing,
            prompt: Some(&rendered.prompt),
            error: None,
        };
        if too_long(&rendered.prompt) {
            logger.log(
                tx,
                Outcome::DispatchFailed,
                Log {
                    error: Some(PROMPT_TOO_LONG),
                    ..log
                },
            )?;
            return accepted("prompt_too_long");
        }
        refund();
        if let Some(refused) = reserve()? {
            return answer(refused);
        }
        claim_replay(tx, id, &replay_key, &logger.delivery_id, now)?;
        tx.prepare_cached(
            "INSERT INTO scheduled_task_queue
             (delivery_id, task_id, task_created_at, due_at, state, prompt, request)
             VALUES (?1, ?2, ?3, ?4, 'dispatching', ?5, ?6)",
        )?
        .execute(params![
            logger.delivery_id,
            id,
            task.created_at,
            now,
            rendered.prompt,
            request
        ])?;
        logger.log(tx, Outcome::Accepted, log)?;
        accepted("accepted")
    }

    /// Ends the coalescing windows that are over and names the tasks with work queued.
    pub(super) async fn close_windows(
        &self,
        now: jiff::Timestamp,
    ) -> Result<Vec<String>, TaskError> {
        let now = time::millis(now);
        let tasks = |c: &Connection| -> Result<Vec<String>, TaskError> {
            let mut statement = c.prepare_cached(
                "SELECT DISTINCT task_id FROM scheduled_task_queue WHERE state = 'dispatching'",
            )?;
            let rows = statement.query_map([], |row| row.get(0))?;
            Ok(rows.collect::<Result<_, _>>()?)
        };
        // Looked at before writing: an idle timer makes no write.
        let due = self
            .inner
            .db
            .read(move |c| {
                Ok::<_, TaskError>(
                    c.prepare_cached(
                        "SELECT 1 FROM scheduled_task_queue WHERE state = 'pending' AND due_at <= ?1",
                    )?
                    .exists([now])?,
                )
            })
            .await?;
        if due {
            self.inner
                .db
                .write(move |tx| {
                    tx.prepare_cached(
                        "UPDATE scheduled_task_queue SET state = 'dispatching'
                         WHERE state = 'pending' AND due_at <= ?1",
                    )?
                    .execute([now])?;
                    Ok::<_, TaskError>(())
                })
                .await?;
        }
        self.inner.db.read(tasks).await
    }

    pub(super) async fn next_window(&self) -> Result<Option<jiff::Timestamp>, TaskError> {
        self.inner
            .db
            .read(|c| {
                let due: Option<i64> = c
                    .prepare_cached(
                        "SELECT MIN(due_at) FROM scheduled_task_queue WHERE state = 'pending'",
                    )?
                    .query_row([], |row| row.get(0))?;
                Ok(due.map(time::from_millis))
            })
            .await
    }

    /// Makes sure one worker is draining a task's queue, in order.
    pub(super) fn start_worker(&self, task: &str) {
        match self.memory().workers.entry(task.to_owned()) {
            Entry::Occupied(mut running) => {
                *running.get_mut() = true;
                return;
            }
            Entry::Vacant(free) => {
                free.insert(false);
            }
        }
        let tasks = self.clone();
        let task = task.to_owned();
        tokio::spawn(async move {
            loop {
                if let Err(error) = tasks.drain(&task).await {
                    tracing::warn!(%error, task, "could not run a webhook delivery");
                }
                let mut memory = tasks.memory();
                match memory.workers.get_mut(&task) {
                    Some(again) if *again => *again = false,
                    _ => {
                        memory.workers.remove(&task);
                        break;
                    }
                }
            }
        });
    }

    async fn drain(&self, task_id: &str) -> Result<(), TaskError> {
        loop {
            let id = task_id.to_owned();
            let Some(queued) = self.inner.db.read(move |c| next_queued(c, &id)).await? else {
                return Ok(());
            };
            self.deliver(task_id, queued).await?;
        }
    }

    async fn deliver(&self, task_id: &str, queued: Queued) -> Result<(), TaskError> {
        let record = self.find(task_id).await?;
        let prompt = match &record {
            None => Err("The task was deleted before this delivery ran."),
            Some(Record { task, .. }) if task.created_at != queued.task_created_at => {
                Err("The task was replaced before this delivery ran.")
            }
            Some(Record { task, .. }) if !matches!(task.schedule, Schedule::Webhook(_)) => {
                Err("The task's trigger changed before this delivery ran.")
            }
            Some(Record { task, .. }) if !task.enabled => {
                Err("The task was paused before this delivery ran.")
            }
            Some(Record { task, .. }) => match &queued.prompt {
                Some(prompt) => Ok(prompt.clone()),
                // A window renders when it closes, with the prompt as it is then.
                None => serde_json::from_str::<Request>(&queued.request)
                    .map_err(|_| "The pending webhook payload could not be prepared.")
                    .and_then(|request| {
                        let frame = hook::new_frame_id();
                        let rendered = template::render(&task.prompt, &request, &frame, false);
                        if too_long(&rendered.prompt) {
                            Err(PROMPT_TOO_LONG)
                        } else {
                            Ok(rendered.prompt)
                        }
                    }),
            },
        };
        let delivery_id = queued.delivery_id;
        let failed = match prompt {
            Err(reason) => Some(reason),
            Ok(prompt) => {
                self.memory().starting.insert(task_id.to_owned());
                let trigger = Trigger::Webhook {
                    delivery_id: delivery_id.clone(),
                    prompt,
                };
                let ran = self.run_held(task_id, trigger).await;
                self.memory().starting.remove(task_id);
                match ran {
                    Ok(Ran::Done { failed: false, .. }) => None,
                    Ok(Ran::Done { .. }) => Some("The run failed to start."),
                    Ok(Ran::Refused(reason)) => Some(reason),
                    Err(error) => {
                        tracing::warn!(%error, task = task_id, "webhook dispatch failed");
                        Some("The run failed to start.")
                    }
                }
            }
        };
        self.inner
            .db
            .write(move |tx| {
                if let Some(reason) = failed {
                    fail(tx, &delivery_id, reason)?;
                }
                // Whatever happened, this delivery is done with the queue.
                tx.prepare_cached("DELETE FROM scheduled_task_queue WHERE delivery_id = ?1")?
                    .execute([&delivery_id])?;
                Ok::<_, TaskError>(())
            })
            .await?;
        self.changed();
        Ok(())
    }

    /// Deliveries a stopped server had not finished.
    pub(super) async fn recover_queue(&self) -> Result<(), TaskError> {
        let interrupted: Vec<(String, String)> = self
            .inner
            .db
            .read(|c| {
                let mut statement = c.prepare_cached(
                    "SELECT delivery_id, task_id FROM scheduled_task_queue WHERE state = 'running'",
                )?;
                let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
                Ok::<_, TaskError>(rows.collect::<Result<_, _>>()?)
            })
            .await?;
        for (delivery, task) in interrupted {
            let command = command_id(&task, &delivery);
            let sent = self
                .inner
                .host
                .command_thread(&command)
                .await
                .ok()
                .flatten();
            let message = message_id(&task, &delivery);
            self.inner
                .db
                .write(move |tx| {
                    let Some(thread) = sent else {
                        tx.prepare_cached(
                            "UPDATE scheduled_task_queue SET state = 'dispatching'
                             WHERE delivery_id = ?1",
                        )?
                        .execute([&delivery])?;
                        return Ok::<_, TaskError>(());
                    };
                    tx.prepare_cached("DELETE FROM scheduled_task_queue WHERE delivery_id = ?1")?
                        .execute([&delivery])?;
                    let Some(mut record) = store::load(tx, &task)? else {
                        return Ok(());
                    };
                    if record.delivery_id.as_ref() == Some(&delivery) {
                        if record.task.thread_id.is_none()
                            && thread_mode(&record.task) != wire::ScheduledTaskThreadMode::NewThread
                        {
                            record.task.thread_id = Some(thread.clone());
                        }
                        record.task.last_run_status = wire::ScheduledTaskRunStatus::Succeeded;
                        record.task.last_run_error = None;
                        record.task.run_count += 1;
                        record.pending_outcome = Some((thread, message));
                        store::save(tx, &record)?;
                    }
                    Ok(())
                })
                .await?;
        }
        for task in self.close_windows(self.now().timestamp()).await? {
            self.start_worker(&task);
        }
        Ok(())
    }

    pub async fn list_webhook_deliveries(
        &self,
        input: wire::ScheduledTaskListWebhookDeliveriesInput,
    ) -> Result<wire::ScheduledTaskListWebhookDeliveriesResult, TaskError> {
        let (id, any) = (input.id.as_str().to_owned(), input.accept_any_outcome);
        let deliveries = self
            .inner
            .db
            .read(move |c| deliveries(c, &id, None, any == Some(true)))
            .await?;
        Ok(wire::ScheduledTaskListWebhookDeliveriesResult {
            deliveries: decode(deliveries)?,
        })
    }

    pub async fn get_webhook_delivery(
        &self,
        input: wire::ScheduledTaskGetWebhookDeliveryInput,
    ) -> Result<wire::ScheduledTaskGetWebhookDeliveryResult, TaskError> {
        let id = input.id.as_str().to_owned();
        let delivery = input.delivery_id.as_str().to_owned();
        let any = input.accept_any_outcome == Some(true);
        let found = self
            .inner
            .db
            .read(move |c| deliveries(c, &id, Some(&delivery), any))
            .await?;
        let delivery = decode(found)?
            .into_iter()
            .next()
            .ok_or_else(|| TaskError::new("Webhook delivery not found.", input.id.as_str()))?;
        Ok(wire::ScheduledTaskGetWebhookDeliveryResult { delivery })
    }
}

/// Log rows, newest first. Without `any`, only the outcomes every client knows.
fn deliveries(
    c: &Connection,
    task: &str,
    delivery: Option<&str>,
    any: bool,
) -> Result<Vec<String>, TaskError> {
    let mut statement = c.prepare_cached(
        "SELECT json_set(d.record, '$.pendingWindow', json(CASE WHEN
                d.record ->> 'outcome' = 'accepted' AND EXISTS (
                    SELECT 1 FROM scheduled_task_queue q WHERE q.delivery_id = d.id
                    AND q.coalesce_key IS NOT NULL AND q.state IN ('pending', 'dispatching'))
                THEN 'true' ELSE 'false' END))
         FROM scheduled_task_deliveries d
         WHERE d.task_id = ?1 AND (?2 IS NULL OR d.id = ?2) AND (?3 OR d.record ->> 'outcome' IN
            ('accepted', 'dispatch_failed', 'rejected_signature', 'disabled', 'rate_limited'))
         ORDER BY d.received_at DESC, d.rowid DESC",
    )?;
    let rows = statement.query_map(params![task, delivery, any], |row| row.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn decode<T: serde::de::DeserializeOwned>(rows: Vec<String>) -> Result<Vec<T>, TaskError> {
    rows.iter()
        .map(|row| {
            serde_json::from_str(row).map_err(|error| TaskError {
                message: format!("Could not load webhook delivery: {error}"),
                task_id: None,
            })
        })
        .collect()
}
