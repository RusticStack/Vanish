//! A `result` message ends the turn: its status, failure and fallback reply.

use serde_json::Value;

use super::{Out, Translator, Turn, collapsed, echoed, str_of};
use crate::event::{Channel, Event, Failure, FailureClass, Status};
use crate::tools::Output;

const CONTEXT_WINDOW_FULL: &str = "Claude stopped: the prompt exceeds the model's context window. Run /compact or start a new thread.";

fn terminal_error(reason: &str, hint: Option<&str>) -> Option<String> {
    let message = match reason {
        "api_error" => hint.unwrap_or("Claude gave up after repeated API errors."),
        "malformed_tool_use_exhausted" => "Claude gave up after repeated malformed tool calls.",
        "budget_exhausted" => "Claude stopped: the turn's token budget was exhausted.",
        "structured_output_retry_exhausted" => {
            "Claude could not produce the requested structured output."
        }
        "tool_deferred_unavailable" => {
            "Claude could not resume a deferred tool call: the tool is no longer available."
        }
        "turn_setup_failed" => "Claude could not start the turn.",
        // Also means a full context; only rate-limit evidence sets the hint.
        "blocking_limit" => hint.unwrap_or(CONTEXT_WINDOW_FULL),
        "rapid_refill_breaker" => {
            "Claude stopped: the context refilled too quickly after compaction."
        }
        "prompt_too_long" => CONTEXT_WINDOW_FULL,
        "image_error" => "Claude stopped: an image in the conversation could not be processed.",
        "model_error" => "Claude stopped: the model returned an error.",
        _ => return None,
    };
    Some(message.to_owned())
}

fn is_aborted(result: &Value) -> bool {
    matches!(
        str_of(result, "terminal_reason"),
        "aborted_tools" | "aborted_streaming"
    )
}

fn errors(result: &Value) -> impl Iterator<Item = &str> {
    result["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

fn status_of(result: &Value, hint: Option<&str>) -> Status {
    // Explicit abort reasons override success envelopes.
    if is_aborted(result) {
        return Status::Interrupted;
    }
    if result["subtype"] == "success" {
        let api = result["api_error_status"].as_i64();
        let failed = matches!(api, Some(429 | 529))
            || terminal_error(str_of(result, "terminal_reason"), hint).is_some()
            || (result["is_error"] == true && hint.is_some());
        return if failed {
            Status::Failed
        } else {
            Status::Completed
        };
    }
    let text = errors(result).collect::<Vec<_>>().join("\n").to_lowercase();
    if text.contains("interrupt") {
        Status::Interrupted
    } else if text.contains("cancel") {
        Status::Cancelled
    } else {
        Status::Failed
    }
}

fn failure_of(result: &Value, hint: Option<&str>, usage_limited: bool) -> Option<Failure> {
    let success = result["subtype"] == "success";
    let api = result["api_error_status"].as_i64().filter(|_| success);
    let class = if api == Some(429) || usage_limited {
        FailureClass::UsageLimit
    } else {
        FailureClass::Provider
    };
    // "[ede_diagnostic]" lines are the CLI's own telemetry, not for the user.
    let listed = errors(result)
        .find(|e| !e.starts_with("[ede_diagnostic]"))
        .filter(|_| !success || result["is_error"] == true)
        .map(str::to_owned);
    let text = str_of(result, "result").trim();
    let api_text =
        (success && result["terminal_reason"] == "api_error" && text.starts_with("API Error:"))
            .then(|| text.chars().take(500).collect::<String>());
    let structured = match api {
        Some(529) => Some("Claude API is overloaded (529). Try again shortly.".to_owned()),
        Some(429) => Some("Claude API rate limit reached. Try again later.".to_owned()),
        _ => terminal_error(
            str_of(result, "terminal_reason"),
            hint.or(api_text.as_deref()),
        ),
    };
    if !success {
        let message = listed
            .or(structured)
            .unwrap_or_else(|| errors(result).collect::<Vec<_>>().join("\n"));
        return Some(Failure {
            class,
            message,
            code: Some(str_of(result, "subtype").to_owned()),
            retryable: None,
            resets_at: None,
        });
    }
    if result["is_error"] != true && structured.is_none() {
        return None;
    }
    let code = api.map_or_else(
        || {
            result["terminal_reason"]
                .as_str()
                .unwrap_or("sdk_result_error")
                .to_owned()
        },
        |status| format!("api_error_{status}"),
    );
    Some(Failure {
        class,
        message: listed
            .or(structured)
            .or_else(|| hint.map(str::to_owned))
            .unwrap_or_else(|| str_of(result, "result").to_owned()),
        code: Some(code),
        retryable: matches!(api, Some(429 | 529)).then_some(true),
        resets_at: None,
    })
}

/// The reset that lets the turn continue: the latest, unknown when any window's is unknown.
/// A model's own window does not park the others.
fn reset_time(limits: &[(String, Option<i64>)]) -> Option<i64> {
    if limits.iter().any(|(_, at)| at.is_none()) {
        return None;
    }
    limits.iter().filter_map(|(_, at)| *at).max()
}

impl Translator {
    pub(super) fn result(&mut self, result: &Value, out: &mut Out) {
        // The end of a turn something else began while our prompt still waits to be read.
        let another = !self.turn.interrupted && self.answers_another_prompt(result);
        if another {
            if !self.echoes_early {
                // It was shown as part of the prompt's turn, which goes on.
                self.end_blocks(Status::Completed, out);
                return;
            }
            out.events.push_back(Event::OtherTurn);
        }
        out.events.push_back(Event::ResultMessage(result.clone()));
        if result["subtype"] == "success"
            && result["is_error"] != true
            && result["local_command"] == "rename"
            && let Some(title) = self.title.take()
        {
            out.events.push_back(Event::Renamed { title });
        }
        // A background task's report can end a native turn that ran no model request.
        if result["origin"]["kind"] == "task-notification" && result["num_turns"] == 0 {
            return;
        }
        let interrupted = self.turn.interrupted;
        if !another
            && !(result["origin"]["kind"] == "task-notification" && self.awaiting.is_empty())
        {
            self.awaiting.clear();
        }
        if !interrupted && self.turn.steered && is_aborted(result) {
            // The steer cut this native turn off; its reply arrives with the next result.
            self.end_blocks(Status::Interrupted, out);
            return;
        }
        let success = result["subtype"] == "success";
        let usage_limited = !self.turn.signed_out
            && (!self.turn.rejected.is_empty() || self.turn.assistant_limited)
            && (!success || matches!(result["api_error_status"].as_i64(), None | Some(429)))
            && matches!(
                result["terminal_reason"].as_str(),
                None | Some("api_error" | "blocking_limit")
            );
        let hint = if success && result["api_error_status"] == 403 {
            Some(str_of(result, "result").to_owned())
        } else if self.turn.signed_out {
            Some(self.signed_out_message.clone())
        } else {
            usage_limited.then(|| {
                "Claude usage limit reached. Send the message again once the limit resets."
                    .to_owned()
            })
        };
        let status = if interrupted {
            Status::Interrupted
        } else {
            status_of(result, hint.as_deref())
        };
        let mut failure = if interrupted {
            None
        } else {
            failure_of(result, hint.as_deref(), usage_limited)
        };
        if let Some(failure) = failure
            .as_mut()
            .filter(|f| f.class == FailureClass::UsageLimit)
        {
            failure.resets_at = reset_time(&self.turn.rejected);
        }

        // A command that answers without a model request has only the result's text.
        let text = str_of(result, "result");
        if success
            && status != Status::Failed
            && result["is_error"] != true
            && result["local_command"] != "compact"
            && !self.turn.replied
            && !text.is_empty()
            && !self
                .turn
                .notices
                .iter()
                .any(|n| collapsed(n) == collapsed(text))
        {
            let id = str_of(result, "uuid").to_owned();
            self.block(id, None, Channel::Text, text.to_owned(), status, out);
        }

        self.end_open(status, out);
        out.events.push_back(Event::TurnEnd {
            status,
            failure,
            usage: result.get("usage").cloned(),
            total_cost_usd: result["total_cost_usd"].as_f64(),
        });
        self.turn = Turn::default();
        // A prompt still unanswered keeps its turn open.
        self.turn.active = !self.awaiting.is_empty();
    }

    /// Whether this is the result of a turn that a background task or another session began
    /// while a prompt is still unanswered.
    fn answers_another_prompt(&self, result: &Value) -> bool {
        let ours = |uuid: &str| self.awaiting.iter().any(|a| a == uuid);
        let names_prompts = echoed(result).next().is_some() || self.echoes_prompts;
        !self.awaiting.is_empty()
            && result["origin"]["kind"]
                .as_str()
                .is_some_and(|kind| kind != "human")
            && names_prompts
            && !echoed(result).any(ours)
    }

    /// Ends whatever the turn left running.
    pub(super) fn end_open(&mut self, status: Status, out: &mut Out) {
        self.end_blocks(status, out);
        let ending = if status == Status::Completed {
            Status::Failed
        } else {
            status
        };
        while let Some(id) = self.tools.first().map(|t| t.id.clone()) {
            self.end_tool(&id, ending, &Output::None, out);
        }
        if let Some(id) = self.turn.compaction.take() {
            out.events.push_back(Event::Compaction {
                id,
                status: ending,
                before_tokens: None,
                after_tokens: None,
            });
        }
        let waiting: Vec<u64> = self.pending.keys().copied().collect();
        for id in waiting {
            self.cancel(id, out);
        }
        self.message_id = None;
        self.sent.clear();
        self.counters.clear();
        self.partial_inputs.clear();
    }

    /// Finishes the blocks still streaming.
    pub(super) fn end_blocks(&mut self, status: Status, out: &mut Out) {
        let mut open: Vec<_> = self.blocks.drain().collect();
        open.sort_by_key(|(index, _)| *index);
        for (_, block) in open {
            if !block.text.is_empty() {
                self.block(block.id, None, block.channel, block.text, status, out);
            }
        }
    }
}
