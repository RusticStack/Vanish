//! The opt-in compact forms of shell snapshots and thread pages.
//!
//! A sender asks for them by setting `compactShell` or `idTable` on the value it
//! encodes; a receiver expands them before decoding. Changing a rule here needs a
//! new opt-in flag.

mod id_table;
pub(crate) mod shell;

use serde_json::{Map, Value};

use shell::Target;

/// How one type is rewritten between its plain and its wire form.
pub(crate) struct Wire {
    pub expand: fn(&mut Value),
    pub compact: fn(Value) -> Value,
}

fn kind(value: &Map<String, Value>) -> Option<&str> {
    value.get("kind").and_then(Value::as_str)
}

macro_rules! shell {
    ($name:ident, $target:expr) => {
        pub(crate) const $name: Wire = Wire {
            expand: |value| shell::expand(value, $target),
            compact: |value| shell::compact(value, $target),
        };
    };
}

macro_rules! id_table {
    ($name:ident, $container:expr) => {
        pub(crate) const $name: Wire = Wire {
            expand: |value| id_table::expand(value, $container),
            compact: |value| id_table::compact(value, $container),
        };
    };
}

shell!(SHELL_HTTP_SNAPSHOT, |_| Some(Target::Snapshot {
    key: None,
    empty_arrays: &["projects", "threads", "archivedThreads"],
}));

shell!(SHELL_STREAM_ITEM, |item| match kind(item)? {
    "snapshot" => Some(Target::Snapshot {
        key: Some("snapshot"),
        empty_arrays: &["projects", "threads", "archivedThreads"],
    }),
    "thread.updated" => Some(Target::Thread("thread")),
    "project.updated" => Some(Target::Project("project")),
    _ => None,
});

shell!(ARCHIVED_SHELL_SNAPSHOT, |_| Some(Target::Snapshot {
    key: None,
    empty_arrays: &["projects", "threads"],
}));

shell!(THREAD_FAMILY, |_| Some(Target::Snapshot {
    key: None,
    empty_arrays: &["threads"],
}));

shell!(OLDER_SETTLED_THREADS_PAGE, |_| Some(Target::Snapshot {
    key: None,
    empty_arrays: &["threads", "counts"],
}));

pub(crate) use crate::sparse::UPDATE_RESULT as SERVER_SETTINGS_UPDATE_RESULT;

id_table!(THREAD_BOUNDED_SNAPSHOT, |_| id_table::Container::Field(
    "projection"
));

id_table!(THREAD_HISTORY_PAGE, |_| id_table::Container::Whole);

id_table!(
    THREAD_STREAM_ITEM,
    |item| if kind(item) == Some("snapshot") {
        id_table::Container::Field("projection")
    } else {
        id_table::Container::Absent
    }
);
