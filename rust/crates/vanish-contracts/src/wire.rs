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
    pub expand_raw: Option<fn(&str) -> Option<String>>,
    pub compact: fn(Value) -> Value,
}

/// Whether a value requests compacting or an id table when serialized.
pub(crate) trait UsesWire {
    fn uses_wire(&self) -> bool;
}

impl UsesWire for crate::OrchestrationV2ShellStreamItem {
    fn uses_wire(&self) -> bool {
        matches!(
            self,
            Self::Snapshot(snapshot)
                if snapshot.compact_shell.is_some() || snapshot.id_table.is_some()
        )
    }
}

impl UsesWire for crate::OrchestrationV2ArchivedShellSnapshot {
    fn uses_wire(&self) -> bool {
        self.compact_shell.is_some() || self.id_table.is_some()
    }
}

impl UsesWire for crate::OrchestrationV2ThreadFamily {
    fn uses_wire(&self) -> bool {
        self.compact_shell.is_some() || self.id_table.is_some()
    }
}

impl UsesWire for crate::OrchestrationV2ThreadHistoryPage {
    fn uses_wire(&self) -> bool {
        self.id_table.is_some()
    }
}

impl UsesWire for crate::OrchestrationV2ThreadStreamItem {
    fn uses_wire(&self) -> bool {
        matches!(
            self,
            Self::Snapshot(snapshot) if snapshot.id_table.is_some()
        )
    }
}

fn kind(value: &Map<String, Value>) -> Option<&str> {
    value.get("kind").and_then(Value::as_str)
}

macro_rules! shell {
    ($name:ident, $target:expr, $target_raw:expr) => {
        pub(crate) const $name: Wire = Wire {
            expand: |value| shell::expand(value, $target),
            expand_raw: Some(|raw| shell::expand_raw(raw, $target_raw)),
            compact: |value| shell::compact(value, $target),
        };
    };
}

macro_rules! id_table {
    ($name:ident, $container:expr, $container_raw:expr) => {
        pub(crate) const $name: Wire = Wire {
            expand: |value| id_table::expand(value, $container),
            expand_raw: Some(|raw| id_table::expand_raw(raw, $container_raw)),
            compact: |value| id_table::compact(value, $container),
        };
    };
}

shell!(
    SHELL_STREAM_ITEM,
    |item| shell_target_of(kind(item)),
    shell_target_of
);

shell!(
    ARCHIVED_SHELL_SNAPSHOT,
    |_| Some(Target::Snapshot {
        key: None,
        empty_arrays: &["projects", "threads"],
    }),
    |_| Some(Target::Snapshot {
        key: None,
        empty_arrays: &["projects", "threads"],
    })
);

shell!(
    THREAD_FAMILY,
    |_| Some(Target::Snapshot {
        key: None,
        empty_arrays: &["threads"],
    }),
    |_| Some(Target::Snapshot {
        key: None,
        empty_arrays: &["threads"],
    })
);

id_table!(THREAD_HISTORY_PAGE, |_| id_table::Container::Whole, |_| {
    id_table::Container::Whole
});

id_table!(
    THREAD_STREAM_ITEM,
    |item| if kind(item) == Some("snapshot") {
        id_table::Container::Field("projection")
    } else {
        id_table::Container::Absent
    },
    |item_kind| if item_kind == Some("snapshot") {
        id_table::Container::Field("projection")
    } else {
        id_table::Container::Absent
    }
);

fn shell_target_of(kind: Option<&str>) -> Option<Target> {
    match kind? {
        "snapshot" => Some(Target::Snapshot {
            key: Some("snapshot"),
            empty_arrays: &["projects", "threads", "archivedThreads"],
        }),
        "thread.updated" => Some(Target::Thread("thread")),
        "project.updated" => Some(Target::Project("project")),
        _ => None,
    }
}
