//! Leaves out default and derived fields of shell rows, and interns repeated strings.

use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::check::utf16_len;

type Object = Map<String, Value>;

/// What a shell value holds.
#[derive(Clone, Copy)]
pub(super) enum Target {
    /// Projects and threads, at the top level or under `key`.
    Snapshot {
        key: Option<&'static str>,
        empty_arrays: &'static [&'static str],
    },
    /// One thread row under this key.
    Thread(&'static str),
    /// One project row under this key.
    Project(&'static str),
}

type TargetOf = fn(&Object) -> Option<Target>;

/// The value a field has when it is left out.
#[derive(Clone, Copy)]
enum Default {
    Null,
    EmptyArray,
    Text(&'static str),
    Flag(bool),
    Zero,
}

impl Default {
    fn matches(self, value: &Value) -> bool {
        match self {
            Self::Null => value.is_null(),
            Self::EmptyArray => value.as_array().is_some_and(Vec::is_empty),
            Self::Text(text) => value.as_str() == Some(text),
            Self::Flag(flag) => value.as_bool() == Some(flag),
            Self::Zero => value.as_f64() == Some(0.0),
        }
    }

    fn value(self) -> Value {
        match self {
            Self::Null => Value::Null,
            Self::EmptyArray => Value::Array(Vec::new()),
            Self::Text(text) => text.into(),
            Self::Flag(flag) => flag.into(),
            Self::Zero => 0.into(),
        }
    }
}

/// The fields of a thread row that have a default.
const THREAD_DEFAULTS: &[(&str, Default)] = &[
    ("createdBy", Default::Text("user")),
    ("creationSource", Default::Text("web")),
    ("runtimeMode", Default::Text("full-access")),
    ("interactionMode", Default::Text("default")),
    ("branch", Default::Null),
    ("worktreePath", Default::Null),
    ("forkedFrom", Default::Null),
    ("activeProviderThreadId", Default::Null),
    ("latestRunId", Default::Null),
    ("latestRunRequestedAt", Default::Null),
    ("latestRunStartedAt", Default::Null),
    ("latestRunCompletedAt", Default::Null),
    ("latestRunStopRequested", Default::Flag(false)),
    ("latestRunBackgroundWake", Default::Flag(false)),
    ("latestRunQuiet", Default::Flag(false)),
    ("activeRunId", Default::Null),
    ("activityRunStartedAt", Default::Null),
    ("activityRunStatus", Default::Null),
    ("blockedOnThreadWait", Default::Flag(false)),
    ("status", Default::Text("idle")),
    ("lastError", Default::Null),
    ("lastErrorClass", Default::Null),
    ("lastErrorCode", Default::Null),
    ("usageLimitResetAt", Default::Null),
    ("pendingRuntimeRequest", Default::Null),
    ("latestVisibleMessage", Default::Null),
    ("latestUserMessageAt", Default::Null),
    ("latestUserAuthoredMessageAt", Default::Null),
    ("hasActionableProposedPlan", Default::Flag(false)),
    ("pendingBackgroundTasks", Default::EmptyArray),
    ("providerInstanceHistory", Default::EmptyArray),
    ("goal", Default::Null),
    ("itemCount", Default::Zero),
    ("archivedAt", Default::Null),
    ("settledOverride", Default::Null),
    ("settledAt", Default::Null),
    ("unsettledAt", Default::Null),
    ("snoozedUntil", Default::Null),
    ("snoozedAt", Default::Null),
    ("limitRecovery", Default::Null),
    ("pinnedAt", Default::Null),
    ("autoSettleDisabledAt", Default::Null),
    ("pinOrderKey", Default::Null),
    ("lastVisitedAt", Default::Null),
    ("opens", Default::Null),
    ("titleRegeneration", Default::Null),
    ("lastTitleRegeneration", Default::Null),
    ("deletedAt", Default::Null),
];

const PROJECT_DEFAULTS: &[(&str, Default)] = &[
    ("defaultModelSelection", Default::Null),
    ("scripts", Default::EmptyArray),
];

const LINEAGE_NULL_KEYS: [&str; 2] = ["parentThreadId", "relationshipToParent"];

const PROJECT_INTERN_KEYS: [&str; 2] = ["id", "workspaceRoot"];
const THREAD_INTERN_KEYS: [&str; 8] = [
    "id",
    "projectId",
    "providerInstanceId",
    "branch",
    "worktreePath",
    "activeProviderThreadId",
    "latestRunId",
    "activeRunId",
];

fn drop_defaults(row: &mut Object, defaults: &[(&str, Default)]) {
    row.retain(|key, value| {
        !defaults
            .iter()
            .any(|(name, default)| name == key && default.matches(value))
    });
}

fn add_defaults(row: &mut Object, defaults: &[(&str, Default)]) {
    if row.len() < defaults.len() {
        let mut full = Object::with_capacity(row.len() + defaults.len() + 4);
        full.extend(std::mem::take(row));
        *row = full;
    }
    for (key, default) in defaults {
        if !row.contains_key(*key) {
            row.insert((*key).to_owned(), default.value());
        }
    }
}

/// The value `updatedAt` has when it is left out of a thread row.
fn thread_updated_at(row: &Object) -> Option<&str> {
    row.get("settledAt")
        .and_then(Value::as_str)
        .or_else(|| row.get("createdAt").and_then(Value::as_str))
}

fn selection_instance(row: &Object) -> Option<&str> {
    row.get("modelSelection")?.get("instanceId")?.as_str()
}

fn compact_thread(row: &mut Object) {
    let item_count = row.get("itemCount").and_then(Value::as_f64).unwrap_or(0.0);
    let omit_instance = selection_instance(row).is_some()
        && row.get("providerInstanceId").and_then(Value::as_str) == selection_instance(row);
    let omit_visible = row.get("visibleItemCount").and_then(Value::as_f64) == Some(item_count);
    let omit_updated = thread_updated_at(row).is_some()
        && row.get("updatedAt").and_then(Value::as_str) == thread_updated_at(row);
    let id = row.get("id").cloned();

    drop_defaults(row, THREAD_DEFAULTS);
    if omit_instance {
        row.shift_remove("providerInstanceId");
    }
    if omit_visible {
        row.shift_remove("visibleItemCount");
    }
    if omit_updated {
        row.shift_remove("updatedAt");
    }
    if let Some(Value::Object(lineage)) = row.get_mut("lineage") {
        lineage.retain(|key, value| {
            !(value.is_null() && LINEAGE_NULL_KEYS.contains(&key.as_str())
                || key == "rootThreadId" && id.as_ref() == Some(value))
        });
        if lineage.is_empty() {
            row.shift_remove("lineage");
        }
    }
}

fn expand_thread(row: &mut Object) {
    add_defaults(row, THREAD_DEFAULTS);
    if !row.contains_key("providerInstanceId")
        && let Some(instance) = selection_instance(row).map(str::to_owned)
    {
        row.insert("providerInstanceId".to_owned(), instance.into());
    }
    if !row.contains_key("visibleItemCount")
        && let Some(count) = row.get("itemCount").filter(|count| count.is_number())
    {
        row.insert("visibleItemCount".to_owned(), count.clone());
    }
    if !row.contains_key("updatedAt")
        && let Some(updated_at) = thread_updated_at(row).map(str::to_owned)
    {
        row.insert("updatedAt".to_owned(), updated_at.into());
    }
    let id = row.get("id").and_then(Value::as_str).map(str::to_owned);
    match row.get_mut("lineage") {
        Some(Value::Object(lineage)) => {
            for key in LINEAGE_NULL_KEYS {
                if !lineage.contains_key(key) {
                    lineage.insert(key.to_owned(), Value::Null);
                }
            }
            if let Some(id) = id
                && !lineage.contains_key("rootThreadId")
            {
                lineage.insert("rootThreadId".to_owned(), id.into());
            }
        }
        Some(_) => {}
        None => {
            if let Some(id) = id {
                row.insert(
                    "lineage".to_owned(),
                    serde_json::json!({
                        "parentThreadId": null,
                        "relationshipToParent": null,
                        "rootThreadId": id,
                    }),
                );
            }
        }
    }
}

fn compact_project(row: &mut Object) {
    let omit_updated = row.get("createdAt").is_some_and(Value::is_string)
        && row.get("updatedAt") == row.get("createdAt");
    drop_defaults(row, PROJECT_DEFAULTS);
    if omit_updated {
        row.shift_remove("updatedAt");
    }
}

fn expand_project(row: &mut Object) {
    add_defaults(row, PROJECT_DEFAULTS);
    if !row.contains_key("updatedAt")
        && let Some(created_at) = row.get("createdAt").filter(|at| at.is_string())
    {
        row.insert("updatedAt".to_owned(), created_at.clone());
    }
}

/// Calls `visit` on each object in the array `container[key]`.
fn rows(container: &mut Object, key: &str, visit: &mut impl FnMut(&mut Object)) {
    if let Some(Value::Array(items)) = container.get_mut(key) {
        items
            .iter_mut()
            .filter_map(Value::as_object_mut)
            .for_each(visit);
    }
}

fn model_selection(row: &mut Object, key: &str, visit: &mut impl FnMut(&mut Value)) {
    if let Some(Value::Object(selection)) = row.get_mut(key) {
        for field in ["instanceId", "model"] {
            if let Some(value) = selection.get_mut(field) {
                visit(value);
            }
        }
    }
}

/// Calls `visit` on every internable slot, in the order ids are numbered.
fn strings(container: &mut Object, visit: &mut impl FnMut(&mut Value)) {
    rows(container, "projects", &mut |project| {
        for key in PROJECT_INTERN_KEYS {
            if let Some(value) = project.get_mut(key) {
                visit(value);
            }
        }
        model_selection(project, "defaultModelSelection", visit);
    });
    for list in ["threads", "archivedThreads"] {
        rows(container, list, &mut |thread| {
            for key in THREAD_INTERN_KEYS {
                if let Some(value) = thread.get_mut(key) {
                    visit(value);
                }
            }
            model_selection(thread, "modelSelection", visit);
            if let Some(Value::Object(lineage)) = thread.get_mut("lineage") {
                for key in ["parentThreadId", "rootThreadId"] {
                    if let Some(value) = lineage.get_mut(key) {
                        visit(value);
                    }
                }
            }
            if let Some(Value::Array(history)) = thread.get_mut("providerInstanceHistory") {
                history.iter_mut().for_each(&mut *visit);
            }
        });
    }
}

/// Interns the strings used at least twice and returns the table.
fn intern(container: &mut Object) -> Vec<Value> {
    let mut counts = HashMap::<String, u32>::new();
    strings(container, &mut |value| {
        if let Value::String(text) = value
            && utf16_len(text) >= 2
        {
            *counts.entry(text.clone()).or_default() += 1;
        }
    });
    let mut positions = HashMap::<String, usize>::new();
    let mut ids = Vec::new();
    strings(container, &mut |value| {
        if let Value::String(text) = value
            && counts.get(text.as_str()).is_some_and(|count| *count >= 2)
        {
            let position = *positions.entry(text.clone()).or_insert_with(|| {
                ids.push(Value::String(text.clone()));
                ids.len() - 1
            });
            *value = position.into();
        }
    });
    ids
}

fn resolve(container: &mut Object, ids: &[Value]) {
    strings(container, &mut |value| {
        let text = value
            .as_u64()
            .and_then(|position| usize::try_from(position).ok())
            .and_then(|position| ids.get(position))
            .filter(|id| id.is_string());
        if let Some(text) = text {
            *value = text.clone();
        }
    });
}

fn snapshot<'a>(object: &'a mut Object, key: Option<&str>) -> Option<&'a mut Object> {
    match key {
        Some(key) => object.get_mut(key)?.as_object_mut(),
        None => Some(object),
    }
}

pub(super) fn expand(value: &mut Value, target: TargetOf) {
    let Value::Object(object) = value else { return };
    let has_ids = object.get("ids").is_some_and(Value::is_array);
    let has_compact = object.get("compactShell") == Some(&Value::Bool(true));
    if !has_ids && !has_compact {
        return;
    }
    let target = target(object);
    if has_ids
        && let Some(Value::Array(ids)) = object.shift_remove("ids")
        && let Some(Target::Snapshot { key, .. }) = target
        && let Some(container) = snapshot(object, key)
    {
        resolve(container, &ids);
    }
    if !has_compact {
        return;
    }
    object.shift_remove("compactShell");
    match target {
        Some(Target::Snapshot { key, empty_arrays }) => {
            if let Some(container) = snapshot(object, key) {
                for name in empty_arrays {
                    if !container.contains_key(*name) {
                        container.insert((*name).to_owned(), Value::Array(Vec::new()));
                    }
                }
                rows(container, "projects", &mut expand_project);
                rows(container, "threads", &mut expand_thread);
                rows(container, "archivedThreads", &mut expand_thread);
            }
        }
        Some(Target::Thread(key)) => {
            if let Some(Value::Object(row)) = object.get_mut(key) {
                expand_thread(row);
            }
        }
        Some(Target::Project(key)) => {
            if let Some(Value::Object(row)) = object.get_mut(key) {
                expand_project(row);
            }
        }
        None => {}
    }
}

/// A thread row as a compact shell snapshot sends it, for a caller that keeps rows ready to send.
pub fn compact_shell_thread_row(row: &mut Object) {
    compact_thread(row);
}

/// A project row as a compact shell snapshot sends it.
pub fn compact_shell_project_row(row: &mut Object) {
    compact_project(row);
}

pub(super) fn compact(mut value: Value, target: TargetOf) -> Value {
    let Value::Object(object) = &mut value else {
        return value;
    };
    let compact = object.get("compactShell") == Some(&Value::Bool(true));
    let intern_ids = object.get("idTable") == Some(&Value::Bool(true));
    if !compact && !intern_ids {
        return value;
    }
    object.shift_remove("compactShell");
    object.shift_remove("idTable");
    let Some(target) = target(object) else {
        return value;
    };
    if compact {
        match target {
            Target::Snapshot { key, empty_arrays } => {
                if let Some(container) = snapshot(object, key) {
                    rows(container, "projects", &mut compact_project);
                    rows(container, "threads", &mut compact_thread);
                    rows(container, "archivedThreads", &mut compact_thread);
                    for name in empty_arrays {
                        if container
                            .get(*name)
                            .and_then(Value::as_array)
                            .is_some_and(Vec::is_empty)
                        {
                            container.shift_remove(*name);
                        }
                    }
                }
            }
            Target::Thread(key) => {
                if let Some(Value::Object(row)) = object.get_mut(key) {
                    compact_thread(row);
                }
            }
            Target::Project(key) => {
                if let Some(Value::Object(row)) = object.get_mut(key) {
                    compact_project(row);
                }
            }
        }
        object.insert("compactShell".to_owned(), Value::Bool(true));
    }
    if intern_ids
        && let Target::Snapshot { key, .. } = target
        && let Some(container) = snapshot(object, key)
    {
        let ids = intern(container);
        if !ids.is_empty() {
            object.insert("ids".to_owned(), ids.into());
        }
    }
    value
}

impl Default {
    fn json(self) -> &'static str {
        match self {
            Self::Null => "null",
            Self::EmptyArray => "[]",
            Self::Text("user") => "\"user\"",
            Self::Text("web") => "\"web\"",
            Self::Text("full-access") => "\"full-access\"",
            Self::Text("default") => "\"default\"",
            Self::Text("idle") => "\"idle\"",
            Self::Text(_) => "\"\"",
            Self::Flag(false) => "false",
            Self::Flag(true) => "true",
            Self::Zero => "0",
        }
    }
}

fn push_field(out: &mut String, first: &mut bool, key: &str, val: &str) {
    if !*first {
        out.push(',');
    }
    *first = false;
    out.push('"');
    out.push_str(key);
    out.push_str("\":");
    out.push_str(val);
}

fn resolve_id<'a>(slot: &'a str, ids: &[&'a str]) -> &'a str {
    let Some(pos) = crate::json::parse_canonical_u64(slot) else {
        return slot;
    };
    usize::try_from(pos)
        .ok()
        .and_then(|pos| ids.get(pos).copied())
        .filter(|entry| entry.starts_with('"'))
        .unwrap_or(slot)
}

fn is_json_string(raw: &str) -> bool {
    raw.starts_with('"') && raw.ends_with('"')
}

fn push_model_selection<'a>(
    out: &mut String,
    first: &mut bool,
    key: &str,
    raw: &'a str,
    ids: &[&'a str],
) -> Option<Option<&'a str>> {
    if !raw.starts_with('{') {
        push_field(out, first, key, raw);
        return Some(None);
    }
    if !*first {
        out.push(',');
    }
    *first = false;
    out.push('"');
    out.push_str(key);
    out.push_str("\":{");
    let mut inner_first = true;
    let mut instance_id = None;
    crate::json::for_each_field(raw, |k, v| {
        let resolved = if k == "instanceId" || k == "model" {
            let r = resolve_id(v, ids);
            if k == "instanceId" {
                instance_id = is_json_string(r).then_some(r);
            }
            r
        } else {
            v
        };
        push_field(out, &mut inner_first, k, resolved);
        Some(())
    })?;
    out.push('}');
    Some(instance_id)
}

fn thread_default_index(key: &str) -> Option<usize> {
    match key {
        "createdBy" => Some(0),
        "creationSource" => Some(1),
        "runtimeMode" => Some(2),
        "interactionMode" => Some(3),
        "branch" => Some(4),
        "worktreePath" => Some(5),
        "forkedFrom" => Some(6),
        "activeProviderThreadId" => Some(7),
        "latestRunId" => Some(8),
        "latestRunRequestedAt" => Some(9),
        "latestRunStartedAt" => Some(10),
        "latestRunCompletedAt" => Some(11),
        "latestRunStopRequested" => Some(12),
        "latestRunBackgroundWake" => Some(13),
        "latestRunQuiet" => Some(14),
        "activeRunId" => Some(15),
        "activityRunStartedAt" => Some(16),
        "activityRunStatus" => Some(17),
        "blockedOnThreadWait" => Some(18),
        "status" => Some(19),
        "lastError" => Some(20),
        "lastErrorClass" => Some(21),
        "lastErrorCode" => Some(22),
        "usageLimitResetAt" => Some(23),
        "pendingRuntimeRequest" => Some(24),
        "latestVisibleMessage" => Some(25),
        "latestUserMessageAt" => Some(26),
        "latestUserAuthoredMessageAt" => Some(27),
        "hasActionableProposedPlan" => Some(28),
        "pendingBackgroundTasks" => Some(29),
        "providerInstanceHistory" => Some(30),
        "goal" => Some(31),
        "itemCount" => Some(32),
        "archivedAt" => Some(33),
        "settledOverride" => Some(34),
        "settledAt" => Some(35),
        "unsettledAt" => Some(36),
        "snoozedUntil" => Some(37),
        "snoozedAt" => Some(38),
        "limitRecovery" => Some(39),
        "pinnedAt" => Some(40),
        "autoSettleDisabledAt" => Some(41),
        "pinOrderKey" => Some(42),
        "lastVisitedAt" => Some(43),
        "opens" => Some(44),
        "titleRegeneration" => Some(45),
        "lastTitleRegeneration" => Some(46),
        "deletedAt" => Some(47),
        _ => None,
    }
}

fn expand_thread_raw<'a>(
    out: &mut String,
    raw: &'a str,
    ids: &[&'a str],
    compact: bool,
) -> Option<()> {
    if !raw.starts_with('{') {
        out.push_str(raw);
        return Some(());
    }
    out.push('{');
    let mut first = true;
    let mut seen_defaults = 0_u64;
    let mut seen_provider_instance = false;
    let mut seen_visible_count = false;
    let mut seen_updated_at = false;
    let mut id_raw = None;
    let mut instance_from_model = None;
    let mut item_count_raw = None;
    let mut settled_at_raw = None;
    let mut created_at_raw = None;
    let mut lineage_raw = None;
    crate::json::for_each_field(raw, |key, val| {
        if compact && let Some(index) = thread_default_index(key) {
            let bit = 1_u64 << index;
            if seen_defaults & bit != 0 {
                return None;
            }
            seen_defaults |= bit;
        }
        match key {
            "id" => {
                let r = resolve_id(val, ids);
                id_raw = is_json_string(r).then_some(r);
                push_field(out, &mut first, key, r);
            }
            "projectId"
            | "branch"
            | "worktreePath"
            | "activeProviderThreadId"
            | "latestRunId"
            | "activeRunId" => {
                push_field(out, &mut first, key, resolve_id(val, ids));
            }
            "providerInstanceId" => {
                seen_provider_instance = true;
                push_field(out, &mut first, key, resolve_id(val, ids));
            }
            "modelSelection" => {
                instance_from_model = push_model_selection(out, &mut first, key, val, ids)?;
            }
            "providerInstanceHistory" if val.starts_with('[') => {
                if !first {
                    out.push(',');
                }
                first = false;
                out.push_str("\"providerInstanceHistory\":[");
                let mut inner_first = true;
                crate::json::for_each_element(val, |item| {
                    if !inner_first {
                        out.push(',');
                    }
                    inner_first = false;
                    out.push_str(resolve_id(item, ids));
                    Some(())
                })?;
                out.push(']');
            }
            "itemCount" => {
                item_count_raw = Some(val);
                push_field(out, &mut first, key, val);
            }
            "visibleItemCount" => {
                seen_visible_count = true;
                push_field(out, &mut first, key, val);
            }
            "settledAt" => {
                settled_at_raw = is_json_string(val).then_some(val);
                push_field(out, &mut first, key, val);
            }
            "createdAt" => {
                created_at_raw = is_json_string(val).then_some(val);
                push_field(out, &mut first, key, val);
            }
            "updatedAt" => {
                seen_updated_at = true;
                push_field(out, &mut first, key, val);
            }
            "lineage" if compact || val.starts_with('{') => {
                if lineage_raw.is_some() {
                    return None;
                }
                lineage_raw = Some(val);
            }
            _ => push_field(out, &mut first, key, val),
        }
        Some(())
    })?;
    if compact {
        for (index, (key, default)) in THREAD_DEFAULTS.iter().enumerate() {
            if seen_defaults & (1_u64 << index) == 0 {
                push_field(out, &mut first, key, default.json());
            }
        }
        if !seen_provider_instance && let Some(instance) = instance_from_model {
            push_field(out, &mut first, "providerInstanceId", instance);
        }
        if !seen_visible_count {
            let count = item_count_raw.unwrap_or("0");
            if crate::json::is_json_number(count) {
                push_field(out, &mut first, "visibleItemCount", count);
            }
        }
        if !seen_updated_at && let Some(updated_at) = settled_at_raw.or(created_at_raw) {
            push_field(out, &mut first, "updatedAt", updated_at);
        }
    }
    match lineage_raw {
        Some(raw_lineage) if raw_lineage.starts_with('{') => {
            if !first {
                out.push(',');
            }
            out.push_str("\"lineage\":{");
            let mut inner_first = true;
            let (mut saw_parent, mut saw_rel, mut saw_root) = (false, false, false);
            crate::json::for_each_field(raw_lineage, |k, v| {
                let resolved = match k {
                    "parentThreadId" => {
                        saw_parent = true;
                        resolve_id(v, ids)
                    }
                    "relationshipToParent" => {
                        saw_rel = true;
                        v
                    }
                    "rootThreadId" => {
                        saw_root = true;
                        resolve_id(v, ids)
                    }
                    _ => v,
                };
                push_field(out, &mut inner_first, k, resolved);
                Some(())
            })?;
            if compact {
                if !saw_parent {
                    push_field(out, &mut inner_first, "parentThreadId", "null");
                }
                if !saw_rel {
                    push_field(out, &mut inner_first, "relationshipToParent", "null");
                }
                if !saw_root && let Some(id) = id_raw {
                    push_field(out, &mut inner_first, "rootThreadId", id);
                }
            }
            out.push('}');
        }
        Some(other) => push_field(out, &mut first, "lineage", other),
        None if compact => {
            if let Some(id) = id_raw {
                if !first {
                    out.push(',');
                }
                out.push_str("\"lineage\":{\"parentThreadId\":null,\"relationshipToParent\":null,\"rootThreadId\":");
                out.push_str(id);
                out.push('}');
            }
        }
        None => {}
    }
    out.push('}');
    Some(())
}

fn expand_project_raw(out: &mut String, raw: &str, ids: &[&str], compact: bool) -> Option<()> {
    if !raw.starts_with('{') {
        out.push_str(raw);
        return Some(());
    }
    out.push('{');
    let mut first = true;
    let mut seen_default_model = false;
    let mut seen_scripts = false;
    let mut seen_updated_at = false;
    let mut created_at_raw = None;
    crate::json::for_each_field(raw, |key, val| {
        match key {
            "id" | "workspaceRoot" => push_field(out, &mut first, key, resolve_id(val, ids)),
            "defaultModelSelection" => {
                seen_default_model = true;
                push_model_selection(out, &mut first, key, val, ids)?;
            }
            "scripts" => {
                seen_scripts = true;
                push_field(out, &mut first, key, val);
            }
            "createdAt" => {
                created_at_raw = is_json_string(val).then_some(val);
                push_field(out, &mut first, key, val);
            }
            "updatedAt" => {
                seen_updated_at = true;
                push_field(out, &mut first, key, val);
            }
            _ => push_field(out, &mut first, key, val),
        }
        Some(())
    })?;
    if compact {
        if !seen_default_model {
            push_field(out, &mut first, "defaultModelSelection", "null");
        }
        if !seen_scripts {
            push_field(out, &mut first, "scripts", "[]");
        }
        if !seen_updated_at && let Some(created_at) = created_at_raw {
            push_field(out, &mut first, "updatedAt", created_at);
        }
    }
    out.push('}');
    Some(())
}

fn expand_snapshot_raw(
    out: &mut String,
    raw: &str,
    empty_arrays: &[&str],
    ids: &[&str],
    compact: bool,
) -> Option<()> {
    if !raw.starts_with('{') {
        out.push_str(raw);
        return Some(());
    }
    out.push('{');
    let mut first = true;
    let mut saw_projects = false;
    let mut saw_threads = false;
    let mut saw_archived = false;
    crate::json::for_each_field(raw, |key, val| {
        match key {
            "ids" => return Some(()),
            "compactShell" if compact => return Some(()),
            "projects" if val.starts_with('[') => {
                saw_projects = true;
                if !first {
                    out.push(',');
                }
                first = false;
                out.push_str("\"projects\":[");
                let mut inner_first = true;
                crate::json::for_each_element(val, |item| {
                    if !inner_first {
                        out.push(',');
                    }
                    inner_first = false;
                    expand_project_raw(out, item, ids, compact)
                })?;
                out.push(']');
            }
            "threads" | "archivedThreads" if val.starts_with('[') => {
                if key == "threads" {
                    saw_threads = true;
                } else {
                    saw_archived = true;
                }
                if !first {
                    out.push(',');
                }
                first = false;
                out.push('"');
                out.push_str(key);
                out.push_str("\":[");
                let mut inner_first = true;
                crate::json::for_each_element(val, |item| {
                    if !inner_first {
                        out.push(',');
                    }
                    inner_first = false;
                    expand_thread_raw(out, item, ids, compact)
                })?;
                out.push(']');
            }
            _ => push_field(out, &mut first, key, val),
        }
        Some(())
    })?;
    if compact {
        for name in empty_arrays {
            let seen = match *name {
                "projects" => saw_projects,
                "threads" => saw_threads,
                "archivedThreads" => saw_archived,
                _ => true,
            };
            if !seen {
                push_field(out, &mut first, name, "[]");
            }
        }
    }
    out.push('}');
    Some(())
}

pub(super) fn expand_raw(
    raw: &str,
    target_raw: fn(Option<&str>) -> Option<Target>,
) -> Option<String> {
    let mut ids = Vec::new();
    let mut has_ids = false;
    let mut has_compact = false;
    let mut kind_str = None;
    let mut saw_kind = false;
    crate::json::for_each_field(raw, |key, val| {
        match key {
            "ids" => {
                if !val.starts_with('[') {
                    return None;
                }
                has_ids = true;
                crate::json::for_each_element(val, |item| {
                    ids.push(item);
                    Some(())
                })?;
            }
            "compactShell" => {
                if val == "true" {
                    has_compact = true;
                } else if val != "false" {
                    return None;
                }
            }
            "kind" => {
                if saw_kind {
                    return None;
                }
                saw_kind = true;
                if val == "null" {
                    kind_str = None;
                } else {
                    kind_str = Some(
                        val.strip_prefix('"')?
                            .strip_suffix('"')
                            .filter(|s| !s.contains('\\'))?,
                    );
                }
            }
            _ => {}
        }
        Some(())
    })?;
    if !has_ids && !has_compact {
        return None;
    }
    let target = target_raw(kind_str)?;
    let mut out = String::with_capacity(raw.len() + raw.len() / 2 + 256);
    match target {
        Target::Snapshot {
            key: None,
            empty_arrays,
        } => {
            expand_snapshot_raw(&mut out, raw, empty_arrays, &ids, has_compact)?;
        }
        Target::Snapshot {
            key: Some(snapshot_key),
            empty_arrays,
        } => {
            out.push('{');
            let mut first = true;
            crate::json::for_each_field(raw, |key, val| {
                if key == "ids" || (key == "compactShell" && has_compact) {
                    return Some(());
                }
                if key == snapshot_key {
                    if !first {
                        out.push(',');
                    }
                    first = false;
                    out.push('"');
                    out.push_str(key);
                    out.push_str("\":");
                    expand_snapshot_raw(&mut out, val, empty_arrays, &ids, has_compact)?;
                } else {
                    push_field(&mut out, &mut first, key, val);
                }
                Some(())
            })?;
            out.push('}');
        }
        Target::Thread(thread_key) => {
            out.push('{');
            let mut first = true;
            crate::json::for_each_field(raw, |key, val| {
                if key == "ids" || (key == "compactShell" && has_compact) {
                    return Some(());
                }
                if key == thread_key {
                    if !first {
                        out.push(',');
                    }
                    first = false;
                    out.push('"');
                    out.push_str(key);
                    out.push_str("\":");
                    expand_thread_raw(&mut out, val, &ids, has_compact)?;
                } else {
                    push_field(&mut out, &mut first, key, val);
                }
                Some(())
            })?;
            out.push('}');
        }
        Target::Project(project_key) => {
            out.push('{');
            let mut first = true;
            crate::json::for_each_field(raw, |key, val| {
                if key == "ids" || (key == "compactShell" && has_compact) {
                    return Some(());
                }
                if key == project_key {
                    if !first {
                        out.push(',');
                    }
                    first = false;
                    out.push('"');
                    out.push_str(key);
                    out.push_str("\":");
                    expand_project_raw(&mut out, val, &ids, has_compact)?;
                } else {
                    push_field(&mut out, &mut first, key, val);
                }
                Some(())
            })?;
            out.push('}');
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_default_indices_match_table() {
        assert!(THREAD_DEFAULTS.len() <= 56);
        for (index, (key, _)) in THREAD_DEFAULTS.iter().enumerate() {
            assert_eq!(thread_default_index(key), Some(index), "{key}");
        }
    }
}
