//! What reaches a waiting step from outside: signals, answers and withdrawals. Also what a run
//! is noted to have touched.

use std::time::Duration;

use serde::Serialize;
use serde_json::{Map, Value, json};
use vanish_contracts as wire;
use wire::WorkflowRunReferenceOrigin as Origin;
use wire::pull::PullPage;

use super::def::{Ask, Tpl};
use super::store::{self, Run, State, Step};
use super::{Error, Queue, Workflows};
use crate::expr;
use crate::host::RunEventKind;
use crate::schema;
use crate::time;

/// How long a signal is kept for a wait that has not opened, and its id for a retry.
const KEPT: Duration = Duration::from_secs(7 * 24 * 3600);

#[derive(Debug, Clone)]
pub enum Address {
    /// One run's step, or what it will wait for under that name.
    Run { run_id: String, wait: String },
    /// The oldest run of a workflow waiting on a channel.
    Channel { workflow: String, channel: String },
}

#[derive(Debug, Clone, Default)]
pub struct Signal {
    /// A sender's retry with the same id is not a second signal.
    pub id: Option<String>,
    pub answered_by: Option<String>,
    pub answered_by_session: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalResult {
    Delivered,
    Buffered,
    AlreadyDelivered,
}

/// The wait's row and title of an `ask` step.
pub(super) fn question(ask: &Ask, vars: &Map<String, Value>) -> (State, String) {
    let title = expr::text(&ask.title.eval(vars));
    let values: Vec<&str> = ask.choices.iter().map(|c| c.value.as_str()).collect();
    let described: Vec<Value> = ask
        .choices
        .iter()
        .filter(|c| c.description.is_some() || c.require_reason)
        .map(|c| {
            let mut detail = json!({ "value": c.value });
            if let Some(text) = c.description.as_ref().and_then(|d| d.text(vars)) {
                detail["description"] = Value::String(text);
            }
            if c.require_reason {
                detail["requireReason"] = Value::Bool(true);
            }
            detail
        })
        .collect();
    let mut request = json!({ "title": title, "choices": values });
    if !described.is_empty() {
        request["choiceDetails"] = Value::Array(described);
    }
    let value = |tpl: &Option<Tpl>| tpl.as_ref().map(|t| t.eval(vars)).filter(|v| !v.is_null());
    if let Some(Value::Array(links)) = value(&ask.links) {
        let web = |link: &&Value| {
            link["label"].is_string()
                && link["url"]
                    .as_str()
                    .is_some_and(|u| u.starts_with("http://") || u.starts_with("https://"))
        };
        let links: Vec<Value> = links.iter().filter(web).cloned().collect();
        if !links.is_empty() {
            request["links"] = Value::Array(links);
        }
    }
    if let Some(kind) = &ask.kind {
        request["kind"] = Value::String(kind.clone());
    }
    if let Some(data) = value(&ask.data) {
        request["data"] = data;
    }
    let state = State::Ask {
        request,
        kind: ask.kind.clone(),
        needs_reason: ask
            .choices
            .iter()
            .filter(|c| c.require_reason)
            .map(|c| c.value.clone())
            .collect(),
    };
    (state, title)
}

/// What a value becomes when this step takes it, or why it cannot.
fn accept(step: &Step, value: &Value, signal: &Signal, now: &str) -> Result<Value, Error> {
    let name = &step.name;
    let mismatch = |why: &str| {
        Error::Invalid(format!(
            "The value does not fit what {name} waits for. {why}"
        ))
    };
    match &step.state {
        State::Ask {
            request,
            needs_reason,
            ..
        } => {
            let choice = value["choice"]
                .as_str()
                .ok_or_else(|| mismatch("An answer is {choice, reason?}."))?;
            let choices = request["choices"].as_array();
            if !choices.is_some_and(|all| all.iter().any(|c| c == choice)) {
                return Err(mismatch(&format!(
                    "The choices are {}.",
                    request["choices"]
                )));
            }
            let reason = value["reason"].as_str().filter(|r| !r.trim().is_empty());
            if reason.is_none() && needs_reason.iter().any(|c| c == choice) {
                return Err(Error::Invalid(format!(
                    "\"{choice}\" needs a reason. Send one with the answer."
                )));
            }
            // Who sent it and when is said here, not by the sender.
            let mut answer = json!({ "choice": choice });
            if let Some(reason) = value["reason"].as_str() {
                answer["reason"] = Value::String(reason.to_owned());
            }
            if let Some(by) = &signal.answered_by {
                answer["answeredBy"] = Value::String(by.clone());
            }
            if let Some(session) = &signal.answered_by_session {
                answer["answeredBySession"] = Value::String(session.clone());
            }
            answer["answeredAt"] = Value::String(now.to_owned());
            Ok(answer)
        }
        State::Wait { returns } => {
            if let Some(returns) = returns {
                schema::validate(returns, value).map_err(|why| mismatch(&why))?;
            }
            Ok(value.clone())
        }
        State::Pool { .. } => Err(Error::Invalid(format!(
            "{name} waits for a place in a pool, and only the pool lets it in."
        ))),
        _ => Err(mismatch("It does not take signals.")),
    }
}

/// A thing named by a web address. Tabs of one pull request share its reference.
pub(super) fn reference(url: &str) -> wire::WorkflowRunReference {
    let (kind, key, address, url) = match PullPage::parse(url) {
        Some(PullPage {
            host,
            repository,
            number,
            url,
        }) => (
            "pullRequest",
            json!([host, repository, number]).to_string(),
            json!({ "host": host, "repository": repository, "number": number }),
            url,
        ),
        None => ("url", url.to_owned(), json!({ "url": url }), url.to_owned()),
    };
    wire::WorkflowRunReference {
        kind: kind.to_owned(),
        key,
        address,
        title: if kind == "url" {
            url.clone()
        } else {
            String::new()
        },
        url: Some(url),
        state: None,
        steps: Vec::new(),
        origin: Origin::Step,
    }
}

pub(super) fn thread_reference(
    thread: &str,
    environment: Option<&str>,
) -> wire::WorkflowRunReference {
    let mut address = json!({ "threadId": thread });
    if let Some(environment) = environment {
        address["environmentId"] = Value::String(environment.to_owned());
    }
    wire::WorkflowRunReference {
        kind: "thread".to_owned(),
        key: thread.to_owned(),
        address,
        title: String::new(),
        url: None,
        state: None,
        steps: Vec::new(),
        origin: Origin::Step,
    }
}

impl Workflows {
    /// Sends a value to a waiting step.
    pub async fn signal(
        &self,
        address: Address,
        value: Value,
        signal: Signal,
    ) -> Result<SignalResult, Error> {
        self.enabled()?;
        let _gate = self.inner.gate.lock().await;
        let mut queue = Queue::new();
        let result = self
            .signal_locked(address, value, signal, &mut queue)
            .await?;
        self.pump(queue).await;
        Ok(result)
    }

    pub(super) async fn signal_locked(
        &self,
        address: Address,
        value: Value,
        signal: Signal,
        queue: &mut Queue,
    ) -> Result<SignalResult, Error> {
        let (now, stamp) = (self.now_ms(), self.stamp());
        let kept = time::millis(time::after(self.now().timestamp(), KEPT));
        let (result, woken) = self
            .write(move |tx| {
                if let Some(id) = &signal.id {
                    let seen = tx
                        .prepare_cached(
                            "SELECT 1 FROM workflow_signal_ids WHERE id = ?1 AND expires_at > ?2",
                        )?
                        .exists((id, now))?;
                    if seen {
                        return Ok((SignalResult::AlreadyDelivered, None));
                    }
                }
                let target = match &address {
                    Address::Run { run_id, wait } => {
                        let run = store::require(tx, run_id)?;
                        let step = store::step(tx, run_id, wait)?;
                        match step {
                            Some(step) if !step.open() => {
                                return Ok((SignalResult::AlreadyDelivered, None));
                            }
                            Some(step) if step.woke.is_some() => {
                                return Ok((SignalResult::AlreadyDelivered, None));
                            }
                            Some(step) => Some((run.run_id, step)),
                            None => None,
                        }
                    }
                    Address::Channel { workflow, channel } => {
                        waiting(tx, channel, Some(workflow))?.into_iter().next()
                    }
                };
                let result = match target {
                    Some((run_id, mut step)) => {
                        step.woke = Some(accept(&step, &value, &signal, &stamp)?);
                        store::save_step(tx, &run_id, &mut step)?;
                        (SignalResult::Delivered, Some(run_id))
                    }
                    None => {
                        let (run_id, workflow, channel) = match &address {
                            Address::Run { run_id, wait } => (Some(run_id), None, wait),
                            Address::Channel { workflow, channel } => {
                                (None, Some(workflow), channel)
                            }
                        };
                        tx.prepare_cached("DELETE FROM workflow_signals WHERE expires_at <= ?1")?
                            .execute([now])?;
                        // Who sent it travels with it to the wait that takes it up.
                        let held = json!({
                            "value": value,
                            "by": signal.answered_by,
                            "session": signal.answered_by_session,
                            "at": stamp,
                        });
                        tx.prepare_cached(
                            "INSERT INTO workflow_signals
                             (run_id, workflow, channel, value, expires_at)
                             VALUES (?1, ?2, ?3, ?4, ?5)",
                        )?
                        .execute((
                            run_id,
                            workflow,
                            channel,
                            held.to_string(),
                            kept,
                        ))?;
                        (SignalResult::Buffered, None)
                    }
                };
                if let Some(id) = &signal.id {
                    tx.prepare_cached("DELETE FROM workflow_signal_ids WHERE expires_at <= ?1")?
                        .execute([now])?;
                    tx.prepare_cached(
                        "INSERT OR REPLACE INTO workflow_signal_ids (id, expires_at)
                         VALUES (?1, ?2)",
                    )?
                    .execute((id, kept))?;
                }
                Ok(result)
            })
            .await?;
        queue.extend(woken);
        self.changed();
        Ok(result)
    }

    /// A signal kept from before this wait opened.
    pub(super) async fn buffered(
        &self,
        run: &Run,
        name: &str,
        step: &Step,
    ) -> Result<Option<Value>, Error> {
        let (run_id, workflow, name) = (run.run_id.clone(), run.workflow.clone(), name.to_owned());
        let (step, now) = (step.clone(), self.now_ms());
        self.write(move |tx| {
            let held: Vec<(i64, String)> = tx
                .prepare_cached(
                    "SELECT rowid, value FROM workflow_signals WHERE expires_at > ?1 AND
                     ((run_id = ?2 AND channel = ?3) OR (workflow = ?4 AND channel = ?5))
                     ORDER BY rowid",
                )?
                .query_map((now, &run_id, &name, &workflow, &step.channel), |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?
                .collect::<Result<_, _>>()?;
            for (row, text) in held {
                tx.prepare_cached("DELETE FROM workflow_signals WHERE rowid = ?1")?
                    .execute([row])?;
                let held: Value = store::decode(&text)?;
                let signal = Signal {
                    answered_by: held["by"].as_str().map(str::to_owned),
                    answered_by_session: held["session"].as_str().map(str::to_owned),
                    ..Signal::default()
                };
                let at = held["at"].as_str().unwrap_or_default();
                // One that does not fit is dropped, as a signal to no one.
                if let Ok(value) = accept(&step, &held["value"], &signal, at) {
                    return Ok(Some(value));
                }
            }
            Ok(None)
        })
        .await
    }

    /// Wakes every run waiting on a channel and says how many.
    pub(super) async fn signal_all_locked(
        &self,
        channel: &str,
        workflow: Option<&str>,
        value: Value,
        queue: &mut Queue,
    ) -> Result<u64, Error> {
        let (channel, workflow) = (channel.to_owned(), workflow.map(str::to_owned));
        let stamp = self.stamp();
        let woken = self
            .write(move |tx| {
                let mut woken = Vec::new();
                for (run_id, mut step) in waiting(tx, &channel, workflow.as_deref())? {
                    if let Ok(value) = accept(&step, &value, &Signal::default(), &stamp) {
                        step.woke = Some(value);
                        store::save_step(tx, &run_id, &mut step)?;
                        woken.push(run_id);
                    }
                }
                Ok(woken)
            })
            .await?;
        let count = woken.len() as u64;
        queue.extend(woken);
        self.changed();
        Ok(count)
    }

    /// Answers an open question. A question takes one answer.
    pub async fn answer(
        &self,
        input: wire::WorkflowAnswerInput,
        answered_by: Option<String>,
        answered_by_session: Option<String>,
    ) -> Result<SignalResult, Error> {
        self.enabled()?;
        let (run_id, name) = (input.run_id.clone(), input.name.clone());
        let step = self
            .read(move |c| {
                store::require(c, &run_id)?;
                store::step(c, &run_id, &name)
            })
            .await?;
        if !step.is_some_and(|s| matches!(s.state, State::Ask { .. })) {
            return Err(Error::Invalid(format!(
                "Run {} has no question {}.",
                input.run_id, input.name
            )));
        }
        let mut value = json!({ "choice": input.choice });
        if let Some(reason) = input.reason {
            value["reason"] = Value::String(reason);
        }
        let signal = Signal {
            answered_by,
            answered_by_session,
            ..Signal::default()
        };
        let address = Address::Run {
            run_id: input.run_id,
            wait: input.name,
        };
        self.signal(address, value, signal).await
    }

    /// Takes a question or wait back. False if it was not open.
    pub async fn withdraw(
        &self,
        run_id: &str,
        name: &str,
        by: &str,
        reason: &str,
    ) -> Result<bool, Error> {
        self.enabled()?;
        let _gate = self.inner.gate.lock().await;
        let mut queue = Queue::new();
        let done = self
            .withdraw_locked(run_id, name, by, reason, &mut queue)
            .await?;
        self.pump(queue).await;
        Ok(done)
    }

    pub(super) async fn withdraw_locked(
        &self,
        run_id: &str,
        name: &str,
        by: &str,
        reason: &str,
        queue: &mut Queue,
    ) -> Result<bool, Error> {
        let (id, step, stamp) = (run_id.to_owned(), name.to_owned(), self.stamp());
        let detail = format!("withdrawn by {by}: {reason}");
        let taken = self
            .write(move |tx| {
                let run = store::require(tx, &id)?;
                let found = store::step(tx, &id, &step)?.filter(|s| {
                    s.open()
                        && s.woke.is_none()
                        && matches!(s.state, State::Ask { .. } | State::Wait { .. })
                });
                let Some(mut row) = found.filter(|_| !run.ended()) else {
                    return Ok(None);
                };
                row.complete("withdrawn", Value::Null, &stamp);
                row.detail = Some(detail);
                store::save_step(tx, &id, &mut row)?;
                Ok(Some((run, matches!(row.state, State::Ask { .. }))))
            })
            .await?;
        let Some((run, asked)) = taken else {
            return Ok(false);
        };
        if asked {
            self.notify(
                &run,
                RunEventKind::InputResolved {
                    step: name.to_owned(),
                    resolution: "withdrawn",
                },
            );
        }
        queue.push_back(run_id.to_owned());
        self.changed();
        Ok(true)
    }
}

/// The open waits on a channel that nothing has reached, oldest run first.
fn waiting(
    c: &vanish_db::rusqlite::Connection,
    channel: &str,
    workflow: Option<&str>,
) -> Result<Vec<(String, Step)>, Error> {
    let mut statement = c.prepare_cached(
        "SELECT s.run_id, s.record FROM workflow_steps s JOIN workflow_runs r USING (run_id)
         WHERE s.open = 1 AND s.channel = ?1 AND r.ended_at IS NULL
             AND (?2 IS NULL OR r.workflow = ?2)
         ORDER BY r.started_at, r.rowid",
    )?;
    let rows = statement.query_map((channel, workflow), |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut found = Vec::new();
    for row in rows {
        let (run_id, record) = row?;
        let step: Step = store::decode(&record)?;
        if step.woke.is_none() {
            found.push((run_id, step));
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pull_references_group_tabs_but_keep_instances_apart() {
        let url = "https://forge.test:3000/Tea/Acme/Kit/pulls/7";
        let page = reference(url);
        assert_eq!(page.kind, "pullRequest");
        assert_eq!(page.url.as_deref(), Some(url));
        assert_eq!(
            page.address,
            json!({
                "host": "https://forge.test:3000/Tea", "repository": "Acme/Kit", "number": 7
            })
        );
        assert_eq!(
            reference(&format!("{url}/files?view=split#diff")).key,
            page.key
        );
        assert_ne!(reference(&url.replace("/Tea/", "/tea/")).key, page.key);
        assert_ne!(reference(&url.replace(":3000", ":3001")).key, page.key);
        assert_eq!(reference(&url.replace("/pulls/", "/issues/")).kind, "url");
    }
}
