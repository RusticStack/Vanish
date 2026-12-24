//! Results `agy` does not pass on: its updates carry a summary instead. What the chat shows as
//! more than a tool call is kept here until the bridge asks for it.

use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

use serde_json::Value;
use vanish_contracts::ThreadId;

const TOOLS: [&str; 2] = ["html_render", "send_to_user"];
/// They are taken when the agent reports the call, a moment later.
const LIMIT: usize = 8;

struct Call {
    thread: ThreadId,
    tool: String,
    input: Value,
    result: Value,
}

#[derive(Default)]
pub(crate) struct Kept(Mutex<VecDeque<Call>>);

impl Kept {
    pub fn is_for(tool: &str) -> bool {
        TOOLS.contains(&tool)
    }

    pub fn add(&self, thread: ThreadId, tool: &str, input: Value, result: Value) {
        let mut calls = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if calls.len() == LIMIT {
            calls.pop_front();
        }
        calls.push_back(Call {
            thread,
            tool: tool.to_owned(),
            input,
            result,
        });
    }

    pub fn take(
        &self,
        thread: &ThreadId,
        tool: &str,
        same: &dyn Fn(&Value) -> bool,
    ) -> Option<Value> {
        let mut calls = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let at = calls
            .iter()
            .position(|call| call.thread == *thread && call.tool == tool && same(&call.input))?;
        calls.remove(at).map(|call| call.result)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a test ends there")]

    use serde_json::json;

    use super::*;

    #[test]
    fn a_result_is_given_once_and_to_its_own_call() {
        let kept = Kept::default();
        let thread = |id: &str| ThreadId::new(id).unwrap();
        for (id, text) in [("a", "one"), ("a", "two"), ("b", "one")] {
            kept.add(thread(id), "send_to_user", json!(text), json!([id, text]));
        }
        let take =
            |id: &str, tool: &str, text: &str| kept.take(&thread(id), tool, &|input| input == text);
        assert_eq!(take("a", "html_render", "two"), None);
        assert_eq!(take("a", "send_to_user", "two"), Some(json!(["a", "two"])));
        assert_eq!(take("a", "send_to_user", "two"), None);
        for _ in 0..LIMIT {
            kept.add(thread("c"), "html_render", json!(""), json!(""));
        }
        assert_eq!(take("b", "send_to_user", "one"), None);
    }
}
