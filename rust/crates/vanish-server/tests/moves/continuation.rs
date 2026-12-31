//! Stop at the transaction boundaries of a real import. Only the test destination has these
//! triggers. Install and remove them only while its server is stopped.

use serde_json::{Value, json};
use vanish_client::contracts::{OrchestrationV2ShellThreadStatus as Status, methods as m};
use vanish_db::rusqlite::Connection;

use super::{World, scheduled::Watch};

fn change(world: &mut World, sql: &str) {
    world.there.kill();
    let db = Connection::open(world.there.folders.path("data/userdata/statev2.sqlite")).unwrap();
    db.execute_batch(sql).unwrap();
    drop(db);
    world.there.start("Laptop");
    world.here.knows(&world.there);
}

fn interrupted(lose_error: bool) -> (World, Value) {
    let mut world = World::new();
    let mut sql = String::from(
        "CREATE TRIGGER reject_first BEFORE INSERT ON receipts
         WHEN NEW.command_id LIKE 'command:thread-import:%:continue'
         BEGIN SELECT RAISE(ABORT, 'first command refused'); END;",
    );
    if lose_error {
        sql.push_str(
            "CREATE TRIGGER lose_error BEFORE UPDATE ON threads
             WHEN json_extract(NEW.body, '$.importedTurn.problem') IS NOT NULL
             BEGIN SELECT RAISE(ABORT, 'power cut before recording failure'); END;",
        );
    }
    // Make the source rediscover the target on its new port.
    world.here.kill();
    change(&mut world, &sql);
    world.here.start("Desk");
    world.here.start_move(&world.id);
    let departed = world.here.wait_for_state("departed");
    let chat = world.there.thread(departed["threadId"].as_str().unwrap());
    assert!(chat["runs"].as_array().unwrap().is_empty());
    assert!(chat["thread"]["importedTurn"]["text"].is_string());
    assert_eq!(
        chat["thread"]["importedTurn"]["problem"].is_null(),
        lose_error
    );
    (world, departed)
}

#[test]
fn the_first_command_survives_loss_of_the_upload_and_its_acknowledgement() {
    let (mut world, departed) = interrupted(true);
    let uploads = world.there.folders.path("data/userdata/moves");
    assert_eq!(std::fs::read_dir(uploads).map_or(0, Iterator::count), 0);
    change(
        &mut world,
        "DROP TRIGGER reject_first; DROP TRIGGER lose_error;",
    );
    world.assert_arrived(&departed);
    // The command committed but the final acknowledgement did not. Restart cannot send it twice.
    change(&mut world, "UPDATE peer_moves SET state = 'imported';");
    world.assert_arrived(&departed);
}

#[test]
fn a_rejected_first_turn_waits_for_the_user_and_retries_only_once() {
    let (mut world, departed) = interrupted(false);
    world.there.knows(&world.here);
    change(&mut world, "DROP TRIGGER reject_first;");
    let id = departed["threadId"].as_str().unwrap();
    let chat = world.there.thread(id);
    let pending = &chat["thread"]["importedTurn"];
    assert!(pending["problem"].is_string());
    assert!(chat["runs"].as_array().unwrap().is_empty());
    let peer = world.there.peer();
    let options = peer
        .call::<m::ThreadHandoffOptions>(json!({"threadId": id}))
        .unwrap();
    let target = &options["options"][0]["targets"][0];
    let refused = peer
        .call::<m::ThreadHandoffStart>(json!({
            "threadId": id, "environmentId": target["environmentId"], "target": target,
            "continuationPrompt": "A second instruction."
        }))
        .unwrap_err();
    assert!(
        refused.to_string().contains("imported instruction"),
        "{refused}"
    );
    assert!(
        peer.call::<m::ThreadHandoffCancel>(json!({"threadId": id}))
            .is_err()
    );
    change(&mut world, "");
    assert_eq!(world.there.thread(id)["thread"]["importedTurn"], *pending);
    let retry = |command: &str| {
        world.there.peer().call::<m::DispatchCommand>(json!({
        "type": "message.dispatch", "commandId": command, "createdBy": "user",
        "creationSource": "web", "threadId": id, "messageId": format!("{id}:continue"),
        "text": pending["text"], "attachments": [], "dispatchMode": { "type": "start_immediately" }
    }))
    };
    retry("retry-after-failure").unwrap();
    assert!(retry("second-click").is_err());
    world.assert_arrived(&departed);
}

#[test]
fn retry_after_switching_directories_in_the_same_project_requires_review() {
    let (mut world, departed) = interrupted(false);
    change(&mut world, "DROP TRIGGER reject_first;");
    let id = departed["threadId"].as_str().unwrap();
    let pending = world.there.thread(id)["thread"]["importedTurn"].clone();
    let peer = world.there.peer();
    peer.call::<m::ThreadsMoveWorkspace>(json!({
        "threadId": id,
        "target": {"type": "directory", "path": world.there.folders.path("project")}
    }))
    .unwrap();
    let error = peer
        .call::<m::DispatchCommand>(json!({
            "type":"message.dispatch", "commandId":"retry-in-another-folder",
            "createdBy":"user", "creationSource":"web", "threadId":id,
            "messageId": format!("{id}:continue"), "text":pending["text"],
            "attachments":[], "dispatchMode":{"type":"start_immediately"}
        }))
        .unwrap_err();
    assert!(error.to_string().contains("checkout changed"), "{error}");
    let chat = world.there.thread(id);
    assert_ne!(chat["thread"]["worktreePath"], pending["worktreePath"]);
    assert_eq!(chat["thread"]["importedTurn"], pending);
    assert!(chat["runs"].as_array().unwrap().is_empty());
}

/// Keep the original outbox row unclaimed. On restart the server must check the
/// same approval when it reissues the effect under the old run id.
fn restart_before_provider(history: bool, changed: bool) {
    let mut world = World::new();
    world.here.kill();
    change(
        &mut world,
        "
        CREATE TRIGGER hold_turn AFTER INSERT ON outbox
        WHEN NEW.type = 'provider-turn.start'
        BEGIN UPDATE outbox SET available_at = 4102444800000 WHERE id = NEW.id; END;",
    );
    world
        .there
        .peer()
        .call::<m::ServerUpdateSettings>(json!({
            "patch": {"continueThreadsAfterServerUpdate": true}
        }))
        .unwrap();
    world.here.start("Desk");
    let source = if history {
        "thread-one"
    } else {
        world.here.peer().call::<m::DispatchCommand>(json!({
            "type":"thread.create", "commandId":"create-empty", "threadId":"empty",
            "projectId":"project-one", "title":"Fresh", "createdBy":"user", "creationSource":"web",
            "modelSelection":{"instanceId":"devReplay","model":"reply"},
            "runtimeMode":"full-access","interactionMode":"default","branch":null,"worktreePath":null,
        })).unwrap();
        "empty"
    };
    let watch = Watch::new(&world.here);
    world.here.peer().call::<m::ThreadHandoffStart>(json!({
        "threadId": source, "environmentId":world.id, "continuationPrompt":"Keep this instruction.",
    })).unwrap();
    let id = watch.departed(source);
    let before = world.there.thread(&id);
    let run = &before["runs"][0];
    assert_eq!(run["status"], "starting", "{before}");
    assert_eq!(
        run["importDestination"]["worktreePath"],
        before["thread"]["worktreePath"]
    );
    assert_eq!(run["importDestination"]["target"]["identity"], "replay");
    assert_eq!(
        !before["contextHandoffs"].as_array().unwrap().is_empty(),
        history
    );
    assert!(before["providerTurns"].as_array().unwrap().is_empty());
    if changed {
        let project = world.there.folders.path("project");
        super::git(
            &project,
            &[
                "remote",
                "add",
                "other",
                "https://example.com/acme/unrelated.git",
            ],
        );
        super::git(&project, &["config", "vanish.primaryRemote", "other"]);
    }
    change(&mut world, "DROP TRIGGER hold_turn;");
    let end = Watch::new(&world.there).until(&id, |thread| {
        matches!(
            thread.status,
            Status::Completed | Status::Failed | Status::Interrupted
        )
    });
    let after = world.there.thread(&id);
    assert_eq!(after["runs"].as_array().unwrap().len(), 1);
    assert_eq!(after["runs"][0]["id"], run["id"]);
    assert_eq!(after["runs"][0]["userMessageId"], format!("{id}:continue"));
    let turns = after["providerTurns"].as_array().unwrap();
    if changed {
        assert_eq!(end.status, Status::Failed, "{after}");
        assert!(turns.is_empty());
        assert!(after["runs"][0]["startedAt"].is_null());
        assert!(after["messages"].as_array().unwrap().iter().any(|message| {
            message["text"]
                .as_str()
                .is_some_and(|text| text.contains("Keep this instruction."))
        }));
        assert_eq!(
            after["runs"][0]["importDestination"],
            run["importDestination"]
        );
        let project = world.there.folders.path("project");
        super::git(&project, &["config", "vanish.primaryRemote", "origin"]);
        world
            .there
            .peer()
            .call::<m::DispatchCommand>(json!({
                "type":"message.dispatch", "commandId":"manual-resume", "messageId":"resumed",
                "threadId": id, "createdBy":"user", "creationSource":"web",
                "manualContinuationOfRunId": run["id"], "text":"Continue.", "attachments":[],
                "dispatchMode":{"type":"start_immediately"}
            }))
            .unwrap();
        Watch::new(&world.there).until(&id, |thread| thread.status == Status::Completed);
        let resumed = world.there.thread(&id);
        assert_eq!(resumed["providerTurns"].as_array().unwrap().len(), 1);
        assert!(resumed["runs"][1]["importDestination"].is_null());
    } else {
        assert_eq!(end.status, Status::Completed, "{after}");
        assert_eq!(turns.len(), 1);
        assert!(after["runs"][0]["importDestination"].is_null());
    }
}

#[test]
fn replay_checks_the_destination_even_with_a_manual_history_handoff() {
    restart_before_provider(true, true);
    restart_before_provider(true, false);
}

#[test]
fn replay_checks_the_destination_without_a_history_handoff() {
    restart_before_provider(false, true);
    restart_before_provider(false, false);
}

#[test]
fn stop_wins_over_the_pending_first_turn_even_if_the_machine_restarts() {
    let (mut world, departed) = interrupted(true);
    let id = departed["threadId"].as_str().unwrap();
    world
        .there
        .peer()
        .call::<m::DispatchCommand>(json!({
            "type": "thread.stop", "commandId": "stop-the-import", "threadId": id
        }))
        .unwrap();
    change(
        &mut world,
        "DROP TRIGGER reject_first; DROP TRIGGER lose_error;",
    );
    let chat = world.there.thread(id);
    assert!(chat["thread"]["importedTurn"].is_null());
    assert!(chat["runs"].as_array().unwrap().is_empty());
}

#[test]
fn a_restart_cannot_activate_a_pending_move_in_a_different_repository() {
    let (mut world, departed) = interrupted(true);
    super::git(
        &world.there.folders.path("project"),
        &[
            "remote",
            "set-url",
            "origin",
            "https://example.com/acme/unrelated.git",
        ],
    );
    change(
        &mut world,
        "DROP TRIGGER reject_first; DROP TRIGGER lose_error;",
    );
    let id = departed["threadId"].as_str().unwrap();
    // Connections are accepted while restart recovery is still checking the project.
    // Wait for either the initial snapshot or the subsequent metadata event.
    let peer = world.there.peer();
    let input = serde_json::from_value(json!({ "threadId": id })).unwrap();
    let mut feed = peer
        .client
        .watch::<m::SubscribeThread>(peer.key.clone(), &input);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    runtime.block_on(async {
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            use vanish_client::FeedEvent;
            use vanish_client::contracts::{
                OrchestrationV2DomainEvent as Event, OrchestrationV2ThreadStreamItem as Item,
            };
            loop {
                let thread = match feed.next().await.unwrap() {
                    FeedEvent::Value(Item::Snapshot(snapshot)) => snapshot.projection.thread,
                    FeedEvent::Value(Item::Event(item)) => match item.event {
                        Event::ThreadArchived(event) => event.payload,
                        Event::RunCreated(_) => panic!("a different project started a run"),
                        _ => continue,
                    },
                    FeedEvent::Failed(error) => panic!("{error}"),
                    _ => continue,
                };
                if thread
                    .imported_turn
                    .flatten()
                    .is_some_and(|turn| turn.problem.is_some())
                {
                    break;
                }
            }
        })
        .await
        .expect("the reason for blocking the changed repository");
    });
    let chat = world.there.thread(id);
    assert!(chat["runs"].as_array().unwrap().is_empty());
    let instruction = &chat["thread"]["importedTurn"];
    assert_eq!(instruction["target"]["instanceId"], "devReplay");
    assert!(instruction["problem"].is_string());
    let refused = peer.call::<m::DispatchCommand>(json!({
        "type": "message.dispatch", "commandId": "retry-at-unrelated-project",
        "createdBy": "user", "creationSource": "web", "threadId": id,
        "messageId": format!("{id}:continue"), "text": instruction["text"],
        "attachments": [], "dispatchMode": { "type": "start_immediately" }
    }));
    assert!(refused.is_err(), "Retry must check the repository too");
    let after = world.there.thread(id);
    assert_eq!(&after["thread"]["importedTurn"], instruction);
    assert!(after["runs"].as_array().unwrap().is_empty());
}
