//! User-scheduled moves against two replay servers. Wait only for published changes.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, sync_channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use vanish_client::contracts::{
    OrchestrationV2ShellThreadStatus as Status, OrchestrationV2ThreadHandoff as Handoff,
    OrchestrationV2ThreadHandoffPending as Pending, OrchestrationV2ThreadHandoffStep as Step,
    ThreadId, methods as m,
};
use vanish_client::{Client, Options, ServerKey, ServerTarget, ThreadShell};
use vanish_core::store::moved::readiness;
use vanish_db::rusqlite::Connection;

use super::{Computer, World};

const SOURCE: &str = "thread-one";

pub(super) struct Watch {
    client: Client,
    key: ServerKey,
    changed: Receiver<()>,
}

impl Watch {
    pub(super) fn new(computer: &Computer) -> Self {
        let (send, changed) = sync_channel(1);
        let client = Client::start(Options {
            on_changes: Box::new(move || {
                let _ = send.try_send(());
            }),
            ..Options::default()
        })
        .unwrap();
        let key = ServerKey::new("source");
        let port = computer.program.as_ref().unwrap().port;
        let mut target = ServerTarget::new(key.clone(), "Test", format!("ws://127.0.0.1:{port}"));
        target.this_machine = true;
        client.add_server(target);
        Self {
            client,
            key,
            changed,
        }
    }

    pub(super) fn until(&self, id: &str, ready: impl Fn(&ThreadShell) -> bool) -> Arc<ThreadShell> {
        let end = Instant::now() + Duration::from_secs(90);
        loop {
            let _ = self.client.take_changes();
            let shell = self
                .client
                .server(&self.key)
                .and_then(|s| s.chats.threads.get(id).cloned());
            if let Some(row) = &shell
                && ready(row)
            {
                return Arc::clone(row);
            }
            self.changed
                .recv_timeout(end.saturating_duration_since(Instant::now()))
                .unwrap_or_else(|_| panic!("No matching change for {id}: {shell:?}"));
        }
    }

    pub(super) fn departed(&self, id: &str) -> String {
        let shell = self.until(id, |row| {
            matches!(row.handoff, Some(Handoff::Departed(_) | Handoff::Failed(_)))
        });
        let Some(Handoff::Departed(departed)) = &shell.handoff else {
            panic!("The move stopped: {:?}", shell.handoff);
        };
        departed.thread_id.to_string()
    }
}

fn begin(world: &World, scene: &str) -> Watch {
    let watch = Watch::new(&world.here);
    world
        .here
        .peer()
        .call::<m::DispatchCommand>(json!({
            "type": "message.dispatch", "commandId": "command:next", "messageId": "message-next",
            "threadId": SOURCE, "createdBy": "user", "creationSource": "web",
            "text": "Work here", "attachments": [],
            "modelSelection": {"instanceId": "devReplay", "model": scene},
            "modes": {"runtimeMode": "approval-required", "interactionMode": "default"},
            "dispatchMode": {"type": "start_immediately"},
        }))
        .unwrap();
    if scene == "approval" {
        watch.until(SOURCE, |row| row.pending_runtime_request.is_some());
    } else {
        watch.until(SOURCE, |row| row.status == Status::Running);
    }
    watch
}

fn schedule(world: &World, stop: bool) -> Value {
    let options = world
        .here
        .peer()
        .call::<m::ThreadHandoffOptions>(json!({"threadId": SOURCE}))
        .unwrap();
    assert!(options["boundary"]["runId"].is_string(), "{options}");
    json!({
        "threadId": SOURCE, "boundary": options["boundary"],
        "target": options["options"][0]["targets"][0],
        "previewRevision": options["preview"]["revision"], "stopFirst": stop,
    })
}

#[test]
fn cancel_is_for_one_move_and_later_input_stays_here() {
    let world = World::new();
    let watch = begin(&world, "bench-stream");
    let peer = world.here.peer();
    let input = schedule(&world, false);
    let first = peer
        .call::<m::ThreadHandoffSchedule>(input.clone())
        .unwrap();
    assert_eq!(first["state"], "pending");
    assert_eq!(first["boundary"], input["boundary"]);
    assert_eq!(first["target"], input["target"]);
    let cancel = json!({"threadId": SOURCE, "handoffId": first["handoffId"]});
    peer.call::<m::ThreadHandoffCancel>(cancel.clone()).unwrap();
    assert_eq!(world.here.handoff(), Value::Null);
    let next = peer
        .call::<m::ThreadHandoffSchedule>(input.clone())
        .unwrap();
    assert_ne!(first["handoffId"], next["handoffId"]);
    assert!(peer.call::<m::ThreadHandoffCancel>(cancel).is_err());
    peer.call::<m::DispatchCommand>(json!({
        "type": "message.dispatch", "commandId": "command:wait", "messageId": "message-wait",
        "threadId": SOURCE, "createdBy": "user", "creationSource": "web",
        "text": "Keep these edits here", "attachments": [], "explicitQueue": true,
        "dispatchMode": {"type": "queue_after_active"},
    }))
    .unwrap();
    let held = watch.until(SOURCE, |row| {
        matches!(row.handoff, Some(Handoff::Failed(_)))
    });
    assert_eq!(
        held.active_run_id.as_ref().unwrap().as_str(),
        input["boundary"]["runId"]
    );
    assert_eq!(world.here.handoff()["handoffId"], next["handoffId"]);
    assert!(
        world.here.handoff()["lastError"]
            .as_str()
            .unwrap()
            .contains("queued")
    );
    let mut stale = input;
    stale["stopFirst"] = json!(true);
    assert!(peer.call::<m::ThreadHandoffSchedule>(stale).is_err());
    assert!(
        world.here.thread(SOURCE)["runs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["status"] == "queued")
    );
}

#[test]
fn approval_keeps_a_chat_on_its_owner_even_when_stopping() {
    let world = World::new();
    let _watch = begin(&world, "approval");
    for stop in [false, true] {
        let error = world
            .here
            .peer()
            .call::<m::ThreadHandoffSchedule>(schedule(&world, stop))
            .unwrap_err();
        assert!(error.to_string().contains("approval"), "{error}");
    }
    assert_eq!(world.here.handoff(), Value::Null);
}

#[test]
fn a_new_completed_instruction_invalidates_an_immediate_move_preview() {
    let world = World::new();
    let peer = world.here.peer();
    let before = peer
        .call::<m::ThreadHandoffOptions>(json!({"threadId": SOURCE}))
        .unwrap();
    assert!(before["preview"]["revision"].is_string());
    peer.call::<m::DispatchCommand>(json!({
        "type": "message.dispatch", "commandId":"later", "messageId":"message-later",
        "threadId": SOURCE, "createdBy":"user", "creationSource":"web",
        "text": "Remember the number 16", "attachments": [],
        "dispatchMode":{"type":"start_immediately"}
    }))
    .unwrap();
    let watch = Watch::new(&world.here);
    watch.until(SOURCE, |thread| thread.status == Status::Completed);
    peer.call::<m::ThreadHandoffStart>(json!({
        "threadId": SOURCE, "environmentId": world.id,
        "target": before["options"][0]["targets"][0],
        "previewRevision": before["preview"]["revision"]
    }))
    .unwrap();
    let failed = watch.until(SOURCE, |thread| {
        matches!(
            thread.handoff,
            Some(Handoff::Failed(_) | Handoff::Departed(_))
        )
    });
    let Some(Handoff::Failed(failure)) = &failed.handoff else {
        panic!("the earlier review sent a newer instruction");
    };
    assert!(failure.last_error.contains("instructions"), "{failure:?}");
}

#[test]
fn a_queued_rewind_keeps_the_checkout_on_its_owner() {
    let mut world = World::new();
    world.here.kill();
    let db = Connection::open(world.here.folders.path("data/userdata/statev2.sqlite")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER hold_rewind AFTER INSERT ON outbox
         WHEN NEW.type = 'provider-thread.rollback'
         BEGIN UPDATE outbox SET available_at = 4102444800000 WHERE id = NEW.id; END;",
    )
    .unwrap();
    drop(db);
    world.here.start("Desk");
    let chat = world.here.thread(SOURCE);
    let before = chat["checkpoints"]
        .as_array()
        .unwrap()
        .iter()
        .find(|point| point["ordinalWithinScope"] == 0)
        .unwrap();
    world
        .here
        .peer()
        .call::<m::DispatchCommand>(json!({
            "type":"checkpoint.rollback", "commandId":"rewind", "threadId":SOURCE,
            "scopeId":before["scopeId"], "checkpointId":before["id"], "restoreFiles":false,
        }))
        .unwrap();
    let refused = world
        .here
        .peer()
        .call::<m::ThreadHandoffStart>(json!({
            "threadId": SOURCE, "environmentId": world.id
        }))
        .unwrap_err();
    assert!(refused.to_string().contains("rewinding"), "{refused}");
    assert!(world.here.handoff().is_null());
    assert!(world.here.folders.path("project/new.txt").exists());
}

#[test]
fn stop_confirmation_is_for_one_turn_and_one_revision_only() {
    let world = World::new();
    let previous = world.here.thread(SOURCE)["runs"][0]["id"].clone();
    let watch = begin(&world, "bench-stream");
    let peer = world.here.peer();
    let input = schedule(&world, true);
    for (field, old) in [("runId", previous), ("instructionRevision", json!(0))] {
        let mut stale = input.clone();
        stale["boundary"][field] = old;
        let error = peer.call::<m::ThreadHandoffSchedule>(stale).unwrap_err();
        assert!(
            error.to_string().contains("turn or instructions changed"),
            "{error}"
        );
        assert_eq!(world.here.handoff(), Value::Null);
    }
    let pending = peer
        .call::<m::ThreadHandoffSchedule>(input.clone())
        .unwrap();
    // A fast reply may have already advanced past pending by the time the RPC returns.
    assert!(pending["handoffId"].is_string());
    let arrived = watch.departed(SOURCE);
    let source = world.here.thread(SOURCE);
    assert!(
        source["runs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|run| run["id"] == input["boundary"]["runId"] && run["status"] == "interrupted")
    );
    assert!(
        source["turnItems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["type"] == "run_interrupt_result"
                && item["moveConfirmation"] == pending["handoffId"])
    );
    assert_ne!(arrived, SOURCE);
}

/// A power cut just after the replay reply committed, before the move saw the turn end.
/// Only edit the stopped test server's database, with the actual account and instruction row.
fn after_reply(world: &mut World) -> (Connection, Pending) {
    let options = world
        .here
        .peer()
        .call::<m::ThreadHandoffOptions>(json!({"threadId": SOURCE}))
        .unwrap();
    world.here.kill();
    let db = Connection::open(world.here.folders.path("data/userdata/statev2.sqlite")).unwrap();
    let before = readiness(&db, &ThreadId::new(SOURCE).unwrap()).unwrap();
    let pending = serde_json::from_value(json!({
        "state": "pending", "handoffId": "0123456789abcdef0123456789abcdef",
        "environmentId": world.id, "label": "Laptop", "projectId": "project-one",
        "target": options["options"][0]["targets"][0], "boundary": before.boundary,
        "previewRevision": options["preview"]["revision"],
    }))
    .unwrap();
    assert_eq!(before.depart(Some(&pending)), Ok(true));
    (db, pending)
}

fn recover(world: &mut World, db: Connection, pending: &Pending) {
    assert_eq!(
        db.execute(
            "UPDATE threads SET body=json_set(body, '$.handoff', json(?1)) WHERE id=?2",
            [serde_json::to_string(pending).unwrap(), SOURCE.to_owned()],
        )
        .unwrap(),
        1
    );
    drop(db);
    world.here.start("Desk");
}

#[test]
fn after_the_turn_reconnect_and_move_back_from_the_new_owner() {
    let mut world = World::new();
    let (db, pending) = after_reply(&mut world);
    world.there.kill();
    recover(&mut world, db, &pending);
    let watch = Watch::new(&world.here);
    watch.until(SOURCE, |row| {
        matches!(&row.handoff, Some(Handoff::Departing(move_))
        if move_.step == Some(Step::Waiting) && move_.handoff_id == pending.handoff_id)
    });
    drop(watch);
    world.here.kill();
    world.there.start("Laptop");
    std::fs::write(world.here.folders.path("others.json"), "[]").unwrap();
    world.here.start("Desk");
    // Going back needs a separately reachable route from the new owner.
    world.there.knows(&world.here);

    // As with SSH, the only way to the new owner now ends on loopback and
    // is lent by the app. Close it once landing is confirmed.
    let app = Watch::new(&world.here);
    let port = world.there.program.as_ref().unwrap().port;
    app.client.add_server(ServerTarget::new(
        ServerKey::new("ssh"),
        "Laptop",
        format!("ws://127.0.0.1:{port}"),
    ));
    app.client.set_alerts(true);
    let received = app.departed(SOURCE);
    drop(app);
    let forward = world.here.handoff();
    let watch = Watch::new(&world.there);
    watch.until(&received, |row| row.status == Status::Completed);
    assert_eq!(
        world.there.thread(&received)["runs"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let peer = world.there.peer();
    let options = peer
        .call::<m::ThreadHandoffOptions>(json!({"threadId": received}))
        .unwrap();
    let target = &options["options"][0]["targets"][0];
    assert_eq!(options["options"][0]["label"], "Desk");
    peer.call::<m::ThreadHandoffStart>(json!({
        "threadId": received, "environmentId": target["environmentId"], "target": target,
        "previewRevision": options["preview"]["revision"],
    }))
    .unwrap();
    let back = watch.departed(&received);
    assert_ne!(back, SOURCE);
    assert_ne!(back, received);
    assert_eq!(forward, world.here.handoff());
    assert_eq!(world.here.thread(&back)["thread"]["id"], back);
}

#[test]
fn a_new_instruction_or_unfinished_subagent_prevents_departure_even_without_a_live_worker() {
    let mut world = World::new();
    let (db, pending) = after_reply(&mut world);
    let id = ThreadId::new(SOURCE).unwrap();
    let before = readiness(&db, &id).unwrap();
    let mut stopped = pending.clone();
    stopped.stop_first = true;
    assert!(before.depart(Some(&stopped)).is_err());
    db.execute_batch("BEGIN").unwrap();
    // The shell omits provider background tasks while the foreground turn is active.
    db.execute(
        "UPDATE records SET pending=1 WHERE thread_id=?1 AND kind='provider_thread'",
        [SOURCE],
    )
    .unwrap();
    let busy = readiness(&db, &id)
        .unwrap()
        .depart(Some(&pending))
        .unwrap_err();
    assert!(busy.contains("Background work"));
    db.execute(
        "UPDATE records SET pending=0 WHERE thread_id=?1 AND kind='provider_thread'",
        [SOURCE],
    )
    .unwrap();

    db.execute(
        "INSERT INTO subagents (id, thread_id, status, body) VALUES ('busy', ?1, 'running', '{}')",
        [SOURCE],
    )
    .unwrap();
    let held = readiness(&db, &id)
        .unwrap()
        .depart(Some(&pending))
        .unwrap_err();
    assert!(held.contains("Subagents"));
    db.execute(
        "UPDATE subagents SET status = 'completed' WHERE id = 'busy'",
        [],
    )
    .unwrap();
    // Two instructions stamped at exactly the same instant are still different instructions.
    db.execute(
        "INSERT INTO messages (id, thread_id, run_id, created_at, body)
        SELECT 'later', thread_id, run_id, created_at, json_set(body, '$.id', 'later')
        FROM messages WHERE id = 'message-one'",
        [],
    )
    .unwrap();
    let changed = readiness(&db, &id).unwrap();
    assert_ne!(before.boundary, changed.boundary);
    assert!(changed.depart(Some(&pending)).is_err());
    db.execute_batch("ROLLBACK").unwrap();

    // A restart finds a pending stop with no corresponding provider terminal. The
    // previously completed turn is not permission to move after a failed Stop.
    recover(&mut world, db, &stopped);
    let row = Watch::new(&world.here).until(SOURCE, |row| {
        matches!(row.handoff, Some(Handoff::Failed(_)))
    });
    assert!(
        matches!(&row.handoff, Some(Handoff::Failed(reason)) if reason.last_error.contains("confirm"))
    );
    assert_eq!(
        world.here.thread(SOURCE)["runs"].as_array().unwrap().len(),
        1
    );
}
