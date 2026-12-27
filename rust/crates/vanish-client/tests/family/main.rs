//! What the thread panel and the tab Subagents show of a chat's family.
#![allow(clippy::unwrap_used, reason = "a failed step fails the test")]

mod sample;

use std::collections::HashMap;

use sample::{Home, Merge, agent, fork, minutes, open, side_chat, subagent, workflow};
use serde_json::json;
use vanish_client::chat::ChatData;
use vanish_client::panel::family::{
    self, Agents, Kind, MergeBack, PREVIOUS, Related, Relation, Row, Stop, Timing, Toggled,
    Unlisted,
};
use vanish_client::{Changes, ChatChanges, ServerChanges, ServerSnapshot};

fn related(server: &ServerSnapshot, chat: &ChatData) -> Related {
    let (related, _) = family::related(
        server,
        "me",
        Some(chat),
        &Unlisted::default(),
        &Toggled::new(),
    );
    related
}

fn agents(server: &ServerSnapshot, chat: &ChatData) -> Agents {
    let unlisted = Unlisted {
        family: Some(HashMap::new()),
        ..Unlisted::default()
    };
    family::agents(server, "me", Some(chat), &unlisted, &Toggled::new()).0
}

fn titles(rows: &[Row]) -> Vec<&str> {
    rows.iter().map(|row| row.title.as_str()).collect()
}

fn words(rows: &[Row]) -> Vec<(&str, &str)> {
    rows.iter()
        .map(|row| (row.title.as_str(), row.status))
        .collect()
}

#[test]
fn each_chat_of_the_family_has_its_section_and_place() {
    let server = Home::new()
        .chat("origin", json!({}))
        .chat("me", fork("origin"))
        .chat(
            "old fork",
            fork("me").merge(json!({ "createdAt": minutes(-90) })),
        )
        .chat(
            "new fork",
            fork("me").merge(json!({ "createdAt": minutes(-10) })),
        )
        .chat(
            "aside",
            side_chat("me").merge(json!({ "status": "running" })),
        )
        .chat(
            "worker",
            subagent("me").merge(json!({ "status": "running" })),
        )
        .chat("reader", subagent("me"))
        .chat("stranger", json!({}))
        .server();
    let related = related(&server, &open("me", fork("origin"), json!({})));
    assert_eq!(titles(&related.chats), ["origin", "new fork", "old fork"]);
    let relations: Vec<Kind> = related.chats.iter().map(|row| row.kind).collect();
    let forks = Kind::Chat(Relation::Fork);
    assert_eq!(relations, [Kind::Chat(Relation::Parent), forks, forks]);
    assert_eq!(words(&related.active), [("worker", "Running")]);
    assert_eq!(words(&related.previous), [("reader", "Done")]);
    assert_eq!(words(&related.side_chats), [("aside", "Running")]);
    assert_eq!((related.running, related.running_side_chats), (1, 1));
}

#[test]
fn an_agent_with_several_tasks_has_one_row() {
    let server = Home::new().chat("worker", subagent("me")).server();
    let first = agent("first", "worker").merge(json!({ "result": "Read the code" }));
    let second = agent("second", "worker").merge(json!({
        "status": "running",
        "progress": "Writes the *tests*",
        "startedAt": minutes(-5),
        "completedAt": null,
    }));
    let chat = open("me", json!({}), json!({ "subagents": [first, second] }));
    let related = related(&server, &chat);
    assert_eq!(words(&related.active), [("worker", "Running")]);
    assert!(related.previous.is_empty());
    assert_eq!(
        related.active[0].detail.as_deref(),
        Some("Writes the tests")
    );
    let agents = agents(&server, &chat);
    assert_eq!(words(&agents.rows), [("worker", "Running")]);
    assert_eq!((agents.summary.as_str(), agents.total), ("1 working", 1));
}

#[test]
fn an_agent_on_another_computer_has_one_row_for_its_tasks() {
    let server = Home::new()
        .chat(
            "worker",
            subagent("me").merge(json!({ "status": "running" })),
        )
        .chat("reader", subagent("me"))
        .server();
    let there = |id: &str, chat: &str| {
        let child = json!({ "environmentId": "env-laptop", "threadId": chat, "label": "Laptop" });
        agent(id, chat).merge(json!({
            "childThreadId": null,
            "remoteChild": child,
            "title": format!("Subagent: {id}"),
        }))
    };
    let tasks = json!([
        there("asked again", "tests").merge(json!({
            "status": "running",
            "startedAt": minutes(-5),
            "completedAt": null,
        })),
        there("first task", "tests"),
        there("read there", "docs").merge(json!({ "result": "All *fine*" })),
    ]);
    let chat = open("me", json!({}), json!({ "subagents": tasks }));

    let related = related(&server, &chat);
    let working = [("worker", "Running"), ("asked again", "Running")];
    assert_eq!(words(&related.active), working);
    let done = [("reader", "Done"), ("read there", "Done")];
    assert_eq!(words(&related.previous), done);
    assert_eq!((related.running, related.has_agents), (2, true));
    let row = &related.previous[1];
    let away = row.away.as_ref().unwrap();
    let place = (away.environment.as_str(), away.label.as_str());
    assert_eq!(place, ("env-laptop", "Laptop"));
    assert_eq!(row.thread.as_deref(), Some("docs"));
    assert_eq!(row.detail.as_deref(), Some("All fine"));

    let agents = agents(&server, &chat);
    assert_eq!(words(&agents.rows), [working, done].concat());
    assert_eq!(agents.summary, "2 working · 2 done");
}

#[test]
fn an_agent_stops_the_way_its_program_allows() {
    let busy = json!({ "status": "running" });
    let server = Home::new()
        .chat("own", subagent("me").merge(busy.clone()))
        .chat("claude", subagent("me").merge(busy.clone()).by_provider())
        .chat("codex", subagent("me").merge(busy.clone()).by_provider())
        .chat("asked", subagent("me").merge(busy.clone()))
        .server();
    let native = |name: &str, driver: &str| {
        agent(name, name).merge(json!({
            "status": "running",
            "completedAt": null,
            "origin": "provider_native",
            "driver": driver,
            "nativeTaskRef": { "driver": driver, "nativeId": "task", "strength": "strong" },
        }))
    };
    let tasks = json!([
        agent("own", "own").merge(json!({ "status": "running", "completedAt": null })),
        native("claude", "claudeAgent"),
        native("codex", "codex"),
    ]);
    let chat = open("me", json!({}), json!({ "subagents": tasks }));
    let stop = |rows: &[Row], title: &str| {
        let row = rows.iter().find(|row| row.title == title);
        row.unwrap().stop.clone()
    };
    let alone = |agent: &str, child: Option<&str>| {
        Some(Stop::Agent {
            thread: "me".into(),
            agent: agent.into(),
            run: Some("run".into()),
            child: child.map(Into::into),
        })
    };
    for rows in [agents(&server, &chat).rows, related(&server, &chat).active] {
        assert_eq!(stop(&rows, "own"), alone("own", Some("own")));
        assert_eq!(stop(&rows, "claude"), alone("claude", None));
        assert_eq!(stop(&rows, "codex"), None);
    }
    // The user started a turn in the chat of an agent, which no task of this chat covers.
    let asked = Some(Stop::Chat {
        thread: "asked".into(),
    });
    assert_eq!(stop(&agents(&server, &chat).rows, "asked"), asked);
}

#[test]
fn a_workflow_lists_its_phases_and_who_works_in_them() {
    let server = Home::new().chat("flow", subagent("me")).server();
    let flow = workflow(&json!({
        "name": "Audit",
        "phases": [{ "index": 0, "title": "Read" }, { "index": 1, "title": "Write" }, { "index": 2, "title": "Check" }],
        "agents": [
            { "index": 0, "label": "one", "state": "completed", "phaseIndex": 0, "startedAt": 1_000, "completedAt": 5_000 },
            { "index": 1, "label": "two", "state": "failed", "phaseIndex": 0, "startedAt": 2_000, "durationMs": 7_000 },
            { "index": 2, "label": "three", "state": "running", "phaseIndex": 1, "startedAt": 9_000, "prompt": "Write it" },
            { "index": 3, "label": "four", "state": "queued", "phaseIndex": 1 },
        ],
    }));
    let chat = open("me", json!({}), json!({ "subagents": [flow] }));
    let rows = agents(&server, &chat).rows;
    let phase = |open, settled| Kind::Phase {
        open,
        settled,
        members: 2,
    };
    let shown: Vec<(&str, usize, Kind, &str)> = (rows.iter())
        .map(|row| (row.title.as_str(), row.depth, row.kind, row.status))
        .collect();
    assert_eq!(
        shown,
        [
            ("Audit", 0, Kind::Workflow { open: true }, "Running"),
            ("Read", 1, phase(false, 2), "Failed"),
            ("Write", 1, phase(true, 0), "Running"),
            ("three", 1, Kind::Member, "Running"),
            ("four", 1, Kind::Member, "Queued"),
        ]
    );
    let read = Timing {
        started: 1_000,
        ended: Some(9_000),
    };
    assert_eq!(rows[1].timing, Some(read));
    assert_eq!(rows[3].detail.as_deref(), Some("Write it"));
    let stop = Some(Stop::Workflow {
        thread: "me".into(),
        agent: "flow".into(),
    });
    assert_eq!(rows[0].stop, stop);

    let closed = Toggled::from([(rows[0].key.clone(), false)]);
    let (agents, _) = family::agents(&server, "me", Some(&chat), &Unlisted::default(), &closed);
    assert_eq!(titles(&agents.rows), ["Audit"]);
}

#[test]
fn the_strip_has_only_who_works_with_what_they_used() {
    let native = |id: &str, parent: &str, status: &str| {
        agent(id, id).merge(json!({
            "origin": "provider_native",
            "parentNodeId": parent,
            "status": status,
            "completedAt": (status == "completed").then(|| minutes(-1)),
        }))
    };
    let flow = workflow(&json!({
        "name": "Audit",
        "phases": [{ "index": 0, "title": "Read" }, { "index": 1, "title": "Write" }],
        "agents": [
            { "index": 0, "label": "one", "state": "completed", "phaseIndex": 0, "startedAt": 1_000 },
            { "index": 1, "label": "two", "state": "running", "phaseIndex": 1, "startedAt": 9_000, "toolCalls": 1, "totalTokens": 900 },
            { "index": 2, "label": "three", "state": "queued", "phaseIndex": 1 },
        ],
    }));
    let explorer = native("explorer", "node", "running").merge(json!({
        "agentType": "Explore", "progress": "Running ls", "toolCalls": 12, "totalTokens": 45_214,
    }));
    let server = Home::new()
        .chat("me", json!({}))
        .chat("explorer", subagent("me").by_provider())
        .chat("nested", subagent("me").by_provider())
        .chat("parent", subagent("me").by_provider())
        .chat("left", subagent("me").by_provider())
        .chat("flow", subagent("me").by_provider())
        .server();
    let shown = |subagents: serde_json::Value| {
        let chat = open("me", json!({}), json!({ "subagents": subagents }));
        family::working(
            &server,
            "me",
            Some(&chat),
            &Unlisted::default(),
            &Toggled::new(),
        )
        .0
    };
    let working = shown(json!([
        flow,
        explorer,
        native("nested", "explorer", "running"),
        native("parent", "node", "completed"),
        native("left", "parent", "running"),
    ]));
    let mut rows: Vec<(&str, usize)> = (working.rows.iter())
        .map(|row| (row.title.as_str(), row.depth))
        .collect();
    let below = |title: &str| rows.iter().position(|row| row.0 == title).unwrap();
    assert_eq!(below("nested"), below("explorer") + 1);
    assert_eq!(below("two"), below("Audit") + 1);
    rows.sort_unstable();
    let all = [
        ("Audit", 0),
        ("explorer", 0),
        ("left", 0),
        ("nested", 1),
        ("two", 1),
    ];
    assert_eq!(rows, all, "no phase, nobody who is done or has not begun");
    let find = |title: &str| working.rows.iter().find(|row| row.title == title).unwrap();
    assert_eq!(find("explorer").role.as_deref(), Some("Explore"));
    assert_eq!(find("explorer").detail.as_deref(), Some("Running ls"));
    let usage = |title: &str| find(title).usage.as_deref();
    assert_eq!(usage("explorer"), Some("12 tools · 45k tokens"));
    assert_eq!(usage("two"), Some("1 tool · 900 tokens"));
    assert_eq!(usage("nested"), None);

    let resting = shown(json!([native("parent", "node", "completed")]));
    assert!(resting.is_known && resting.rows.is_empty());
}

#[test]
fn a_chat_the_agent_started_stands_with_its_state() {
    let by = |thread: &str| json!({ "launchedFrom": { "threadId": thread } });
    let works = json!({ "activityRunStatus": "running", "activityRunStartedAt": minutes(-3) });
    let elsewhere = json!({ "threadId": "me", "environmentId": "environment:other" });
    let server = Home::new()
        .chat("boss", json!({}))
        .chat("me", by("boss"))
        .chat("busy", by("me").merge(works))
        .chat("over", by("me").merge(json!({ "status": "completed" })))
        .chat("far", json!({ "launchedFrom": elsewhere }))
        .chat("other", json!({}))
        .server();
    let chat = open("me", json!({}), json!({}));
    let related = related(&server, &chat);
    let mut chats: Vec<_> = (related.chats.iter())
        .map(|row| (row.title.as_str(), row.status, &row.kind))
        .collect();
    chats.sort_unstable_by_key(|(title, ..)| *title);
    let started = Kind::Chat(Relation::Started);
    let boss = Kind::Chat(Relation::ParentAgent);
    assert_eq!(
        chats,
        [
            ("boss", "Done", &boss),
            ("busy", "Running", &started),
            ("over", "Done", &started)
        ]
    );

    let (working, _) = family::working(
        &server,
        "me",
        Some(&chat),
        &Unlisted::default(),
        &Toggled::new(),
    );
    assert_eq!(
        titles(&working.rows),
        ["busy"],
        "in the strip while it works"
    );
    let row = &working.rows[0];
    let stop = Stop::Chat {
        thread: "busy".into(),
    };
    assert_eq!(row.stop, Some(stop));
    assert!(row.timing.is_some_and(|timing| timing.ended.is_none()));

    let listed = |id: &str| Changes {
        servers: [(
            sample::key("me").server,
            ServerChanges {
                chats: [id.into()].into(),
                ..ServerChanges::default()
            },
        )]
        .into(),
        ..Changes::default()
    };
    let touches = |id| family::touches_family(&listed(id), &server, &sample::key("me"));
    assert!(touches("busy") && touches("boss") && !touches("other"));
}

#[test]
fn a_fork_merges_back_after_a_complete_turn() {
    let server = Home::new()
        .chat("origin", json!({}))
        .chat("me", fork("origin"))
        .server();
    let merge = |turns: &[(&str, &str)]| {
        let runs: Vec<_> = (turns.iter().zip(1..))
            .map(|((id, status), ordinal)| sample::run(id, status, ordinal))
            .collect();
        let chat = open("me", fork("origin"), json!({ "runs": runs }));
        related(&server, &chat).merge.unwrap()
    };
    let back = |run: Option<&str>| MergeBack {
        target: "origin".into(),
        title: Some("origin".to_owned()),
        run: run.map(Into::into),
    };
    assert_eq!(merge(&[]), back(None));
    assert_eq!(merge(&[("a", "completed")]), back(Some("a")));
    assert_eq!(
        merge(&[("a", "completed"), ("b", "failed")]),
        back(Some("a"))
    );
    assert_eq!(merge(&[("a", "completed"), ("b", "running")]), back(None));
}

#[test]
fn what_the_list_leaves_out_is_read_when_it_shows() {
    let server = Home::new().server();
    let done = agent("a", "archived").merge(json!({ "title": "Old work" }));
    let transfer =
        json!({ "contextTransfers": [sample::transfer("me", "moved")], "subagents": [done] });
    let chat = open("me", json!({}), transfer);
    let read = |unlisted: &Unlisted, toggled: &Toggled| {
        family::related(&server, "me", Some(&chat), unlisted, toggled)
    };
    let mut unlisted = Unlisted::default();
    let (related, missing) = read(&unlisted, &Toggled::new());
    assert_eq!(titles(&related.previous), ["Old work"]);
    assert_eq!((related.chats.len(), related.has_agents), (0, true));
    assert_eq!(missing.titles, ["moved".into()]);

    unlisted
        .titles
        .insert("moved".into(), Some("Elsewhere".to_owned()));
    unlisted.family = Some(HashMap::new());
    let shown = Toggled::from([(PREVIOUS.to_owned(), true)]);
    let (related, missing) = read(&unlisted, &shown);
    assert_eq!(titles(&related.chats), ["Elsewhere"]);
    assert!(!related.has_agents && !missing.family && missing.titles.is_empty());
}

#[test]
fn text_that_streams_leaves_the_rows_alone() {
    let busy = |text: &str, at: i64| {
        subagent("me").merge(json!({
            "status": "running",
            "activityRunStatus": "running",
            "activityRunStartedAt": minutes(-9),
            "updatedAt": minutes(at),
            "latestVisibleMessage": {
                "id": "m", "role": "assistant", "text": text, "updatedAt": minutes(at)
            },
        }))
    };
    let home = |text: &str, at: i64| {
        Home::new()
            .chat("me", json!({}))
            .chat("worker", busy(text, at))
            .chat("other", json!({}))
            .server()
    };
    let chat = open("me", json!({}), json!({}));
    let (before, after) = (home("A", -5), home("A longer answer", -1));
    assert_eq!(agents(&before, &chat), agents(&after, &chat));
    assert_eq!(related(&before, &chat), related(&after, &chat));

    let me = sample::key("me");
    let touches = |changes: &Changes| family::touches_family(changes, &after, &me);
    let own = |change: ChatChanges| Changes {
        chats: [(me.clone(), change)].into(),
        ..Changes::default()
    };
    let listed = |id: &str| Changes {
        servers: [(
            me.server.clone(),
            ServerChanges {
                chats: [id.into()].into(),
                ..ServerChanges::default()
            },
        )]
        .into(),
        ..Changes::default()
    };
    let text = ChatChanges {
        timeline: true,
        messages: ["m".into()].into(),
        items: ["i".into()].into(),
        ..ChatChanges::default()
    };
    let agent = ChatChanges {
        activity: true,
        ..ChatChanges::default()
    };
    assert!(!touches(&own(text)));
    assert!(touches(&own(agent)));
    assert!(!touches(&listed("me")) && !touches(&listed("other")));
    assert!(touches(&listed("worker")));
}

#[test]
fn a_tab_knows_the_chat_it_shows() {
    let server = Home::new()
        .chat("me", json!({}))
        .chat(
            "aside",
            side_chat("me").merge(json!({ "latestUserMessageAt": null })),
        )
        .chat("reader", subagent("me").by_provider())
        .server();
    let done = agent("a", "reader").merge(json!({
        "status": "failed",
        "startedAt": minutes(-80),
        "completedAt": minutes(-70),
    }));
    let parent = open("me", json!({}), json!({ "subagents": [done] }));
    let subject = |id: &str| family::subject(&server, id, None, Some(&parent));
    assert_eq!(subject("me"), None);

    let aside = subject("aside").unwrap();
    assert_eq!(aside.row.kind, Kind::Chat(Relation::SideChat));
    assert!(!aside.used);

    let reader = subject("reader").unwrap();
    assert_eq!(&*reader.parent, "me");
    assert!(reader.used);
    // Its own chat had a turn after the task had ended.
    assert_eq!(reader.row.status, "Done");
    assert_eq!(reader.row.card.model.as_deref(), Some("Opus 5.6"));
}

#[test]
fn a_tab_names_an_effort_as_the_model_does() {
    let effort = |value: &str| {
        let selection = json!({
            "instanceId": "claudeAgent",
            "model": "claude-opus-5-6",
            "options": [{ "id": "effort", "value": value }],
        });
        let reader = subagent("me").merge(json!({ "modelSelection": selection }));
        let server = Home::new().chat("reader", reader).server();
        let subject = family::subject(&server, "reader", None, None).unwrap();
        subject.row.card.effort
    };
    assert_eq!(effort("xhigh").as_deref(), Some("Extra High"));
    assert_eq!(effort("of the model before"), None);
}

#[test]
fn a_chat_that_left_the_list_still_has_its_tab() {
    let server = Home::new().chat("me", json!({})).server();
    let runs = json!({ "runs": [sample::run("run", "running", 1)] });
    let chat = open("gone", subagent("me"), runs);
    let subject = family::subject(&server, "gone", Some(&chat), None).unwrap();
    assert_eq!(subject.row.status, "Running");
    let stop = Some(Stop::Chat {
        thread: "gone".into(),
    });
    assert_eq!(subject.row.stop, stop);
}
