//! Stop at the transaction boundaries of a real import. Only the test destination has these
//! triggers. Install and remove them only while its server is stopped.

use serde_json::{Value, json};
use vanish_client::contracts::methods as m;
use vanish_db::rusqlite::Connection;

use super::World;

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
    change(&mut world, "DROP TRIGGER reject_first;");
    let id = departed["threadId"].as_str().unwrap();
    let chat = world.there.thread(id);
    let pending = &chat["thread"]["importedTurn"];
    assert!(pending["problem"].is_string());
    assert!(chat["runs"].as_array().unwrap().is_empty());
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
