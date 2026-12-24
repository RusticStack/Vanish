//! What leaves a record on its way to a client (\`WireProjection.ts\`): tool output, diffs and
//! other large bodies are cut or left out, and \`getTurnItem\` reads them on demand.

use serde_json::{Map, Value, json};
use vanish_contracts::{
    OrchestrationV2Checkpoint, OrchestrationV2CheckpointFileSummary,
    OrchestrationV2CheckpointFileTotals, OrchestrationV2ContextHandoff,
    OrchestrationV2NotificationSource, OrchestrationV2ProjectedTurnItem,
    OrchestrationV2ThreadProjection, OrchestrationV2TurnItem as TurnItem, lit,
};

use super::items::into_projection;
use super::tool;
use crate::model::DomainEvent;

/// A checkpoint over vendored or generated trees can list 15k files; the card needs a prefix.
const MAX_CHECKPOINT_FILES: usize = 200;
const MAX_DETAIL_BYTES: usize = 32_768;
const MAX_ON_DEMAND_BYTES: usize = 256 * 1024;
const TRUNCATION_MARKER: &str = "\n… output truncated for transport";

/// \`value\` within \`limit\` bytes, saying so when it was cut.
pub(crate) fn truncate_detail(value: &str, limit: usize) -> String {
    if value.len() <= limit {
        return value.to_owned();
    }
    // The marker counts toward the cap, so cutting cut text again leaves it unchanged.
    let budget = limit.saturating_sub(TRUNCATION_MARKER.len());
    format!("{}{TRUNCATION_MARKER}", tool::head_bytes(value, budget))
}

fn totals(files: &[OrchestrationV2CheckpointFileSummary]) -> OrchestrationV2CheckpointFileTotals {
    OrchestrationV2CheckpointFileTotals {
        count: files.len() as u64,
        additions: files.iter().map(|file| file.additions).sum(),
        deletions: files.iter().map(|file| file.deletions).sum(),
    }
}

/// A checkpoint as a thread's records and events carry it.
pub(crate) fn checkpoint(mut value: OrchestrationV2Checkpoint) -> OrchestrationV2Checkpoint {
    if value.files.len() > MAX_CHECKPOINT_FILES && value.files_total.is_none() {
        value.files_total = Some(totals(&value.files));
        value.files.truncate(MAX_CHECKPOINT_FILES);
    }
    // A runless checkpoint after the first one only rewinds the conversation.
    if value.app_run_ordinal.is_none() && value.run_id.is_none() && value.ordinal_within_scope > 0 {
        value.conversation_only = Some(lit::True);
    }
    value
}

pub(crate) fn context_handoff(
    mut value: OrchestrationV2ContextHandoff,
) -> OrchestrationV2ContextHandoff {
    value.history = None;
    value.body_omitted = None;
    value.summary_text = String::new();
    // Clients read the delivery status to offer a rewind; the item ids stay here.
    if let Some(delivery) = value.delivery.as_mut() {
        delivery.item_ids = Vec::new();
        delivery.omitted_item_ids = None;
        delivery.run_id = None;
    }
    value
}

fn has_value(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::String(text) => !text.trim().is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(object) => !object.is_empty(),
        Value::Bool(_) | Value::Number(_) => true,
    }
}

/// The item as rows, snapshots and events carry it.
pub(crate) fn turn_item(mut item: TurnItem) -> TurnItem {
    match &mut item {
        TurnItem::Notification(notification) => {
            if matches!(
                notification.source,
                OrchestrationV2NotificationSource::Command(_)
            ) && let Some(detail) = &notification.detail
                && detail.len() > MAX_DETAIL_BYTES
            {
                notification.detail = Some(truncate_detail(detail, MAX_DETAIL_BYTES));
                notification.detail_truncated = Some(true);
            }
        }
        TurnItem::Checkpoint(card) => {
            if card.files.len() > MAX_CHECKPOINT_FILES && card.files_total.is_none() {
                card.files_total = Some(totals(&card.files));
                card.files.truncate(MAX_CHECKPOINT_FILES);
            }
        }
        TurnItem::Handoff(handoff) => handoff.summary = None,
        TurnItem::CommandExecution(command) => {
            // A successful search can print "ENOENT", so output text decides only when the
            // provider reported no exit code.
            let failed = tool::command_failed(
                command.exit_code,
                command.output_indicates_failure == Some(true),
                command.output.as_deref(),
            );
            let output = command.output.take();
            if failed {
                command.output_indicates_failure = Some(true);
            }
            if output.is_some_and(|output| !output.trim().is_empty()) {
                command.output_omitted = Some(true);
            }
        }
        TurnItem::FileChange(change) => {
            change.old_str = None;
            change.new_str = None;
            let diff = change.diff_str.take();
            if change.status == vanish_contracts::OrchestrationV2TurnItemStatus::Failed
                && let Some(diff) = diff
                && !diff.trim().is_empty()
            {
                change.diff_str = Some(truncate_detail(&diff, MAX_DETAIL_BYTES));
            }
        }
        TurnItem::Subagent(task) => {
            task.prompt = truncate_detail(&task.prompt, MAX_DETAIL_BYTES);
            task.progress = task
                .progress
                .take()
                .map(|text| truncate_detail(&text, MAX_DETAIL_BYTES));
            task.result = task
                .result
                .take()
                .map(|text| truncate_detail(&text, MAX_DETAIL_BYTES));
        }
        TurnItem::DynamicTool(call) => {
            let raw = call.output.take();
            call.output = raw
                .as_ref()
                .and_then(|raw| tool::compact_output(raw, call.tool_name.as_deref()))
                .map(Value::Object);
            call.input = tool::summarize(&call.input);
            if raw.as_ref().is_some_and(has_value) || call.output_expired.is_some() {
                call.output_omitted = Some(true);
            }
        }
        _ => {}
    }
    item
}

pub(crate) fn projected_row(
    mut row: OrchestrationV2ProjectedTurnItem,
) -> OrchestrationV2ProjectedTurnItem {
    row.item = turn_item(row.item);
    row
}

/// A whole thread. \`items\` are its turn items as stored, before [\`turn_item\`].
pub(crate) fn projection(
    mut value: OrchestrationV2ThreadProjection,
    items: Vec<TurnItem>,
) -> OrchestrationV2ThreadProjection {
    value.checkpoints = value.checkpoints.into_iter().map(checkpoint).collect();
    value.context_handoffs = value
        .context_handoffs
        .into_iter()
        .map(context_handoff)
        .collect();
    value.turn_items = items
        .into_iter()
        .map(|item| into_projection(turn_item(item)))
        .collect();
    value.visible_turn_items = value
        .visible_turn_items
        .into_iter()
        .map(projected_row)
        .collect();
    value
}

pub(crate) fn event(event: DomainEvent) -> DomainEvent {
    match event {
        DomainEvent::TurnItemUpdated(mut update) => {
            update.payload = turn_item(update.payload);
            DomainEvent::TurnItemUpdated(update)
        }
        DomainEvent::ContextHandoffUpdated(mut update) => {
            update.payload = context_handoff(update.payload);
            DomainEvent::ContextHandoffUpdated(update)
        }
        DomainEvent::CheckpointCaptured(mut update) => {
            update.payload = checkpoint(update.payload);
            DomainEvent::CheckpointCaptured(update)
        }
        other => other,
    }
}

fn bounded_value(value: &Value) -> Value {
    match value {
        Value::String(text) => truncate_detail(text, MAX_ON_DEMAND_BYTES).into(),
        _ => match serde_json::to_string(value) {
            Ok(text) if text.len() <= MAX_ON_DEMAND_BYTES => value.clone(),
            Ok(text) => truncate_detail(&text, MAX_ON_DEMAND_BYTES).into(),
            Err(_) => "Unserializable tool value".into(),
        },
    }
}

/// A raster image block: its MIME type and whether it carries data.
fn image(block: &Value) -> Option<(String, bool)> {
    if block.get("type")?.as_str()? != "image" {
        return None;
    }
    let source = block.get("source").filter(|source| source.is_object());
    if let Some(source) = source
        && source.get("type").and_then(Value::as_str) != Some("base64")
    {
        return None;
    }
    let mime = match source {
        Some(source) => source.get("media_type"),
        None => block.get("mimeType"),
    }?
    .as_str()?
    .to_ascii_lowercase();
    let supported = ["image/jpeg", "image/png", "image/gif", "image/webp"];
    if !supported.contains(&mime.as_str()) {
        return None;
    }
    let data = source.unwrap_or(block).get("data");
    Some((mime, data.is_some_and(Value::is_string)))
}

fn without_image_data(value: &Value) -> Value {
    let omit = |block: &Value| match image(block) {
        Some((mime, true)) => json!({ "type": "image", "mimeType": mime }),
        _ => block.clone(),
    };
    match value {
        Value::Array(blocks) => blocks.iter().map(omit).collect(),
        Value::Object(object) => match object.get("content").and_then(Value::as_array) {
            Some(content) => {
                let mut object = object.clone();
                object.insert("content".to_owned(), content.iter().map(omit).collect());
                object.into()
            }
            None => omit(value),
        },
        _ => value.clone(),
    }
}

/// Ordered image markers survive truncation so clients can load images by index.
fn bounded_result(output: &Value) -> Value {
    let omitted = without_image_data(output);
    let bounded = bounded_value(&omitted);
    let Value::String(text) = &bounded else {
        return bounded;
    };
    if omitted.is_string() {
        return bounded;
    }
    let blocks = omitted
        .as_array()
        .or_else(|| omitted.get("content").and_then(Value::as_array))
        .cloned()
        .unwrap_or_else(|| vec![omitted.clone()]);
    let images: Vec<Value> = blocks
        .iter()
        .filter_map(image)
        .take(8)
        .map(|(mime, _)| json!({ "type": "image", "mimeType": mime }))
        .collect();
    if images.is_empty() {
        return bounded;
    }
    let mut parts = vec![json!({ "type": "text", "text": text })];
    parts.extend(images);
    parts.into()
}

fn json_len(value: &Value) -> usize {
    serde_json::to_string(value).map_or(0, |text| text.len())
}

/// An MCP app receives this result, so it stays an object: only the model facing text is cut.
fn bounded_app_result(result: &Value) -> Value {
    if bounded_value(result) == *result {
        return result.clone();
    }
    let content = result.get("content").and_then(Value::as_array);
    let (Some(object), Some(content)) = (result.as_object(), content) else {
        return bounded_result(result);
    };
    let mut rest: Map<String, Value> = object.clone();
    rest.insert("content".to_owned(), Value::Array(Vec::new()));
    let Some(mut remaining) = MAX_ON_DEMAND_BYTES.checked_sub(json_len(&rest.clone().into()))
    else {
        let text =
            format!("Tool result is too large to show here (over {MAX_ON_DEMAND_BYTES} bytes).");
        return json!({ "content": [{ "type": "text", "text": text }], "isError": true });
    };
    let mut kept = Vec::new();
    let content = without_image_data(&Value::Array(content.clone()));
    for block in content.as_array().into_iter().flatten() {
        // A comma separates every block after the first.
        if !kept.is_empty() {
            remaining = remaining.saturating_sub(1);
        }
        let bytes = json_len(block);
        if bytes <= remaining {
            kept.push(block.clone());
            remaining -= bytes;
            continue;
        }
        if block.get("type").and_then(Value::as_str) == Some("text")
            && let Some(text) = block.get("text").and_then(Value::as_str)
        {
            // JSON escaping can grow text sixfold: find the longest cut whose encoding fits.
            let cut = |limit: usize| {
                let mut block = block.clone();
                if let Some(block) = block.as_object_mut() {
                    block.insert("text".to_owned(), truncate_detail(text, limit).into());
                }
                block
            };
            let (mut low, mut high) = (TRUNCATION_MARKER.len(), remaining.min(text.len()));
            let mut fitting = None;
            while low <= high {
                let middle = usize::midpoint(low, high);
                let shorter = cut(middle);
                if json_len(&shorter) <= remaining {
                    fitting = Some(shorter);
                    low = middle + 1;
                } else {
                    high = middle - 1;
                }
            }
            kept.extend(fitting);
        }
        break;
    }
    rest.insert("content".to_owned(), kept.into());
    rest.into()
}

fn bounded_output(output: &Value) -> Value {
    let app = output
        .get(tool::MCP_APP_OUTPUT_KEY)
        .filter(|_| output.get("result").is_some())
        .and_then(|app| {
            let wrapped = json!({ tool::MCP_APP_OUTPUT_KEY: app });
            tool::compact_output(&wrapped, None)?.remove(tool::MCP_APP_OUTPUT_KEY)
        });
    match (app, output.get("result")) {
        (Some(app), Some(result)) => {
            json!({ tool::MCP_APP_OUTPUT_KEY: app, "result": bounded_app_result(result) })
        }
        _ => bounded_result(output),
    }
}

/// The item a client asks for when it opens a row, or \`None\` when its output has expired.
pub(crate) fn turn_item_detail(mut item: TurnItem) -> Option<TurnItem> {
    let cut = |text: &str| truncate_detail(text, MAX_ON_DEMAND_BYTES);
    match &mut item {
        TurnItem::Notification(notification) => {
            if matches!(
                notification.source,
                OrchestrationV2NotificationSource::Command(_)
            ) {
                notification.detail = notification.detail.as_deref().map(cut);
            }
        }
        TurnItem::CommandExecution(command) => {
            command.input = cut(&command.input);
            command.output = command.output.as_deref().map(cut);
        }
        TurnItem::DynamicTool(call) => {
            if call.output_expired.is_some() {
                return None;
            }
            call.input = bounded_value(&call.input);
            call.output = call.output.as_ref().map(bounded_output);
        }
        TurnItem::Reasoning(reasoning) => reasoning.text_omitted = None,
        TurnItem::Checkpoint(card) => card.files_omitted = None,
        TurnItem::Subagent(task) => {
            task.prompt_omitted = None;
            task.result_omitted = None;
            task.prompt = cut(&task.prompt);
            task.progress = task.progress.as_deref().map(cut);
            task.result = task.result.as_deref().map(cut);
        }
        TurnItem::FileChange(change) => {
            let (diff, old, new) = (
                change.diff_str.take(),
                change.old_str.take(),
                change.new_str.take(),
            );
            let no_diff = diff.as_deref().is_none_or(|diff| diff.trim().is_empty());
            change.diff_str = diff.as_deref().map(cut);
            if no_diff {
                change.old_str = old.as_deref().map(cut);
                change.new_str = new.as_deref().map(cut);
            }
        }
        TurnItem::Handoff(handoff) => handoff.summary = None,
        _ => {}
    }
    Some(item)
}
