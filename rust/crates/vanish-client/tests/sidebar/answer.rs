//! What our logic makes of a case, in the shape the original's answers are printed in.

use serde_json::{Value, json};
use vanish_client::contracts::DateTimeUtc;
use vanish_client::sidebar::drop::{self, Drag};
use vanish_client::sidebar::search::{self, Messages};
use vanish_client::sidebar::snooze::{self, Clock, Custom, Unit, Zone};
use vanish_client::sidebar::{
    Commands, Dot, List, ListOptions, Look, Plan, PullRequestState, Row, RowBody, RowStatus,
    Section, ThreadRow, after_parking, build, menu, projects,
};
use vanish_client::{ChatKey, ServerKey, ThreadCommand};

use crate::case::{Case, chat, items, read, text};

pub fn all(case: &Case) -> Vec<(&'static str, Value)> {
    let list = build(&case.servers, &case.options);
    vec![
        ("list", list_of(&list)),
        ("projects", projects_of(case)),
        ("after", after(case, &list)),
        ("menus", menus(case)),
        ("drags", drags(case, &list)),
        ("searches", searches(case)),
        ("snooze", snoozes(case)),
    ]
}

/// `changes_at` has to name the first moment at which time alone changes the rows. Says what
/// changed before it.
pub fn changed_early(case: &Case) -> Option<String> {
    const MONTH: i64 = 30 * 24 * 3_600_000;
    let list = build(&case.servers, &case.options);
    let last = list.changes_at.map_or(case.now + MONTH, |at| at - 1);
    if last < case.now {
        return Some(format!("{last} is before now"));
    }
    let later = ListOptions {
        now: last,
        ..case.options.clone()
    };
    let later = build(&case.servers, &later);
    let changed = || {
        let rows = list.rows.iter().zip(&later.rows);
        let row = rows.into_iter().find(|(row, later)| row != later);
        format!("before {:?}: {row:?}", list.changes_at)
    };
    (later.rows != list.rows).then(changed)
}

fn key(chat: &ChatKey) -> String {
    format!("{}:{}", chat.server, chat.thread)
}

fn section(section: Section) -> &'static str {
    match section {
        Section::Pinned => "pinned",
        Section::Active => "active",
        Section::Working => "working",
        Section::Snoozed => "snoozed",
        Section::Settled => "settled",
    }
}

fn status(status: RowStatus) -> &'static str {
    match status {
        RowStatus::None => "none",
        RowStatus::Connecting => "connecting",
        RowStatus::Reconnecting => "reconnecting",
        RowStatus::Offline => "offline",
        RowStatus::Pending => "pending",
        RowStatus::Preparing => "preparing",
        RowStatus::Working => "working",
        RowStatus::Goal => "goal",
        RowStatus::Waiting => "waiting",
        RowStatus::Approval => "approval",
        RowStatus::Input => "input",
        RowStatus::Action => "action",
        RowStatus::Limited => "limited",
        RowStatus::Failed => "failed",
        RowStatus::Woke => "woke",
        RowStatus::Done => "done",
    }
}

fn list_of(list: &List) -> Value {
    json!({
        "rows": list.rows.iter().map(row).collect::<Vec<_>>(),
        "isEmpty": list.empty.is_some(),
    })
}

fn row(row: &Row) -> Value {
    let mut value = match &row.body {
        RowBody::Draft(draft) => json!({ "kind": "draft", "open": draft.open }),
        RowBody::Divider => json!({ "kind": "divider" }),
        RowBody::Thread(row) => thread(row),
        RowBody::Group(group) => json!({
            "kind": "group",
            "section": section(group.section),
            "name": group.name,
            "icon": group.icon,
            "members": group.members.iter().map(key).collect::<Vec<_>>(),
            "partial": group.partial,
            "collapsed": group.collapsed,
            "active": group.active,
            "status": status(group.status),
            "pullRequests": group.pull_requests,
            "wakesAt": group.wakes_at,
        }),
        RowBody::Folder(folder) => json!({
            "kind": "folder",
            "title": *folder.title,
            "pinned": folder.pinned,
            "collapsed": folder.collapsed,
            "hidden": folder.hidden,
            "dot": folder.dot.map(|dot| match dot {
                Dot::Attention => "attention",
                Dot::Failed => "failed",
                Dot::Working => "working",
                Dot::Unread => "unread",
            }),
        }),
        RowBody::Shelf(shelf) => json!({
            "kind": "shelf",
            "count": shelf.count,
            "open": shelf.open,
            "first": shelf.first,
        }),
        RowBody::More(more) => json!({ "kind": "more", "count": more.count, "less": more.less }),
    };
    value["key"] = json!(*row.key);
    value["jump"] = json!(row.jump);
    value
}

fn thread(row: &ThreadRow) -> Value {
    let pull_requests = &row.pull_requests;
    json!({
        "kind": "thread",
        "look": match row.look {
            Look::Card => "card",
            Look::Slim => "slim",
            Look::Folder => "folder",
            Look::FolderTwoLines => "folder-two-lines",
            Look::Member => "member",
        },
        "section": section(row.section),
        "title": row.title,
        "retitling": row.retitling,
        "project": row.project.as_deref(),
        "projectTitle": row.project_title.as_deref(),
        "serverLabel": row.server_label.as_deref(),
        "thisMachine": row.this_machine,
        "branch": row.branch,
        "inWorktree": row.in_worktree,
        "accounts": row.accounts.iter().map(|account| &**account).collect::<Vec<_>>(),
        "status": status(row.status),
        "since": row.status_since,
        "recedes": row.recedes,
        "unread": row.unread,
        "time": row.time,
        "wakesAt": row.wakes_at,
        "pinned": row.pinned,
        "pullRequests": pull_requests.shown.as_ref().map(|shown| json!({
            "number": shown.number,
            "url": shown.url,
            "count": pull_requests.count,
            "state": match pull_requests.state {
                PullRequestState::Open => "open",
                PullRequestState::Draft => "draft",
                PullRequestState::Merged => "merged",
                PullRequestState::Closed => "closed",
            },
            "stacked": pull_requests.stacked,
        })),
        "subagents": row.subagents,
        "open": row.open,
        "canSnooze": row.can_snooze,
        "group": row.group.as_deref(),
        "lastInGroup": row.last_in_group,
    })
}

fn projects_of(case: &Case) -> Value {
    let entries = projects(
        &case.servers,
        &case.options.grouping,
        case.project_order,
        &case.manual,
    );
    entries
        .iter()
        .map(|entry| {
            json!({
                "key": *entry.key,
                "title": *entry.title,
                "pinned": entry.pinned,
                "archived": entry.archived,
                "scratch": entry.scratch,
                "members": entry.members.iter().map(|member| json!({
                    "server": member.server.as_str(),
                    "project": *member.project,
                    "title": member.title,
                    "path": member.path,
                    "overrideKey": *member.override_key,
                    "archived": member.archived,
                })).collect::<Vec<_>>(),
            })
        })
        .collect()
}

/// Repeats each question of a part with our answer beside it.
fn each(part: &Value, answer: impl Fn(&Value) -> Value) -> Value {
    let questions = items(part).iter().map(|entry| &entry[0]);
    questions
        .map(|question| json!([question, answer(question)]))
        .collect()
}

fn chats(keys: &Value) -> Vec<ChatKey> {
    items(keys).iter().map(|key| chat(text(key))).collect()
}

fn after(case: &Case, list: &List) -> Value {
    each(&case.line["after"], |parked| {
        let mut parked = chats(parked);
        let open = case.options.open.clone().unwrap();
        parked.push(open.clone());
        json!(after_parking(list, &parked, &open).as_ref().map(key))
    })
}

fn menus(case: &Case) -> Value {
    each(&case.line["menus"], |chosen| {
        let menu = menu(&case.servers, &chats(chosen), case.now).unwrap();
        json!({
            "pinned": menu.pinned,
            "settled": menu.settled,
            "snoozed": menu.snoozed,
            "canSnooze": menu.can_snooze,
            "running": menu.running,
            "canMarkUnread": menu.can_mark_unread,
            "retitling": menu.retitling,
            "grouped": menu.grouped,
            "groups": menu.groups.map(|groups| groups
                .iter()
                .map(|group| json!({ "id": group.id, "name": group.name, "icon": group.icon }))
                .collect::<Vec<_>>()),
            "canMove": menu.single.map(|single| single.can_move),
        })
    })
}

fn sent(commands: &Commands) -> Value {
    commands
        .iter()
        .map(|(chat, command)| {
            let (name, value) = match command {
                ThreadCommand::Settle => ("settle", Value::Null),
                ThreadCommand::Unsettle {
                    restore_unsettled_at: at,
                } => (
                    "unsettle",
                    json!(at.flatten().map(DateTimeUtc::epoch_millis)),
                ),
                ThreadCommand::Unpin => ("unpin", Value::Null),
                ThreadCommand::Unsnooze => ("wake", Value::Null),
                ThreadCommand::Snooze { until } => ("snooze", json!(until.epoch_millis())),
                ThreadCommand::Visit { visited_at, .. } => {
                    ("visit", json!(visited_at.epoch_millis()))
                }
                ThreadCommand::Pin { order_key } => ("pin", json!(order_key)),
                ThreadCommand::ReorderPinned { order_key } => ("reorder-pinned", json!(order_key)),
                ThreadCommand::ReorderActive { order_key } => ("reorder-active", json!(order_key)),
                ThreadCommand::SetGroup(group) => ("group", json!(group)),
                other => panic!("a drop sends no {other:?}"),
            };
            json!([key(chat), name, value])
        })
        .collect()
}

fn drags(case: &Case, list: &List) -> Value {
    let drags = items(&case.line["drags"]).iter();
    drags
        .map(|drag| {
            let seen = Drag {
                dragged: text(&drag["dragged"]),
                over: text(&drag["over"]),
                lower: drag["lower"].as_bool().unwrap(),
            };
            let target = drop::target(&case.servers, &case.options, list, seen);
            let plan = drop::commands(&case.servers, &case.options, list, seen);
            assert!(target.is_some() || plan == Plan::default());
            json!({
                "dragged": seen.dragged,
                "over": seen.over,
                "lower": seen.lower,
                "drop": target.map(|target| json!({
                    "section": section(target.section),
                    "group": target.group.as_deref(),
                    "commands": sent(&plan.commands),
                    "undo": sent(&plan.undo),
                })),
            })
        })
        .collect()
}

fn searches(case: &Case) -> Value {
    let (servers, options) = (&case.servers, &case.options);
    let entries = projects(servers, &options.grouping, case.project_order, &case.manual);
    let searches = items(&case.line["searches"]).iter();
    searches
        .map(|search| {
            let messages = &search["messages"];
            let found: Vec<_> = items(&messages["found"])
                .iter()
                .map(|found| (ServerKey::new(text(&found[0])), read(&found[1])))
                .collect();
            let asked = Messages {
                query: text(&messages["query"]),
                found: &found,
            };
            let typed = text(&search["typed"]);
            let hits = search::search(servers, options, typed, asked);
            let hits: Vec<Value> = hits
                .iter()
                .map(|hit| {
                    json!({
                        "key": key(&hit.chat),
                        "settled": hit.settled,
                        "forMessages": hit.excerpt.is_some(),
                    })
                })
                .collect();
            json!({
                "typed": typed,
                "messages": messages,
                "hits": hits,
                "projects": search::projects(servers, &entries, typed),
            })
        })
        .collect()
}

fn snoozes(case: &Case) -> Value {
    let asked = &case.line["snooze"];
    let zone = Zone {
        utc_offset: case.offset,
        clock: if asked["is24Hours"] == json!(true) {
            Clock::TwentyFourHours
        } else {
            Clock::TwelveHours
        },
    };
    let settings: Vec<_> = items(&asked["settings"]).iter().map(read).collect();
    let presets: Vec<Value> = snooze::presets(case.now, zone, &settings)
        .iter()
        .map(|preset| {
            json!({
                "id": preset.id,
                "label": preset.label,
                "when": preset.when,
                "until": preset.until,
            })
        })
        .collect();
    json!({
        "settings": asked["settings"],
        "is24Hours": asked["is24Hours"],
        "presets": presets,
        "labels": each(&asked["labels"], |until| {
            json!(snooze::wake_label(until.as_i64().unwrap(), case.now))
        }),
        "customs": each(&asked["customs"], |typed| {
            let custom = match text(&typed["mode"]) {
                "date" => Custom::At {
                    date: text(&typed["date"]),
                    time: text(&typed["time"]),
                },
                _ => Custom::For {
                    amount: text(&typed["amount"]),
                    unit: match text(&typed["unit"]) {
                        "minutes" => Unit::Minutes,
                        "hours" => Unit::Hours,
                        _ => Unit::Days,
                    },
                },
            };
            json!(snooze::custom(&custom, case.now, case.offset))
        }),
    })
}
