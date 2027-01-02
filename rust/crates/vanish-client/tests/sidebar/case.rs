//! Reads what a case puts in: the servers and what the user chose.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde_json::Value;
use vanish_client::sidebar::{
    Draft, DraftPlace, Folders, GroupingMode, ListOptions, ProjectGrouping, ProjectOrder,
};
use vanish_client::{
    ChatKey, ChatList, ConnectionStatus, Id, Phase, ServerKey, ServerSnapshot, SyncStatus,
};

pub struct Case<'a> {
    pub seed: u64,
    pub now: i64,
    /// Minutes to add to UTC.
    pub offset: i32,
    pub servers: Vec<ServerSnapshot>,
    pub options: ListOptions,
    pub project_order: ProjectOrder,
    pub manual: Vec<Id>,
    /// The whole line, for the questions asked beside the list.
    pub line: &'a Value,
}

pub fn read<T: DeserializeOwned>(value: &Value) -> T {
    serde_json::from_value(value.clone()).unwrap_or_else(|error| panic!("{error}: {value}"))
}

pub fn text(value: &Value) -> &str {
    value.as_str().unwrap()
}

fn id(value: &Value) -> Id {
    text(value).into()
}

pub fn items(value: &Value) -> &[Value] {
    value.as_array().unwrap()
}

fn all<T, C: FromIterator<T>>(value: &Value, item: impl Fn(&Value) -> T) -> C {
    items(value).iter().map(item).collect()
}

fn is(value: &Value) -> bool {
    value.as_bool().unwrap()
}

fn order(value: &Value) -> ProjectOrder {
    match text(value) {
        "updated" => ProjectOrder::Updated,
        "created" => ProjectOrder::Created,
        _ => ProjectOrder::Manual,
    }
}

fn grouping_mode(value: &Value) -> GroupingMode {
    match text(value) {
        "repository" => GroupingMode::Repository,
        "repository_path" => GroupingMode::RepositoryPath,
        _ => GroupingMode::Separate,
    }
}

fn phase(value: &Value) -> Phase {
    match text(value) {
        "available" => Phase::Available,
        "offline" => Phase::Offline,
        "connecting" => Phase::Connecting,
        "reconnecting" => Phase::Reconnecting,
        "connected" => Phase::Connected,
        "error" => Phase::Error,
        _ => Phase::Unsupported,
    }
}

/// A chat by the key of its row.
pub fn chat(row: &str) -> ChatKey {
    let (server, thread) = row.split_once(':').unwrap();
    ChatKey {
        server: ServerKey::new(server),
        thread: thread.into(),
    }
}

fn server(value: &Value, config: &Value) -> ServerSnapshot {
    let mut config = config.clone();
    config["environment"]["environmentId"] = value["key"].clone();
    config["scratchWorkspaceRoot"] = value["scratchWorkspaceRoot"].clone();
    config["settings"]["threadGroupsEnabled"] = value["threadGroupsEnabled"].clone();
    if value["scratchWorkspaceRoot"].is_null() {
        config
            .as_object_mut()
            .unwrap()
            .remove("scratchWorkspaceRoot");
    }
    ServerSnapshot {
        key: ServerKey::new(text(&value["key"])),
        url: String::new(),
        label: text(&value["label"]).to_owned(),
        this_machine: is(&value["thisMachine"]),
        connection: ConnectionStatus {
            phase: phase(&value["phase"]),
            ..ConnectionStatus::default()
        },
        config: Some(Arc::new(read(&config))),
        chats: ChatList {
            status: if is(&value["isLive"]) {
                SyncStatus::Live
            } else {
                SyncStatus::Cached
            },
            threads: Arc::new(all(&value["threads"], |thread| {
                (id(&thread["id"]), Arc::new(read(thread)))
            })),
            projects: Arc::new(all(&value["projects"], |project| {
                (id(&project["id"]), Arc::new(read(project)))
            })),
            ..ChatList::default()
        },
        clock_ahead: 0,
        notifications_error: None,
        ports: Vec::new(),
    }
}

fn options(value: &Value) -> ListOptions {
    let number = |value: &Value| value.as_i64().unwrap();
    let folders = &value["folders"];
    let open = &value["open"];
    ListOptions {
        phone: false,
        compact: false,
        filter: None,
        now: number(&value["now"]),
        open: (!open.is_null()).then(|| ChatKey {
            server: ServerKey::new(text(&open["server"])),
            thread: id(&open["thread"]),
        }),
        scope: all::<_, BTreeSet<Id>>(&value["scope"], id),
        hidden_servers: all(&value["hiddenServers"], |key| ServerKey::new(text(key))),
        working_open: is(&value["workingOpen"]),
        snoozed_open: is(&value["snoozedOpen"]),
        settled_open: is(&value["settledOpen"]),
        settled_shown: usize::try_from(number(&value["settledShown"])).unwrap(),
        toggled_groups: all::<_, HashSet<Id>>(&value["toggledGroups"], id),
        folders: (!folders.is_null()).then(|| Folders {
            order: order(&folders["order"]),
            manual: all(&folders["manual"], id),
            collapsed: all(&folders["collapsed"], id),
            opened: HashSet::new(),
            // Those are places in a workspace here.
            shown_all: HashSet::new(),
            workspaces: Vec::new(),
        }),
        working_shelf: is(&value["workingShelf"]),
        grouping: ProjectGrouping {
            mode: grouping_mode(&value["grouping"]["mode"]),
            overrides: (value["grouping"]["overrides"].as_object().unwrap().iter())
                .map(|(key, mode)| (key.as_str().into(), grouping_mode(mode)))
                .collect::<BTreeMap<Id, _>>(),
        },
        drafts: all(&value["drafts"], |draft| Draft {
            key: id(&draft["key"]),
            server: ServerKey::new(text(&draft["server"])),
            project: draft["project"].as_str().map(Into::into),
            place: DraftPlace::Project,
            preview: text(&draft["preview"]).to_owned(),
            created_at: number(&draft["createdAt"]),
        }),
        open_draft: value["openDraft"].as_str().map(Into::into),
    }
}

impl<'a> Case<'a> {
    pub fn read(line: &'a Value) -> Self {
        let config = include_str!("../fixtures/server-config.json");
        let config: Value = serde_json::from_str(config).unwrap();
        Self {
            seed: line["seed"].as_u64().unwrap(),
            now: line["now"].as_i64().unwrap(),
            offset: read(&line["offset"]),
            servers: all(&line["servers"], |value| server(value, &config)),
            options: options(&line["options"]),
            project_order: order(&line["options"]["projectOrder"]),
            manual: all(&line["options"]["manual"], id),
            line,
        }
    }
}
