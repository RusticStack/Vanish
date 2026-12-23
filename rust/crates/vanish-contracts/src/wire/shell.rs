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
    let mut project_id = |count: &mut Object| {
        if let Some(value) = count.get_mut("projectId") {
            visit(value);
        }
    };
    if let Some(Value::Object(older)) = container.get_mut("olderSettled") {
        rows(older, "counts", &mut project_id);
    }
    rows(container, "counts", &mut project_id);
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
