//! What clients read: run lists, one run, questions, counts, and the changes to them.

use std::collections::HashMap;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::watch;
use vanish_contracts as wire;
use vanish_db::rusqlite::{Connection, params};
use wire::WorkflowRunStatus as Status;

use super::def::{Definition, Trigger};
use super::store::{self, Run, State, Step};
use super::{Error, Workflows};
use crate::schedule::When;
use crate::time;

const LISTED: usize = 500;
const RESULT_CHARS: usize = 8_000;
const SETTLE: Duration = Duration::from_millis(100);
const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const OPEN_QUESTIONS: &str = "SELECT run_id FROM workflow_steps WHERE open = 1 AND kind = 'ask'";

#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub status: Option<Status>,
    pub tag: Option<String>,
    /// A URL or key the run is about or touched.
    pub subject: Option<String>,
    /// Runs started before this, for the next page.
    pub before: Option<String>,
    pub limit: Option<usize>,
}

fn present(run: Run) -> wire::WorkflowRun {
    wire::WorkflowRun {
        run_id: run.run_id,
        workflow: run.workflow,
        version: f64::from(run.version),
        title: run.title,
        status: run.status,
        detail: run.detail,
        result: run.preview,
        pauses: f64::from(run.pauses),
        // Every run keeps the file it needs, so none is ever left without one.
        retired: false,
        resumes_at: run.resumes_at.map(|at| time::iso(time::from_millis(at))),
        parent_run_id: run.parent_run_id,
        parent_step: run.parent_step,
        tags: Some(run.tags).filter(|t| !t.is_empty()),
        subject: run.subject,
        progress: None,
        started_at: run.started_at,
        updated_at: run.updated_at,
        ended_at: run.ended_at,
    }
}

fn shown(value: &Value) -> Option<Value> {
    if value.is_null() {
        return None;
    }
    let text = value.to_string();
    Some(match text.char_indices().nth(RESULT_CHARS) {
        Some((at, _)) => Value::String(format!("{}…", text.get(..at).unwrap_or_default())),
        None => value.clone(),
    })
}

fn present_step(c: &Connection, run_id: &str, step: Step) -> Result<wire::WorkflowStep, Error> {
    let mut ahead = None;
    if let State::Pool { path } = &step.state
        && step.open()
    {
        let place: Vec<(String, i64)> = c
            .prepare_cached(
                "SELECT pool, seq FROM workflow_places WHERE run_id = ?1 AND path = ?2",
            )?
            .query_map([run_id, path], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        if let Some((pool, seq)) = place.first() {
            ahead = Some(store::places_ahead(c, pool, *seq)? as f64);
        }
    }
    Ok(wire::WorkflowStep {
        name: step.name,
        kind: step.kind,
        status: step.status,
        attempts: f64::from(step.attempts),
        detail: step.detail,
        thread_id: step.thread_id,
        environment_id: step.environment_id,
        result: shown(&step.output),
        said: step.said,
        ahead,
        started_at: step.started_at,
        ended_at: step.ended_at,
    })
}

/// Rows the run view does not show: the bookkeeping of `set`.
fn hidden(step: &Step) -> bool {
    step.name.starts_with("@set") || step.name.contains(".@set")
}

/// The open questions of some runs, or of all, oldest first.
fn questions(
    c: &Connection,
    runs: Option<&[String]>,
) -> Result<Vec<wire::WorkflowQuestion>, Error> {
    let mut statement = c.prepare_cached(
        "SELECT s.run_id, s.record FROM workflow_steps s JOIN workflow_runs r USING (run_id)
         WHERE s.open = 1 AND s.kind = 'ask' AND r.ended_at IS NULL
             AND (?1 IS NULL OR s.run_id IN (SELECT value FROM json_each(?1)))",
    )?;
    let wanted = runs.map(|r| store::encode(&r)).transpose()?;
    let rows = statement.query_map([wanted], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut found = Vec::new();
    for row in rows {
        let (run_id, record) = row?;
        let step: Step = store::decode(&record)?;
        let State::Ask { request, kind, .. } = step.state else {
            continue;
        };
        if step.woke.is_some() {
            continue;
        }
        // The thread a person would read before answering: the last one the run's agents used.
        let thread = store::steps(c, &run_id)?.into_iter().rev().find_map(|s| {
            Some(wire::WorkflowQuestionThread {
                thread_id: s.thread_id?,
                environment_id: s.environment_id,
            })
        });
        found.push(wire::WorkflowQuestion {
            run_id,
            name: step.name,
            request,
            kind,
            asked_at: step.started_at,
            thread,
        });
    }
    found.sort_by(|a, b| a.asked_at.cmp(&b.asked_at));
    Ok(found)
}

fn progress(
    c: &Connection,
    ids: &[String],
) -> Result<HashMap<String, wire::WorkflowRunProgress>, Error> {
    let ids = store::encode(&ids)?;
    let mut all = HashMap::new();
    let mut counts = c.prepare_cached(
        "SELECT run_id, SUM(record ->> 'status' = 'completed'), SUM(record ->> 'status' = 'failed')
         FROM workflow_steps
         WHERE run_id IN (SELECT value FROM json_each(?1)) AND kind != 'pool'
             AND name NOT LIKE '%@set%'
         GROUP BY run_id",
    )?;
    let rows = counts.query_map([&ids], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;
    for row in rows {
        let (run, done, failed) = row?;
        let counted = wire::WorkflowRunProgress {
            done: done as f64,
            failed: failed as f64,
            step: None,
        };
        all.insert(run, counted);
    }
    let mut open = c.prepare_cached(
        "SELECT run_id, record FROM workflow_steps
         WHERE run_id IN (SELECT value FROM json_each(?1)) AND open = 1 AND kind != 'pool'
         ORDER BY seq",
    )?;
    let rows = open.query_map([&ids], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (run, record) = row?;
        let step: Step = store::decode(&record)?;
        if let Some(counted) = all.get_mut(&run) {
            counted.step = Some(wire::WorkflowRunProgressStep {
                name: step.name,
                kind: serde_json::to_value(step.kind)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default(),
                status: "running".to_owned(),
                started_at: step.started_at,
            });
        }
    }
    Ok(all)
}

fn status_name(status: Status) -> String {
    serde_json::to_value(status)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn list(c: &Connection, filter: &Filter) -> Result<Vec<Run>, Error> {
    let status = filter.status.map(status_name);
    let limit = filter.limit.unwrap_or(LISTED).min(LISTED) as i64;
    store::records(
        c,
        "SELECT record FROM workflow_runs
         WHERE (?1 IS NULL OR status = ?1)
             AND (?2 IS NULL OR EXISTS (
                 SELECT 1 FROM json_each(record, '$.tags') WHERE value = ?2))
             AND (?3 IS NULL OR subject_url = ?3 OR subject_key = ?3 OR run_id IN (
                 SELECT run_id FROM workflow_references
                 WHERE kind = 'pullRequest' AND (url = ?3 OR key = ?3)))
             AND (?4 IS NULL OR started_at < ?4)
             AND (?1 IS NOT NULL OR NOT (status = 'skipped' AND parent_run_id IS NULL))
         ORDER BY started_at DESC, rowid DESC LIMIT ?5",
        params![status, filter.tag, filter.subject, filter.before, limit],
    )
}

/// The list every watcher starts from: the newest, the newest skipped, and those waiting on a
/// person however old.
fn newest(c: &Connection) -> Result<Vec<Run>, Error> {
    store::records(
        c,
        &format!(
            "SELECT record FROM workflow_runs WHERE rowid IN (
                 SELECT rowid FROM (SELECT rowid FROM workflow_runs
                     WHERE NOT (status = 'skipped' AND parent_run_id IS NULL)
                     ORDER BY started_at DESC, rowid DESC LIMIT ?1)
                 UNION SELECT rowid FROM (SELECT rowid FROM workflow_runs
                     WHERE status = 'skipped' AND parent_run_id IS NULL
                     ORDER BY started_at DESC, rowid DESC LIMIT ?1)
                 UNION SELECT rowid FROM (SELECT rowid FROM workflow_runs
                     WHERE status = 'paused' OR run_id IN ({OPEN_QUESTIONS})
                     ORDER BY started_at DESC, rowid DESC LIMIT ?1))
             ORDER BY started_at DESC, rowid DESC"
        ),
        [LISTED as i64],
    )
}

fn trigger_text(trigger: &Trigger) -> String {
    match trigger {
        Trigger::Webhook { name, .. } => format!("webhook {name}"),
        Trigger::Schedule {
            when: When::Interval { every_ms },
            ..
        } => format!(
            "every {}",
            time::format_duration(Duration::from_millis(*every_ms))
        ),
        Trigger::Schedule {
            when:
                When::FixedTime {
                    time_of_day,
                    weekdays,
                },
            ..
        } => {
            let mut text = format!("daily at {time_of_day}");
            if !weekdays.is_empty() && weekdays.len() < 7 {
                let days: Vec<&str> = weekdays
                    .iter()
                    .filter_map(|d| WEEKDAYS.get(usize::try_from(*d).ok()?).copied())
                    .collect();
                text.push_str(&format!(" on {}", days.join(", ")));
            }
            text
        }
        Trigger::Schedule { .. } => String::new(),
    }
}

fn summary(definition: &Definition) -> wire::WorkflowSummary {
    wire::WorkflowSummary {
        name: definition.name.clone(),
        version: f64::from(definition.version),
        triggers: definition.triggers.iter().map(trigger_text).collect(),
        asks: (!definition.asks.is_empty()).then(|| {
            definition
                .asks
                .iter()
                .map(|(kind, label)| wire::WorkflowSummaryAsksItem {
                    kind: kind.clone(),
                    label: label.clone(),
                })
                .collect()
        }),
    }
}

/// Follows the run list. The first update is the whole list; later ones say what changed.
pub struct Watcher {
    workflows: Workflows,
    changes: watch::Receiver<u64>,
    deltas: bool,
    asked: bool,
    sent: Option<Sent>,
}

struct Sent {
    runs: HashMap<String, String>,
    questions: HashMap<(String, String), String>,
}

impl Watcher {
    /// Waits for the next update; `None` once the service is gone.
    pub async fn next(&mut self) -> Option<Result<wire::WorkflowRunsUpdate, Error>> {
        // Also after an error: asking again at once would never end.
        if std::mem::replace(&mut self.asked, true) {
            self.changes.changed().await.ok()?;
            // A run writes several rows per step; one list answers a burst of them.
            while tokio::time::timeout(SETTLE, self.changes.changed())
                .await
                .is_ok_and(|changed| changed.is_ok())
            {}
        }
        Some(self.update().await)
    }

    async fn update(&mut self) -> Result<wire::WorkflowRunsUpdate, Error> {
        self.changes.mark_unchanged();
        let list = self.workflows.snapshot().await?;
        let now = Sent {
            runs: list
                .runs
                .iter()
                .map(|r| Ok((r.run_id.clone(), store::encode(r)?)))
                .collect::<Result<_, Error>>()?,
            questions: list
                .questions
                .iter()
                .map(|q| Ok(((q.run_id.clone(), q.name.clone()), store::encode(q)?)))
                .collect::<Result<_, Error>>()?,
        };
        let Some(sent) = self.sent.replace(now).filter(|_| self.deltas) else {
            return Ok(wire::WorkflowRunsUpdate::WorkflowRunsSnapshot(list));
        };
        let Some(now) = &self.sent else {
            return Ok(wire::WorkflowRunsUpdate::WorkflowRunsSnapshot(list));
        };
        let changed = |key: &str| sent.runs.get(key) != now.runs.get(key);
        let asked = |q: &wire::WorkflowQuestion| {
            let key = (q.run_id.clone(), q.name.clone());
            sent.questions.get(&key) != now.questions.get(&key)
        };
        Ok(wire::WorkflowRunsUpdate::WorkflowRunsChange(
            wire::WorkflowRunsChange {
                tag: Default::default(),
                runs: list
                    .runs
                    .into_iter()
                    .filter(|r| changed(&r.run_id))
                    .collect(),
                removed: sent
                    .runs
                    .keys()
                    .filter(|id| !now.runs.contains_key(*id))
                    .cloned()
                    .collect(),
                questions: list.questions.into_iter().filter(asked).collect(),
                closed: sent
                    .questions
                    .keys()
                    .filter(|key| !now.questions.contains_key(*key))
                    .map(|(run_id, name)| wire::WorkflowRunsChangeClosedItem {
                        run_id: run_id.clone(),
                        name: name.clone(),
                    })
                    .collect(),
                unlisted: list.unlisted,
            },
        ))
    }
}

impl Workflows {
    #[must_use]
    pub fn watch(&self, deltas: bool) -> Watcher {
        Watcher {
            changes: self.subscribe_changes(),
            workflows: self.clone(),
            deltas,
            asked: false,
            sent: None,
        }
    }

    pub async fn snapshot(&self) -> Result<wire::WorkflowRunsSnapshot, Error> {
        self.enabled()?;
        let workflows = self.loaded().latest().map(|d| summary(d)).collect();
        let (runs, open, waiting) = self
            .read(|c| {
                let listed = newest(c)?;
                let ids: Vec<String> = listed.iter().map(|r| r.run_id.clone()).collect();
                let mut progress = progress(c, &ids)?;
                let runs: Vec<wire::WorkflowRun> = listed
                    .into_iter()
                    .map(|run| {
                        let mut run = present(run);
                        run.progress = progress.remove(&run.run_id);
                        run
                    })
                    .collect();
                let open = questions(c, Some(&ids))?;
                let waiting: (i64, i64) = c
                    .prepare_cached(&format!(
                        "SELECT (SELECT COUNT(*) FROM workflow_runs
                             WHERE status = 'paused' OR run_id IN ({OPEN_QUESTIONS})),
                             (SELECT COUNT(*) FROM workflow_steps WHERE open = 1 AND kind = 'ask')"
                    ))?
                    .query_row([], |row| Ok((row.get(0)?, row.get(1)?)))?;
                Ok((runs, open, waiting))
            })
            .await?;
        let listed = runs
            .iter()
            .filter(|r| r.status == Status::Paused || open.iter().any(|q| q.run_id == r.run_id))
            .count();
        let unlisted = wire::WorkflowRunsUnlisted {
            runs: (waiting.0 - listed as i64).max(0) as f64,
            questions: (waiting.1 - open.len() as i64).max(0) as f64,
        };
        Ok(wire::WorkflowRunsSnapshot {
            workflows,
            runs,
            questions: open,
            definition: Some(self.definition_state()),
            unlisted: (unlisted.runs > 0.0 || unlisted.questions > 0.0).then_some(unlisted),
        })
    }

    pub async fn counts(&self) -> Result<wire::WorkflowCounts, Error> {
        self.enabled()?;
        let (needs_you, active, total): (i64, i64, i64) = self
            .read(|c| {
                Ok(c.prepare_cached(
                    "SELECT
                        (SELECT COUNT(*) FROM workflow_steps WHERE open = 1 AND kind = 'ask')
                        + (SELECT COUNT(*) FROM workflow_runs WHERE status = 'paused'),
                        (SELECT COUNT(*) FROM workflow_runs WHERE ended_at IS NULL),
                        (SELECT COUNT(*) FROM workflow_runs)",
                )?
                .query_row([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?)
            })
            .await?;
        Ok(wire::WorkflowCounts {
            needs_you: needs_you as f64,
            active: active as f64,
            total: total as f64,
        })
    }

    pub async fn list(&self, filter: Filter) -> Result<Vec<wire::WorkflowRun>, Error> {
        self.enabled()?;
        self.read(move |c| Ok(list(c, &filter)?.into_iter().map(present).collect()))
            .await
    }

    pub async fn questions(&self) -> Result<Vec<wire::WorkflowQuestion>, Error> {
        self.enabled()?;
        self.read(|c| questions(c, None)).await
    }

    pub async fn get(&self, run_id: &str) -> Result<wire::WorkflowRunDetail, Error> {
        self.enabled()?;
        let run_id = run_id.to_owned();
        self.read(move |c| {
            let run = store::require(c, &run_id)?;
            let mut steps = Vec::new();
            for step in store::steps(c, &run_id)? {
                if !hidden(&step) {
                    steps.push(present_step(c, &run_id, step)?);
                }
            }
            let references = store::records(
                c,
                "SELECT record FROM workflow_references WHERE run_id = ?1 ORDER BY rowid",
                [&run_id],
            )?;
            let children = store::records::<Run>(
                c,
                "SELECT record FROM workflow_runs WHERE parent_run_id = ?1 ORDER BY started_at",
                [&run_id],
            )?;
            let open = questions(c, Some(std::slice::from_ref(&run_id)))?;
            let mut shown = present(run);
            shown.progress = progress(c, std::slice::from_ref(&run_id))?.remove(&run_id);
            Ok(wire::WorkflowRunDetail {
                run: shown,
                steps,
                references,
                questions: Some(open),
                children: Some(children.into_iter().map(present).collect()),
            })
        })
        .await
    }
}
