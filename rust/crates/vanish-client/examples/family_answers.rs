//! Temporary: answers the comparison of the family with the original. Not to be committed.
#![allow(
    clippy::all,
    clippy::pedantic,
    clippy::unwrap_used,
    clippy::panic,
    reason = "temporary"
)]

use std::collections::HashMap;
use std::io::BufRead;
use std::sync::Arc;

use serde_json::{Value, json};
use vanish_client::chat::ChatData;
use vanish_client::panel::family::{self, Kind, Row, Stop, Toggled, Unlisted};
use vanish_client::{
    ChatList, ConnectionStatus, Id, ServerKey, ServerSnapshot, SyncStatus, ThreadShell,
};

fn stop(stop: &Stop) -> Value {
    match stop {
        Stop::Chat { thread } => json!({ "chat": &**thread }),
        Stop::Agent {
            thread,
            agent,
            run,
            child,
        } => json!({ "agent": {
            "thread": &**thread, "agent": &**agent, "run": run.as_deref(), "child": child.as_deref()
        } }),
        Stop::Workflow { thread, agent } => {
            json!({ "workflow": { "thread": &**thread, "agent": &**agent } })
        }
    }
}

fn row(row: &Row) -> Value {
    let kind = match row.kind {
        Kind::Chat(relation) => format!("Chat:{relation:?}"),
        Kind::Workflow { open } => format!("Workflow:{open}"),
        Kind::Phase {
            open,
            settled,
            members,
        } => format!("Phase:{open}:{settled}:{members}"),
        Kind::Member => "Member".to_owned(),
    };
    json!({
        "key": row.key, "depth": row.depth, "kind": kind, "thread": row.thread.as_deref(),
        "title": row.title, "account": row.account, "driver": row.driver, "status": row.status,
        "tone": format!("{:?}", row.tone), "attention": row.attention,
        "timing": row.timing.map(|timing| json!([timing.started, timing.ended])),
        "cached": row.cached, "updated": row.updated, "children": row.children,
        "detail": row.detail, "branch": row.branch,
        "card": { "model": row.card.model, "effort": row.card.effort, "places": row.card.places },
        "stop": row.stop.as_ref().map(stop),
    })
}

fn rows(all: &[Row]) -> Value {
    all.iter().map(row).collect()
}

fn read<T: serde::de::DeserializeOwned>(value: &Value) -> T {
    serde_json::from_value(value.clone()).unwrap_or_else(|error| panic!("{error}: {value}"))
}

fn main() {
    let mut args = std::env::args().skip(1);
    let config: Value =
        serde_json::from_str(&std::fs::read_to_string(args.next().unwrap()).unwrap()).unwrap();
    let config = Arc::new(read(&config));
    let cases = std::fs::File::open(args.next().unwrap()).unwrap();
    let mut spent = std::time::Duration::ZERO;
    for line in std::io::BufReader::new(cases).lines() {
        let case: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let each = |name: &str| case[name].as_array().unwrap().clone();
        let server = ServerSnapshot {
            key: ServerKey::new("home"),
            label: "Home".to_owned(),
            this_machine: true,
            url: String::new(),
            connection: ConnectionStatus::default(),
            config: Some(Arc::clone(&config)),
            chats: ChatList {
                status: SyncStatus::Live,
                threads: Arc::new(
                    (each("threads").iter())
                        .map(|chat| (Id::from(chat["id"].as_str().unwrap()), Arc::new(read(chat))))
                        .collect(),
                ),
                projects: Arc::new(
                    (each("projects").iter())
                        .map(|chat| (Id::from(chat["id"].as_str().unwrap()), Arc::new(read(chat))))
                        .collect(),
                ),
                ..ChatList::default()
            },
            clock_ahead: 0,
            notifications_error: None,
        };
        let open = |name: &str| {
            let value = &case[name];
            (!value.is_null()).then(|| ChatData::from_projection(read(value)))
        };
        let (chat, parent) = (open("projection"), open("parent"));
        let unlisted = Unlisted {
            family: case["family"].as_array().map(|family| {
                family
                    .iter()
                    .map(|chat| {
                        (
                            Id::from(chat["id"].as_str().unwrap()),
                            read::<ThreadShell>(chat),
                        )
                    })
                    .collect()
            }),
            titles: (case["titles"].as_object().unwrap().iter())
                .map(|(id, title)| (Id::from(id.as_str()), title.as_str().map(str::to_owned)))
                .collect(),
        };
        let toggled: Toggled = read::<HashMap<String, bool>>(&case["toggled"]);
        let start = std::time::Instant::now();
        let (related, missing) = family::related(&server, "me", chat.as_ref(), &unlisted, &toggled);
        let (agents, _) = family::agents(&server, "me", chat.as_ref(), &unlisted, &toggled);
        spent += start.elapsed();
        let mut titles: Vec<&str> = missing.titles.iter().map(|id| &**id).collect();
        titles.sort_unstable();
        let subjects: serde_json::Map<String, Value> = (["me"].into_iter())
            .chain(
                server
                    .chats
                    .threads
                    .keys()
                    .map(|id| &**id)
                    .filter(|id| *id != "me"),
            )
            .map(|id| {
                let above = server.chats.threads.get(id).and_then(|chat| {
                    chat.lineage
                        .parent_thread_id
                        .as_ref()
                        .map(|id| id.as_str() == "me")
                });
                let subject = if id == "me" {
                    family::subject(&server, id, chat.as_ref(), parent.as_ref())
                } else {
                    let above = chat.as_ref().filter(|_| above == Some(true));
                    family::subject(&server, id, None, above)
                };
                let subject = subject.map(|subject| {
                    json!({
                        "row": row(&subject.row), "read_only": subject.read_only,
                        "parent": &*subject.parent, "parent_title": subject.parent_title,
                        "used": subject.used,
                    })
                });
                (id.to_owned(), subject.unwrap_or(Value::Null))
            })
            .collect();
        let answer = json!({
            "seed": case["seed"],
            "related": {
                "chats": rows(&related.chats), "active": rows(&related.active),
                "previous": rows(&related.previous), "side_chats": rows(&related.side_chats),
                "running": related.running, "running_side_chats": related.running_side_chats,
                "merge": related.merge.map(|merge| json!({
                    "target": &*merge.target, "title": merge.title, "run": merge.run.as_deref()
                })),
                "can_disconnect": related.can_disconnect, "has_agents": related.has_agents,
                "missing_titles": titles, "missing_family": missing.family,
            },
            "agents": { "rows": rows(&agents.rows), "summary": agents.summary, "total": agents.total },
            "subjects": subjects,
        });
        println!("{answer}");
    }
    eprintln!("related and agents took {spent:?} in total");
}
