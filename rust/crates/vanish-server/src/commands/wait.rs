//! Following a run of a thread to its end, and reading what it said.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use vanish_contracts::{
    OrchestratorMcpThreadDetail, OrchestratorMcpThreadReadResult, OrchestratorMcpThreadTimelineItem,
};

use super::tools::Tools;
use super::{Failure, NEEDS_ANSWER, Outcome, say, say_json};

/// A run that stops to ask something is only noticed between two waits.
const WAIT_MS: u64 = 15_000;
/// Between the end of background work and the run it wakes, the thread looks settled.
const WAKE_WITHIN: Duration = Duration::from_secs(10);
const WAKE_LOOK: Duration = Duration::from_millis(500);
const PAGE: u64 = 100;
const ITEM_CHARS: u64 = 20_000;
/// The runs a wake can be found in.
const RUNS: u64 = 50;

pub(super) type Item = OrchestratorMcpThreadTimelineItem;

#[derive(Clone, Copy)]
pub(super) enum View {
    Messages,
    Activity,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Waited {
    timed_out: bool,
    run_id: Option<String>,
    status: String,
    result_run: Option<ResultRun>,
    #[serde(default, deserialize_with = "present")]
    output: Option<Value>,
}

/// `null` is an output too.
fn present<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(value).map(Some)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResultRun {
    run_id: String,
    status: String,
}

struct Ended {
    run_id: String,
    status: String,
    output: Option<Value>,
}

pub(super) fn is_over(status: &str) -> bool {
    [
        "completed",
        "failed",
        "cancelled",
        "interrupted",
        "rolled_back",
    ]
    .contains(&status)
}

/// After a reconnect, a draft the provider took back can come after the reply that replaced it.
pub(super) fn is_withdrawn(item: &Item) -> bool {
    item.r#type == "assistant_message"
        && item.status.as_str() == "cancelled"
        && item.text.as_deref() == Some("")
}

pub(super) struct Thread<'a> {
    pub(super) tools: &'a Tools,
    pub(super) id: &'a str,
}

impl Thread<'_> {
    async fn read(&self, more: Value) -> Result<OrchestratorMcpThreadReadResult, Failure> {
        let mut arguments = json!({ "threadId": self.id, "limit": 1, "runLimit": 1 });
        if let (Value::Object(arguments), Value::Object(more)) = (&mut arguments, more) {
            arguments.extend(more);
        }
        self.tools.call("vanish_thread_read", arguments).await
    }

    pub(super) async fn detail(&self) -> Result<OrchestratorMcpThreadDetail, Failure> {
        Ok(self.read(json!({})).await?.thread)
    }

    /// The items at the end of the thread, oldest first, read back page by page until `enough`.
    pub(super) async fn latest(
        &self,
        view: View,
        enough: impl Fn(&[Item]) -> bool,
    ) -> Result<Vec<Item>, Failure> {
        let view = match view {
            View::Messages => "messages",
            View::Activity => "activity",
        };
        let mut items: Vec<Item> = Vec::new();
        let mut before = None;
        loop {
            let mut more = json!({ "view": view, "limit": PAGE, "maxCharsPerItem": ITEM_CHARS });
            if let Some(before) = before {
                more["beforePosition"] = Value::from(before);
            }
            let page = self.read(more).await?;
            let mut read = page.items;
            read.append(&mut items);
            items = read;
            before = page.earlier_position.flatten();
            if before.is_none() || enough(&items) {
                return Ok(items);
            }
        }
    }

    /// All of an item's text, of which a page only has the beginning.
    pub(super) async fn full_text(&self, item: &Item) -> Result<String, Failure> {
        let mut text = item.text.clone().unwrap_or_default();
        let mut offset = item
            .next_text_offset
            .flatten()
            .filter(|_| item.text_truncated);
        while let Some(from) = offset {
            let page = self.read(json!({
                "itemId": item.item_id,
                "textOffset": from,
                "maxCharsPerItem": ITEM_CHARS,
            }));
            let page = page.await?;
            let Some(part) = page.items.iter().find(|part| part.item_id == item.item_id) else {
                break;
            };
            text.push_str(part.text.as_deref().unwrap_or_default());
            offset = part
                .next_text_offset
                .flatten()
                .filter(|_| part.text_truncated);
        }
        Ok(text)
    }

    /// The last item of this type in a run.
    async fn said(&self, run_id: &str, view: View, kind: &str) -> Result<Option<String>, Failure> {
        let wanted = |item: &&Item| {
            item.run_id
                .as_ref()
                .is_some_and(|run| run.as_str() == run_id)
                && item.r#type == kind
                && !is_withdrawn(item)
        };
        let items = self
            .latest(view, |items| items.iter().any(|item| wanted(&item)))
            .await?;
        match items.iter().rev().find(wanted) {
            Some(item) => self.full_text(item).await.map(Some),
            None => Ok(None),
        }
    }

    pub(super) async fn error_of(&self, run_id: &str) -> Result<Option<String>, Failure> {
        self.said(run_id, View::Activity, "error").await
    }

    async fn wait(
        &self,
        run_id: Option<&str>,
        timeout_ms: u64,
        settled: bool,
    ) -> Result<Waited, Failure> {
        let mut arguments = json!({ "threadId": self.id, "timeoutMs": timeout_ms });
        if let Some(run_id) = run_id {
            arguments["runId"] = run_id.into();
        }
        if settled {
            arguments["untilDelegatedWorkSettled"] = true.into();
        }
        self.tools.call("vanish_thread_wait", arguments).await
    }

    /// Whether nothing runs and nothing is left running in the background.
    pub(super) async fn is_idle(&self) -> Result<bool, Failure> {
        Ok(!self.wait(None, 1, true).await?.timed_out)
    }

    /// The runs after this one with their states, and whether a message of somebody else is in
    /// one of them: background work wakes a run with a notification, never with a message.
    async fn later(&self, run_id: &str) -> Result<(Vec<(String, String)>, bool), Failure> {
        let runs = self.read(json!({ "runLimit": RUNS })).await?.recent_runs;
        let Some(own) = runs.iter().find(|run| run.run_id.as_str() == run_id) else {
            return Ok((Vec::new(), true));
        };
        let later: Vec<(String, String)> = runs
            .iter()
            .filter(|run| run.ordinal > own.ordinal)
            .map(|run| (run.run_id.to_string(), run.status.as_str().to_owned()))
            .collect();
        if later.is_empty() {
            return Ok((later, false));
        }
        let is_later = |item: &Item| {
            let run = item.run_id.as_ref().map(|run| run.as_str());
            later.iter().any(|(id, _)| run == Some(id))
        };
        let own_seen = |items: &[Item]| {
            let own = |item: &Item| {
                item.run_id
                    .as_ref()
                    .is_some_and(|run| run.as_str() == run_id)
            };
            items.iter().any(own)
        };
        let items = self.latest(View::Messages, own_seen).await?;
        let sent = items
            .iter()
            .any(|item| item.r#type == "user_message" && is_later(item));
        Ok((later, sent))
    }

    /// Waits for exactly this run, so that a message sent meanwhile cannot stand in for it.
    /// `None` when it waits for an answer.
    async fn end_of(&self, run_id: &str) -> Result<Option<Ended>, Failure> {
        let mut timeout = WAIT_MS;
        loop {
            let waited = self.wait(Some(run_id), timeout, false).await?;
            if !waited.timed_out {
                return Ok(Some(Ended {
                    run_id: waited.run_id.unwrap_or_else(|| run_id.to_owned()),
                    status: waited.status,
                    output: waited.output,
                }));
            }
            if timeout == 1 {
                return Ok(None);
            }
            // The count is the thread's: if the run ended since, a later run asks. Look again.
            let asked = self.detail().await?.pending_request_count > 0;
            timeout = if asked { 1 } else { WAIT_MS };
        }
    }

    /// Whether work that ended just now wakes a run.
    async fn wakes(&self, run_id: &str) -> Result<bool, Failure> {
        let until = tokio::time::Instant::now() + WAKE_WITHIN;
        while tokio::time::Instant::now() < until {
            tokio::time::sleep(WAKE_LOOK).await;
            let (later, sent) = self.later(run_id).await?;
            if sent || !later.is_empty() {
                return Ok(!sent);
            }
        }
        Ok(false)
    }

    /// After `ended`: the runs its background work wakes, as long as nobody else sends.
    async fn follow(&self, mut ended: Ended) -> Result<Option<Ended>, Failure> {
        let mut work_went_on = false;
        loop {
            let waited = self.wait(Some(&ended.run_id), WAIT_MS, true).await?;
            // A later run can hand in what the run owes.
            if waited.output.is_some() {
                ended.output = waited.output;
            }
            let (later, sent) = self.later(&ended.run_id).await?;
            if sent {
                return Ok(Some(ended));
            }
            if waited.timed_out {
                work_went_on = true;
                if self.detail().await?.pending_request_count > 0 {
                    return Ok(None);
                }
                continue;
            }
            let last = waited.result_run;
            if let Some(run) = last.filter(|run| later.iter().any(|(id, _)| *id == run.run_id)) {
                ended.run_id = run.run_id;
                ended.status = run.status;
                return Ok(Some(ended));
            }
            let goes_on = work_went_on
                && (later.iter().any(|(_, status)| !is_over(status))
                    || (later.is_empty() && self.wakes(&ended.run_id).await?));
            if !goes_on {
                return Ok(Some(ended));
            }
        }
    }

    /// Waits for the run and prints its reply. With `--json` the result is always printed, so
    /// that a script also has the thread of a run that failed.
    pub(super) async fn finish(&self, run_id: &str, follow: bool, as_json: bool) -> Outcome {
        let mut ended = self.end_of(run_id).await?;
        if follow
            && ended
                .as_ref()
                .is_some_and(|ended| ended.status == "completed")
        {
            ended = match ended {
                Some(ended) => self.follow(ended).await?,
                None => None,
            };
        }
        let waits = ended.is_none();
        let Ended {
            run_id,
            status,
            output,
        } = ended.unwrap_or_else(|| Ended {
            run_id: run_id.to_owned(),
            status: "waiting".to_owned(),
            output: None,
        });
        let completed = status == "completed";
        let reply = match completed {
            true => {
                self.said(&run_id, View::Messages, "assistant_message")
                    .await?
            }
            false => None,
        };
        let error = match completed || waits {
            true => None,
            false => self.error_of(&run_id).await?,
        };
        if as_json {
            let mut result = json!({
                "threadId": self.id,
                "runId": run_id,
                "status": status,
                "reply": reply,
                "error": error,
            });
            if let Some(output) = output {
                result["output"] = output;
            }
            say_json(&result)?;
        } else if let Some(reply) = reply {
            say(reply);
        }
        if waits {
            return Err(Failure {
                says: format!(
                    "Thread {} is waiting for an answer. Open it in Vanish to respond.",
                    self.id
                ),
                code: NEEDS_ANSWER,
            });
        }
        if completed {
            return Ok(());
        }
        let why = error.map_or_else(|| ".".to_owned(), |error| format!(": {error}"));
        Err(Failure::new(format!(
            "Thread {} stopped with status {status}{why}",
            self.id
        )))
    }
}
