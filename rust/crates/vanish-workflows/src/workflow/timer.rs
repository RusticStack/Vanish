//! What happens because time passed: retries and timeouts, and schedules. Waits on a pull request
//! follow the readings of the host.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use serde_json::{Value, json};
use vanish_db::rusqlite::OptionalExtension as _;
use vanish_github::model::{Check, CheckStatus, Mergeability, State as PrState};
use vanish_github::pull::{Detail, PullRef, PullRequest};

use super::def::{Definition, Trigger, Until};
use super::store::{self, State, Step};
use super::{Error, Queue, Start, Workflows, signals};
use crate::host::Repository;
use crate::schedule;
use crate::time;

/// How long GitHub lists no checks before there are taken to be none.
const NO_CHECKS_SETTLES_MS: i64 = 2 * 60_000;

pub(super) fn state_id(definition: &Definition, trigger: &Trigger) -> Option<String> {
    match trigger {
        Trigger::Schedule { id, .. } => Some(format!("{}/{id}", definition.name)),
        Trigger::Webhook { .. } => None,
    }
}

fn checks(all: &[Check]) -> &'static str {
    let mut items: Vec<&Check> = all.iter().filter(|c| c.placeholder != Some(true)).collect();
    // Where a branch names required checks, the others do not decide.
    if items.iter().any(|c| c.required == Some(true)) {
        items.retain(|c| c.required == Some(true));
    }
    let has = |statuses: &[CheckStatus]| items.iter().any(|c| statuses.contains(&c.status));
    if items.is_empty() {
        "none"
    } else if has(&[CheckStatus::Pending]) {
        "pending"
    } else if has(&[
        CheckStatus::Failure,
        CheckStatus::Cancelled,
        CheckStatus::ActionRequired,
    ]) {
        "failing"
    } else {
        "passing"
    }
}

/// Whether a wait is over. A merged or closed pull request ends every wait.
fn settled(until: &str, state: &str, checks: &str, without_checks_ms: i64) -> bool {
    if state != "open" {
        return true;
    }
    until == "checks"
        && (matches!(checks, "passing" | "failing")
            || checks == "none" && without_checks_ms >= NO_CHECKS_SETTLES_MS)
}

fn pull_url(url: &str) -> Option<(String, String, u64)> {
    let mut parts = url
        .strip_prefix("https://")?
        .split(['?', '#'])
        .next()?
        .split('/');
    let (host, owner, name) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next()? != "pull" {
        return None;
    }
    let number = parts.next()?.parse().ok()?;
    Some((host.to_owned(), format!("{owner}/{name}"), number))
}

impl Workflows {
    /// The wait a `wait_pull_request` step opens, from a URL, a number or a map.
    pub(super) async fn pull_request_wait(
        &self,
        target: &Value,
        project: Option<String>,
        until: Until,
    ) -> Result<State, String> {
        let unreadable = || format!("{target} does not name a pull request.");
        let (host, repository, number) = match target {
            Value::String(url) if url.starts_with("https://") => {
                pull_url(url).ok_or_else(unreadable)?
            }
            other => {
                let field = |name: &str| other.get(name).filter(|v| !v.is_null());
                let number = field("number")
                    .unwrap_or(other)
                    .as_u64()
                    .or_else(|| other.as_str()?.parse().ok())
                    .ok_or_else(unreadable)?;
                let host = field("host").and_then(Value::as_str);
                match field("repository").and_then(Value::as_str) {
                    Some(repository) => (
                        host.unwrap_or("github.com").to_owned(),
                        repository.to_owned(),
                        number,
                    ),
                    None => {
                        let project = project.ok_or_else(|| {
                            "Say which project or repository the pull request is in.".to_owned()
                        })?;
                        let found = self.repository(&project).await?;
                        (found.host, found.name, number)
                    }
                }
            }
        };
        let until = match until {
            Until::Checks => "checks",
            Until::Merged => "merged",
            Until::Closed => "closed",
        };
        Ok(State::PullRequest {
            host,
            repository,
            number,
            until: until.to_owned(),
            no_checks_since: None,
        })
    }

    async fn repository(&self, project: &str) -> Result<Repository, String> {
        match self.inner.host.repository(project).await {
            Ok(Some(repository)) => Ok(repository),
            Ok(None) => Err(format!("The project {project} has no GitHub repository.")),
            Err(error) => Err(error.to_string()),
        }
    }

    /// Does what is due and says when to look again. `None` when nothing is waiting for time.
    pub async fn run_due(&self) -> Option<Timestamp> {
        if self.enabled().is_err() || self.memory().closed {
            return None;
        }
        match self.try_run_due().await {
            Ok(next) => next,
            Err(error) => {
                tracing::warn!(%error, "could not run due workflows");
                Some(time::after(self.now().timestamp(), Duration::from_secs(60)))
            }
        }
    }

    async fn try_run_due(&self) -> Result<Option<Timestamp>, Error> {
        {
            let _gate = self.inner.gate.lock().await;
            let now = self.now_ms();
            let first = !std::mem::replace(&mut self.memory().recovered, true);
            let (resume, drive) = self
                .read(move |c| {
                    let resume = store::strings(
                        c,
                        "SELECT run_id FROM workflow_runs
                         WHERE status = 'paused' AND resumes_at <= ?1",
                        [now],
                    )?;
                    let mut drive = store::strings(
                        c,
                        "SELECT DISTINCT s.run_id FROM workflow_steps s
                         JOIN workflow_runs r USING (run_id)
                         WHERE s.open = 1 AND s.due_at <= ?1 AND r.status != 'paused'
                             AND (r.ended_at IS NULL OR r.ending = 1)",
                        [now],
                    )?;
                    // After a restart every unfinished run is picked up where it was.
                    if first {
                        drive.extend(store::strings(
                            c,
                            "SELECT run_id FROM workflow_runs
                             WHERE (ended_at IS NULL AND status != 'paused') OR ending = 1
                             ORDER BY started_at",
                            [],
                        )?);
                    }
                    Ok((resume, drive))
                })
                .await?;
            let driven = drive.clone();
            let mut queue: Queue = drive.into();
            for run in resume {
                self.resume_locked(&run).await?;
                queue.push_back(run);
            }
            self.fire_schedules(&mut queue).await?;
            if !queue.is_empty() {
                self.pump(queue).await;
            }
            // A step the file no longer reaches must not keep the timer awake.
            if !driven.is_empty() {
                let driven = store::encode(&driven)?;
                self.write(move |tx| {
                    tx.prepare_cached(
                        "UPDATE workflow_steps SET due_at = NULL
                         WHERE open = 1 AND due_at <= ?1
                             AND run_id IN (SELECT value FROM json_each(?2))",
                    )?
                    .execute((now, driven))?;
                    Ok(())
                })
                .await?;
            }
        }
        self.follow_pull_requests().await?;
        let now = self.now_ms();
        let stored = self
            .read(move |c| {
                let due: Option<i64> = c
                    .prepare_cached(
                        "SELECT MIN(at) FROM (
                             SELECT MIN(resumes_at) AS at FROM workflow_runs
                             WHERE status = 'paused' AND resumes_at > ?1
                             UNION ALL
                             SELECT MIN(s.due_at) FROM workflow_steps s
                             JOIN workflow_runs r USING (run_id)
                             WHERE s.open = 1 AND s.due_at > ?1 AND r.status != 'paused'
                                 AND (r.ended_at IS NULL OR r.ending = 1))",
                    )?
                    .query_row([now], |row| row.get(0))?;
                Ok((
                    due,
                    store::strings(c, "SELECT next_at FROM workflow_triggers", [])?,
                ))
            })
            .await?;
        let (steps, triggers) = stored;
        let schedules: HashSet<String> = self
            .loaded()
            .latest()
            .flat_map(|d| {
                d.triggers
                    .iter()
                    .filter(|t| matches!(t, Trigger::Schedule { .. }))
                    .filter_map(|t| state_id(d, t))
            })
            .collect();
        let next_schedule = if schedules.is_empty() {
            None
        } else {
            triggers
                .iter()
                .filter_map(|at| time::parse(at))
                .filter(|at| time::millis(*at) > now)
                .min()
        };
        Ok([steps.map(time::from_millis), next_schedule]
            .into_iter()
            .flatten()
            .min())
    }

    async fn next_of(&self, id: String) -> Result<Option<String>, Error> {
        self.read(move |c| {
            Ok(
                c.prepare_cached("SELECT next_at FROM workflow_triggers WHERE id = ?1")?
                    .query_row([id], |row| row.get(0))
                    .optional()?,
            )
        })
        .await
    }

    async fn set_next(&self, id: String, at: Timestamp) -> Result<(), Error> {
        self.write(move |tx| {
            tx.prepare_cached(
                "INSERT OR REPLACE INTO workflow_triggers (id, next_at) VALUES (?1, ?2)",
            )?
            .execute([id, time::iso(at)])?;
            Ok(())
        })
        .await
    }

    async fn fire_schedules(&self, queue: &mut Queue) -> Result<(), Error> {
        let loaded = self.loaded();
        for definition in loaded.latest() {
            for trigger in &definition.triggers {
                let (Trigger::Schedule { when, .. }, Some(id)) =
                    (trigger, state_id(definition, trigger))
                else {
                    continue;
                };
                let now = self.now();
                let due = self.next_of(id.clone()).await?;
                let due = due.as_deref().and_then(time::parse);
                if let Some(due) = due.filter(|due| *due <= now.timestamp()) {
                    // A time of day missed by too much is skipped for one that is still on time.
                    let slot = if schedule::is_missed(when, due, now.timestamp()) {
                        schedule::current_slot(when, &now)
                    } else {
                        Some(due)
                    };
                    if let Some(slot) = slot {
                        let at = time::iso(slot);
                        let start = Start {
                            key: Some(format!("trigger:{id}:{at}")),
                            ..Start::default()
                        };
                        let input = json!({ "scheduledAt": at });
                        if let Err(error) = self
                            .start_locked(&definition.name, input, start, queue)
                            .await
                        {
                            tracing::warn!(%error, trigger = id, "a scheduled run did not start");
                        }
                    }
                } else if due.is_some() {
                    continue;
                }
                if let Some(next) = schedule::next_run(when, &now, due) {
                    self.set_next(id, next).await?;
                }
            }
        }
        Ok(())
    }

    /// Gives each open wait on a pull request a task that follows it, and stops those of waits
    /// that are over.
    async fn follow_pull_requests(&self) -> Result<(), Error> {
        let waits: Vec<(String, Step)> = self
            .read(|c| {
                let mut statement = c.prepare_cached(
                    "SELECT s.run_id, s.record FROM workflow_steps s
                     JOIN workflow_runs r USING (run_id)
                     WHERE s.open = 1 AND s.kind = 'pullRequest' AND r.ended_at IS NULL
                         AND r.status != 'paused'",
                )?;
                let rows = statement.query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?;
                let mut all = Vec::new();
                for row in rows {
                    let (run, record) = row?;
                    all.push((run, store::decode(&record)?));
                }
                Ok(all)
            })
            .await?;
        let mut waits: HashMap<(String, String), Step> = waits
            .into_iter()
            .map(|(run_id, step)| ((run_id, step.name.clone()), step))
            .collect();
        let mut memory = self.memory();
        if memory.closed {
            return Ok(());
        }
        let following = &mut memory.following;
        following.retain(|key, task| {
            let goes_on = !task.is_finished() && waits.remove(key).is_some();
            if !goes_on {
                task.abort();
            }
            goes_on
        });
        for (key, step) in waits {
            let (workflows, of) = (self.clone(), key.clone());
            let task = tokio::spawn(async move {
                if let Err(error) = workflows.follow_pull_request(&of, &step).await {
                    tracing::warn!(%error, run = of.0, "could not follow a pull request");
                }
            });
            following.insert(key, task.abort_handle());
        }
        Ok(())
    }

    async fn follow_pull_request(&self, key: &(String, String), step: &Step) -> Result<(), Error> {
        let State::PullRequest {
            host,
            repository,
            number,
            until,
            no_checks_since,
        } = &step.state
        else {
            return Ok(());
        };
        let pull = PullRef::new(host, repository, *number);
        let mut readings = self.inner.host.follow_pull_request(pull);
        let mut since = *no_checks_since;
        let mut last: Option<Arc<Detail>> = None;
        loop {
            // That there are still no checks is no news, so no reading tells it.
            let left = since
                .filter(|_| last.is_some() && until == "checks")
                .map(|since| since + NO_CHECKS_SETTLES_MS - self.now_ms());
            let settling = async {
                match left {
                    Some(left) => {
                        let left = Duration::from_millis(u64::try_from(left).unwrap_or(0));
                        tokio::time::sleep(left).await;
                    }
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                reading = readings.recv() => match reading {
                    Some(Ok(detail)) => last = Some(detail),
                    Some(Err(error)) => {
                        tracing::warn!(%error, run = key.0, "could not read a pull request");
                        continue;
                    }
                    // The server stops.
                    None => return Ok(()),
                },
                () = settling => {}
            }
            let Some(found) = &last else { continue };
            let state = match found.pull_request.state {
                PrState::Open => "open",
                PrState::Closed => "closed",
                PrState::Merged => "merged",
            };
            let checks = checks(&found.checks);
            let now = self.now_ms();
            // Kept with the step, so a restart does not start the settling time over.
            let since_now = (checks == "none").then(|| since.unwrap_or(now));
            if settled(
                until,
                state,
                checks,
                since_now.map_or(0, |since| now - since),
            ) {
                // What follows drives the run on, which nobody may cut off.
                self.memory().following.remove(key);
                return self.end_wait(key, &found.pull_request, state, checks).await;
            }
            if since_now != since {
                since = since_now;
                self.note_no_checks(key, since).await?;
            }
        }
    }

    async fn end_wait(
        &self,
        key: &(String, String),
        pull: &PullRequest,
        state: &str,
        checks: &str,
    ) -> Result<(), Error> {
        let mergeability = match pull.mergeability {
            Mergeability::Mergeable => "mergeable",
            Mergeability::Conflicting => "conflicting",
            Mergeability::Unknown => "unknown",
        };
        let standing = json!({
            "state": state,
            "checks": checks,
            "mergeability": mergeability,
            "url": pull.url,
        });
        let _gate = self.inner.gate.lock().await;
        let (run_id, name) = key.clone();
        let mut reference = signals::reference(&pull.url);
        reference.title.clone_from(&pull.title);
        reference.state = Some(state.to_owned());
        let woke = self
            .write(move |tx| {
                let Some(mut row) =
                    store::step(tx, &run_id, &name)?.filter(|s| s.open() && s.woke.is_none())
                else {
                    return Ok(false);
                };
                row.woke = Some(standing);
                store::save_step(tx, &run_id, &mut row)?;
                store::note_reference(tx, &run_id, Some(&name), reference)?;
                Ok(true)
            })
            .await?;
        if woke {
            self.changed();
            self.pump(Queue::from([key.0.clone()])).await;
        }
        Ok(())
    }

    async fn note_no_checks(
        &self,
        (run_id, name): &(String, String),
        since: Option<i64>,
    ) -> Result<(), Error> {
        let _gate = self.inner.gate.lock().await;
        let (run_id, name) = (run_id.clone(), name.clone());
        self.write(move |tx| {
            if let Some(mut row) = store::step(tx, &run_id, &name)?.filter(Step::open)
                && let State::PullRequest {
                    no_checks_since, ..
                } = &mut row.state
            {
                *no_checks_since = since;
                store::save_step(tx, &run_id, &mut row)?;
            }
            Ok(())
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(status: CheckStatus, required: Option<bool>, placeholder: bool) -> Check {
        Check {
            status,
            required,
            placeholder: placeholder.then_some(true),
            ..Check::default()
        }
    }

    #[test]
    fn required_checks_decide_and_a_pending_one_is_waited_for() {
        use CheckStatus::{ActionRequired, Failure, Pending, Success};
        let plain = |status| check(status, None, false);
        assert_eq!(checks(&[]), "none");
        assert_eq!(checks(&[check(Pending, None, true)]), "none");
        assert_eq!(checks(&[plain(Failure), plain(Pending)]), "pending");
        assert_eq!(checks(&[plain(Success), plain(ActionRequired)]), "failing");
        let required = check(Success, Some(true), false);
        assert_eq!(checks(&[required, plain(Failure)]), "passing");
    }

    #[test]
    fn a_wait_is_over_once_merged_or_closed_or_its_checks_are_done() {
        assert!(settled("merged", "closed", "pending", 0));
        assert!(!settled("merged", "open", "passing", 0));
        assert!(settled("checks", "open", "failing", 0));
        assert!(!settled("checks", "open", "pending", 0));
        assert!(!settled("checks", "open", "none", NO_CHECKS_SETTLES_MS - 1));
        assert!(settled("checks", "open", "none", NO_CHECKS_SETTLES_MS));
    }
}
