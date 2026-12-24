//! Reads the client served for `agy`'s `client_view_file` calls.
//!
//! `agy` never completes such a call of a subagent, and then fails every open call with the next
//! unrelated error. What was served is reported as completed instead.

use indexmap::IndexMap;
use serde_json::Value;

const TITLES: [&str; 2] = ["Running client_view_file", "Run client_view_file?"];

struct Read {
    path: String,
    /// Whether it was served, once it was asked for.
    served: Option<bool>,
}

/// The reads since the last prompt.
#[derive(Default)]
pub(super) struct Reads {
    open: IndexMap<String, Read>,
    /// Asked for before their call was announced.
    early: Vec<(String, bool)>,
}

fn target(update: &Value) -> Option<&str> {
    TITLES.contains(&update["title"].as_str()?).then_some(())?;
    update["locations"][0]["path"]
        .as_str()
        .or_else(|| update["rawInput"]["absolute_path"].as_str())
        .filter(|path| !path.is_empty())
}

impl Reads {
    /// The calls of earlier prompts are settled and take no credit.
    pub(super) fn reset(&mut self) {
        self.open.clear();
        self.early.clear();
    }

    /// Credits an answered read to the oldest open call of its path. Returns the call it completes.
    pub(super) fn answered(&mut self, path: &str, served: bool) -> Option<String> {
        let open = self
            .open
            .iter_mut()
            .find(|(_, read)| read.path == path && read.served.is_none());
        let Some((id, read)) = open else {
            self.early.push((path.to_owned(), served));
            return None;
        };
        read.served = Some(served);
        served.then(|| id.clone())
    }

    /// Corrects the `update` of a `session/update`.
    pub(super) fn repair(&mut self, update: &mut Value) {
        if !matches!(
            update["sessionUpdate"].as_str(),
            Some("tool_call" | "tool_call_update")
        ) {
            return;
        }
        let Some(id) = update["toolCallId"].as_str().map(str::to_owned) else {
            return;
        };
        if let Some(path) = target(update)
            && !self.open.contains_key(&id)
        {
            let early = self.early.iter().position(|(known, _)| known == path);
            let read = Read {
                path: path.to_owned(),
                served: early.map(|index| self.early.remove(index).1),
            };
            self.open.insert(id.clone(), read);
        }
        let status = update["status"].as_str();
        let ends = matches!(status, Some("completed" | "failed"));
        if !ends && !matches!(status, Some("pending" | "in_progress")) {
            return;
        }
        let served = self.open.get(&id).and_then(|read| read.served) == Some(true);
        if served && status != Some("completed") {
            update["status"] = "completed".into();
            if ends && let Some(update) = update.as_object_mut() {
                // The error is about another call.
                update.shift_remove("rawOutput");
            }
        }
        if ends {
            self.open.shift_remove(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn call(id: &str, status: &str) -> Value {
        json!({
            "sessionUpdate": "tool_call", "toolCallId": id, "title": TITLES[0],
            "kind": "read", "status": status, "locations": [{"path": "/repo/a.ts"}],
        })
    }

    fn failed(id: &str) -> Value {
        json!({
            "sessionUpdate": "tool_call_update", "toolCallId": id, "status": "failed",
            "rawOutput": "Tool execution failed",
        })
    }

    fn repaired(reads: &mut Reads, mut update: Value) -> Value {
        reads.repair(&mut update);
        update
    }

    #[test]
    fn a_served_read_is_complete_whatever_agy_says() {
        let mut reads = Reads::default();
        for id in ["first", "second"] {
            assert_eq!(
                repaired(&mut reads, call(id, "pending"))["status"],
                "pending"
            );
        }
        assert_eq!(reads.answered("/repo/a.ts", true).as_deref(), Some("first"));
        assert_eq!(reads.answered("/repo/a.ts", false), None);
        let first = repaired(&mut reads, failed("first"));
        assert_eq!(first["status"], "completed");
        assert_eq!(first.get("rawOutput"), None);
        assert_eq!(repaired(&mut reads, failed("second")), failed("second"));
    }

    #[test]
    fn a_read_can_be_served_before_its_call_is_announced() {
        let mut reads = Reads::default();
        assert_eq!(reads.answered("/repo/a.ts", true), None);
        let announced = repaired(&mut reads, call("late", "in_progress"));
        assert_eq!(announced["status"], "completed");
        reads.reset();
        assert_eq!(repaired(&mut reads, failed("late")), failed("late"));
    }
}
