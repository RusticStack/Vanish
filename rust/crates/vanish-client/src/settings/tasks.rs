//! Prompts that agents run on a schedule, or when another program calls an address: the rows of the
//! list and the words for a schedule. `form` is about making and changing one, `requests` about what
//! came to an address.

mod form;
mod requests;

use vanish_contracts::{
    DateTimeUtc, ScheduledTask, ScheduledTaskRunStatus as Status,
    ScheduledTaskSchedule as Schedule, ScheduledTaskThreadMode as ThreadMode, ThreadId,
};

use crate::{Projects, ServerConfig, ServerSnapshot, Threads};

pub use form::{
    Draft, Field, Filter, Kind, Place, Problem, Rule, Saved, base_branch, blank_draft, draft,
    input, needs_base, problem,
};
pub use requests::{Delivery, Detail, Tone, delivery, detail};

/// Characters of a prompt that a row gets; it shows two lines. The form reads the whole one.
const SHOWN_PROMPT: usize = 300;
const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MINUTE: u64 = 60_000;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

/// The clock on the wall here. Instants are epoch milliseconds.
pub trait Clock {
    /// The date and the time of an instant: `2026-11-02` and `15:00`.
    fn show(&self, at: i64) -> Option<(String, String)>;
    /// The instants with this date and time: none in an hour that the clocks skip, two in one
    /// that they repeat.
    fn instants(&self, date: &str, time: &str) -> Vec<i64>;
    /// What the server's time is called at an instant, when it is not the time here.
    fn server_zone(&self, at: i64) -> Option<String>;
}

/// What the client knows of the server that a task belongs to.
#[derive(Clone, Copy)]
pub struct Known<'a> {
    pub config: Option<&'a ServerConfig>,
    pub projects: &'a Projects,
    pub threads: &'a Threads,
}

impl<'a> From<&'a ServerSnapshot> for Known<'a> {
    fn from(server: &'a ServerSnapshot) -> Self {
        Self {
            config: server.config.as_deref(),
            projects: &server.chats.projects,
            threads: &server.chats.threads,
        }
    }
}

/// What became of a task's last run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Run {
    Never,
    Queued,
    Running,
    Succeeded,
    Failed,
}

/// A thread that a row links to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chat {
    pub thread: String,
    pub title: String,
}

/// A task in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub title: String,
    /// Its beginning.
    pub prompt: String,
    pub enabled: bool,
    pub project: String,
    pub project_title: String,
    pub schedule: String,
    pub webhook: bool,
    /// Epoch milliseconds.
    pub next: Option<i64>,
    pub run: Run,
    /// Why the last run failed, or why the task may not run.
    pub error: Option<String>,
    /// The thread every run goes to.
    pub chat: Option<Chat>,
    /// The thread whose agent made the task.
    pub made_in: Option<Chat>,
    pub address: Option<String>,
    pub address_note: Option<String>,
}

fn millis(text: &str) -> Option<i64> {
    DateTimeUtc::parse(text).map(DateTimeUtc::epoch_millis)
}

/// Tasks of older programs do not say what happens to their thread.
fn thread_mode(task: &ScheduledTask) -> ThreadMode {
    task.thread_mode.unwrap_or(if task.thread_id.is_none() {
        ThreadMode::NewThread
    } else {
        ThreadMode::Continue
    })
}

/// The rows, in the server's order. `base` is the address of the server, when it is known.
#[must_use]
pub fn rows(
    tasks: &[ScheduledTask],
    known: Known<'_>,
    clock: &dyn Clock,
    base: Option<&str>,
) -> Vec<Row> {
    tasks
        .iter()
        .map(|task| row(task, known, clock, base))
        .collect()
}

fn row(task: &ScheduledTask, known: Known<'_>, clock: &dyn Clock, base: Option<&str>) -> Row {
    let next = task.next_run_at.as_deref().and_then(millis);
    let project = known.projects.get(task.project_id.as_str());
    let made_from = task.created_from.as_ref();
    let title_of = |thread: &ThreadId| {
        let remembered = made_from.filter(|from| from.thread_id == *thread);
        chat(
            thread,
            remembered.and_then(|from| from.title.as_deref()),
            known.threads,
        )
    };
    let here = |from: &&vanish_contracts::OrchestrationV2ThreadReference| {
        let config = known.config;
        from.environment_id
            .as_ref()
            .is_none_or(|id| config.is_none_or(|config| config.environment.environment_id == *id))
    };
    let endpoint = task.webhook.as_ref();
    let (address, address_note) = endpoint
        .map(|endpoint| address(&endpoint.path, base))
        .unzip();
    Row {
        id: task.id.as_str().to_owned(),
        title: task.title.clone(),
        prompt: task.prompt.chars().take(SHOWN_PROMPT).collect(),
        enabled: task.enabled,
        project: task.project_id.as_str().to_owned(),
        project_title: project.map_or_else(
            || "Unknown project".to_owned(),
            |project| project.title.clone(),
        ),
        schedule: schedule_words(&task.schedule, next, clock),
        webhook: matches!(task.schedule, Schedule::Webhook(_)),
        next: next.filter(|_| task.blocked_by_policy.is_none()),
        run: run(task),
        error: task
            .blocked_by_policy
            .clone()
            .or_else(|| task.last_run_error.clone()),
        chat: task
            .thread_id
            .as_ref()
            .filter(|_| thread_mode(task) != ThreadMode::NewThread)
            .map(title_of),
        made_in: made_from
            .filter(here)
            .map(|from| &from.thread_id)
            .filter(|thread| task.thread_id.as_ref() != Some(*thread))
            .map(title_of),
        address,
        address_note,
    }
}

/// A run that waits or works still has the outcome "succeeded" on the server.
fn run(task: &ScheduledTask) -> Run {
    match task.last_run_status {
        Status::Never => Run::Never,
        Status::Running => Run::Running,
        Status::Failed => Run::Failed,
        Status::Succeeded if task.last_run_queued == Some(true) => Run::Queued,
        Status::Succeeded if task.last_run_in_progress == Some(true) => Run::Running,
        Status::Succeeded => Run::Succeeded,
    }
}

/// The app does not hold older settled threads, so a title can be unknown.
fn chat(thread: &ThreadId, remembered: Option<&str>, threads: &Threads) -> Chat {
    let held = threads
        .get(thread.as_str())
        .map(|thread| thread.title.as_str());
    let title = match held.or(remembered).map(str::trim) {
        Some("") => "Untitled thread",
        Some(title) => title,
        None => "Older thread",
    };
    Chat {
        thread: thread.as_str().to_owned(),
        title: title.to_owned(),
    }
}

/// "Weekdays at 09:30".
fn schedule_words(schedule: &Schedule, next: Option<i64>, clock: &dyn Clock) -> String {
    match schedule {
        Schedule::Webhook(_) => "On webhook".to_owned(),
        Schedule::Interval(interval) => every(interval.every_ms),
        Schedule::Once(once) => match millis(&once.run_at).and_then(|at| clock.show(at)) {
            Some((date, time)) => format!("Once, {date} {time}"),
            None => "Once".to_owned(),
        },
        Schedule::FixedTime(fixed) => {
            let mut days = fixed.weekdays.clone().unwrap_or_default();
            days.sort_unstable();
            days.dedup();
            let days = match days.as_slice() {
                [] | [0, 1, 2, 3, 4, 5, 6] => "Daily".to_owned(),
                [1, 2, 3, 4, 5] => "Weekdays".to_owned(),
                days => {
                    let names = days
                        .iter()
                        .filter_map(|day| DAYS.get(usize::try_from(*day).ok()?));
                    names.copied().collect::<Vec<_>>().join(", ")
                }
            };
            let at = next.unwrap_or_else(|| crate::time::now().epoch_millis());
            let zone = clock
                .server_zone(at)
                .map(|zone| format!(" {zone}"))
                .unwrap_or_default();
            // Agents may write 9:05.
            format!("{days} at {:0>5}{zone}", fixed.time_of_day)
        }
    }
}

/// "Every 6 hours".
fn every(ms: u64) -> String {
    let (count, unit) = if ms.is_multiple_of(DAY) {
        (ms / DAY, "day")
    } else if ms.is_multiple_of(HOUR) {
        (ms / HOUR, "hour")
    } else if ms.is_multiple_of(MINUTE) {
        (ms / MINUTE, "minute")
    } else {
        ((ms + 500) / 1000, "second")
    };
    if count == 1 {
        format!("Every {unit}")
    } else {
        format!("Every {count} {unit}s")
    }
}

/// The address that other programs call, and from where it works.
fn address(path: &str, base: Option<&str>) -> (String, String) {
    let Some(base) = base else {
        let note = "Put the address of this server in front, such as http://my-server:3773.";
        return (path.to_owned(), note.to_owned());
    };
    let (scheme, rest) = base.split_once("://").unwrap_or(("http", base));
    let scheme = if matches!(scheme, "https" | "wss") {
        "https"
    } else {
        "http"
    };
    let host = rest.split('/').next().unwrap_or(rest);
    let name = if host.starts_with('[') {
        host.split_inclusive(']').next().unwrap_or(host)
    } else {
        host.split(':').next().unwrap_or(host)
    };
    let note = if matches!(name, "localhost" | "[::1]") || name.starts_with("127.") {
        "Only programs on this computer reach this address."
    } else {
        "It works from wherever this server can be reached."
    };
    (format!("{scheme}://{host}{path}"), note.to_owned())
}

/// What the tests of this folder share.
#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod testing {
    use std::sync::Arc;

    use serde_json::{Value, json};
    use vanish_contracts::{DateTimeUtc, ScheduledTask};

    use super::{Clock, Known, millis};
    use crate::{ProjectShell, Projects, Threads};

    /// Berlin in 2026: an hour is skipped on March 29 and one repeated on October 25, at 02:00.
    pub struct Berlin;

    impl Berlin {
        fn offset(at: i64) -> i64 {
            let summer = millis("2026-03-29T01:00Z").unwrap()..millis("2026-10-25T01:00Z").unwrap();
            if summer.contains(&at) {
                7_200_000
            } else {
                3_600_000
            }
        }
    }

    impl Clock for Berlin {
        fn show(&self, at: i64) -> Option<(String, String)> {
            let shown = DateTimeUtc::from_epoch_millis(at + Self::offset(at))
                .ok()?
                .to_string();
            Some((shown[..10].to_owned(), shown[11..16].to_owned()))
        }

        fn instants(&self, date: &str, time: &str) -> Vec<i64> {
            let wall = millis(&format!("{date}T{time}Z")).unwrap();
            [7_200_000, 3_600_000]
                .into_iter()
                .filter(|offset| Self::offset(wall - offset) == *offset)
                .map(|offset| wall - offset)
                .collect()
        }

        fn server_zone(&self, _at: i64) -> Option<String> {
            None
        }
    }

    pub fn task(schedule: Value) -> ScheduledTask {
        serde_json::from_value(json!({
            "id": "t1",
            "title": "Nightly check",
            "prompt": "Check it.",
            "enabled": true,
            "schedule": schedule,
            "projectId": "p1",
            "threadId": null,
            "sendMode": "queue",
            "workspaceStrategy": { "type": "worktree", "baseRef": "develop", "startFromOrigin": true },
            "modelSelection": { "instanceId": "claudeAgent", "model": "claude-sonnet-5" },
            "runtimeMode": "full-access",
            "interactionMode": "default",
            "createdBy": "user",
            "creationSource": "web",
            "createdAt": "2026-01-01T00:00:00.000Z",
            "updatedAt": "2026-01-01T00:00:00.000Z",
            "nextRunAt": null,
            "lastRunAt": null,
            "lastRunStatus": "never",
            "lastRunError": null,
            "runCount": 0,
        }))
        .unwrap()
    }

    /// A server with the project `p1`.
    #[derive(Default)]
    pub struct World {
        projects: Projects,
        threads: Threads,
    }

    impl World {
        pub fn new() -> Self {
            let project: ProjectShell = serde_json::from_value(json!({
                "id": "p1",
                "title": "harbor-api",
                "workspaceRoot": "/work/harbor-api",
                "defaultModelSelection": null,
                "scripts": [],
                "createdAt": "2026-01-01T00:00:00.000Z",
                "updatedAt": "2026-01-01T00:00:00.000Z",
            }))
            .unwrap();
            let mut world = Self::default();
            world.projects.insert("p1".into(), Arc::new(project));
            world
        }

        pub fn known(&self) -> Known<'_> {
            Known {
                config: None,
                projects: &self.projects,
                threads: &self.threads,
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use serde_json::json;

    use super::testing::{Berlin, World, task};
    use super::{Chat, Run, address, rows};

    #[test]
    fn schedules_in_words() {
        let world = World::new();
        let words = |schedule| {
            let rows = rows(&[task(schedule)], world.known(), &Berlin, None);
            rows[0].schedule.clone()
        };
        let fixed = |time: &str, weekdays: &[u8]| {
            words(json!({ "type": "fixed_time", "timeOfDay": time, "weekdays": weekdays }))
        };
        assert_eq!(fixed("2:05", &[]), "Daily at 02:05");
        assert_eq!(fixed("09:30", &[5, 4, 3, 2, 1, 1]), "Weekdays at 09:30");
        assert_eq!(fixed("09:00", &[3, 0]), "Sun, Wed at 09:00");
        let every = |ms: u64| words(json!({ "type": "interval", "everyMs": ms }));
        assert_eq!(every(21_600_000), "Every 6 hours");
        assert_eq!(every(3_600_000), "Every hour");
        assert_eq!(every(5_400_000), "Every 90 minutes");
        let once = json!({ "type": "once", "runAt": "2026-07-01T22:30:00.000Z" });
        assert_eq!(words(once), "Once, 2026-07-02 00:30");
    }

    #[test]
    fn a_row_tells_what_runs_and_where() {
        let mut task = task(json!({ "type": "interval", "everyMs": 60_000 }));
        task.last_run_status = "succeeded".parse().unwrap();
        task.last_run_queued = Some(true);
        task.thread_id = Some(vanish_contracts::ThreadId::new("old").unwrap());
        let world = World::new();
        let row = rows(&[task], world.known(), &Berlin, None).remove(0);
        assert_eq!(row.run, Run::Queued);
        assert_eq!(row.project_title, "harbor-api");
        let older = Chat {
            thread: "old".to_owned(),
            title: "Older thread".to_owned(),
        };
        assert_eq!(row.chat, Some(older));
    }

    #[test]
    fn an_address_starts_with_the_server() {
        let of = |base| address("/api/hooks/t1/x", Some(base));
        let (local, note) = of("ws://127.0.0.1:3773/ws");
        assert_eq!(local, "http://127.0.0.1:3773/api/hooks/t1/x");
        assert_eq!(note, "Only programs on this computer reach this address.");
        let (remote, note) = of("https://build.example.com");
        assert_eq!(remote, "https://build.example.com/api/hooks/t1/x");
        assert_eq!(note, "It works from wherever this server can be reached.");
    }
}
