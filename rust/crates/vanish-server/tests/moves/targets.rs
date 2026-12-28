//! Destination checks run against fresh public catalog and repository data.

use serde_json::{Value, json};
use vanish_client::contracts::methods as m;

use super::{World, git};

fn start(world: &World, target: &Value) -> Value {
    json!({
        "threadId": "thread-one", "environmentId": world.id,
        "projectId": "project-one", "target": target,
    })
}

fn refused(world: &World, input: Value) {
    assert!(
        world
            .here
            .peer()
            .call::<m::ThreadHandoffStart>(input)
            .is_err()
    );
    assert_eq!(world.here.handoff(), Value::Null);
}

#[test]
fn the_destination_must_still_match_when_the_user_confirms() {
    let world = World::new();
    let option = World::only_option(&world.here);
    let target = &option["targets"][0];
    assert_eq!(target["instanceId"], "devReplay");
    assert_eq!(target["model"], "reply");
    assert_eq!(target["modelAvailable"], true);
    assert_eq!(target["project"]["id"], "project-one");
    let mut stale = target.clone();
    stale["instanceId"] = json!("another");
    refused(&world, start(&world, &stale));
    let input = start(&world, target);
    let mut wrong = input.clone();
    wrong["projectId"] = json!("other-project");
    refused(&world, wrong);

    let project = world.there.folders.path("project");
    git(
        &project,
        &[
            "remote",
            "set-url",
            "origin",
            "https://example.com/acme/unrelated.git",
        ],
    );
    // The old answer is still in the ordinary repository cache.
    refused(&world, input.clone());
    refused(
        &world,
        json!({
            "threadId": "thread-one", "environmentId": world.id, "projectId": "project-one"
        }),
    );
    git(&project, &["remote", "set-url", "origin", super::ORIGIN]);
    world
        .there
        .peer()
        .call::<m::ProjectsMutate>(json!({
            "type": "project.delete", "commandId": "remove-destination", "projectId": "project-one",
        }))
        .unwrap();
    refused(&world, input);
}

#[test]
fn disabling_the_account_in_the_destination_project_invalidates_confirmation() {
    let world = World::new();
    let option = World::only_option(&world.here);
    let input = start(&world, &option["targets"][0]);
    world
        .there
        .peer()
        .call::<m::ServerUpdateSettings>(json!({ "patch": {
            "projectSettingsOverrides": { "project-one": {
                "providerInstances": { "devReplay": { "enabled": false } }
            } }
        }}))
        .unwrap();
    let changed = World::only_option(&world.here);
    assert_eq!(changed["targets"][0]["projectEnabled"], false, "{changed}");
    refused(&world, input);
    refused(&world, start(&world, &changed["targets"][0]));
}

#[test]
fn an_explicit_confirmation_is_kept_until_the_same_account_starts() {
    let world = World::new();
    let source = world.here.folders.path("project");
    let destination = world.there.folders.path("project");
    let primary = "https://forge.invalid:3080/Team/acme/app.git";
    git(&source, &["remote", "add", "forge", primary]);
    git(&source, &["config", "vanish.primaryRemote", "forge"]);
    git(&source, &["config", "vanish.mirrorRemote", "origin"]);

    // Sharing only the mirror cannot authorize a move, even with identical Git history.
    let target =
        json!({"threadId": "thread-one", "environmentId": world.id, "projectId": "project-one"});
    refused(&world, target);
    git(&destination, &["remote", "set-url", "origin", primary]);
    let option = World::only_option(&world.here);
    let target = &option["targets"][0];
    let input = start(&world, target);
    git(
        &destination,
        &[
            "remote",
            "set-url",
            "origin",
            "https://forge.invalid:3080/team/acme/app.git",
        ],
    );
    refused(&world, input.clone());
    git(&destination, &["remote", "set-url", "origin", primary]);
    let moving = world
        .here
        .peer()
        .call::<m::ThreadHandoffStart>(input)
        .unwrap();
    assert_eq!(&moving["target"], target);
    let departed = world.here.wait_for_state("departed");
    world.assert_arrived(&departed);
}
