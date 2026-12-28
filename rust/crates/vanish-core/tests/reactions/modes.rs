//! The permissions and the Build or Plan mode a message is sent with, while the chat's own change.

use serde_json::{Value, json};
use vanish_contracts::ThreadId;

use super::server::{Outcome, Server, Turn};

const LATER: &str = "And then this.";

fn modes(runtime: &str, interaction: &str) -> Value {
    json!({ "runtimeMode": runtime, "interactionMode": interaction })
}

/// What a turn really runs with.
fn ran(turn: &Turn) -> Value {
    json!({
        "runtimeMode": turn.input.runtime_policy.runtime_mode,
        "interactionMode": turn.input.runtime_policy.interaction_mode,
    })
}

async fn queue(server: &Server, thread: &ThreadId, text: &str, modes: &Value) -> Outcome {
    let mut fields = json!({ "dispatchMode": { "type": "queue_after_active" } });
    if !modes.is_null() {
        fields["modes"] = modes.clone();
    }
    server.write(thread, text, fields).await?;
    Ok(())
}

/// The user picks other modes for the chat.
async fn pick(server: &Server, thread: &ThreadId, picked: &Value) -> Outcome {
    server
        .send(json!({
            "type": "thread.runtime-mode.set", "threadId": thread,
            "runtimeMode": picked["runtimeMode"],
        }))
        .await?;
    server
        .send(json!({
            "type": "thread.interaction-mode.set", "threadId": thread,
            "interactionMode": picked["interactionMode"],
        }))
        .await?;
    Ok(())
}

/// A waiting message keeps what it was sent with. The chat's permissions can only lower it, and the
/// chat itself stays as the user left it.
#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_message_runs_with_its_own_modes() -> Outcome {
    let (full, asks) = ("full-access", "approval-required");
    for (sent, chat, expected) in [
        (
            modes(asks, "plan"),
            modes(full, "default"),
            modes(asks, "plan"),
        ),
        (
            modes(full, "default"),
            modes(full, "plan"),
            modes(full, "default"),
        ),
        (
            modes(full, "plan"),
            modes(asks, "default"),
            modes(asks, "plan"),
        ),
        // Of a client that does not send them.
        (Value::Null, modes(asks, "plan"), modes(asks, "plan")),
    ] {
        for restart in [false, true] {
            let mut server = Server::new(json!({})).await?;
            server.switch_modes_in_session();
            let (thread, turn) = server.working("modes").await?;
            queue(&server, &thread, LATER, &sent).await?;
            pick(&server, &thread, &chat).await?;
            if restart {
                server = server.crash().await.start().await?;
                server.settled().await;
                server
                    .send(json!({ "type": "queue.resume", "threadId": thread }))
                    .await?;
            } else {
                turn.complete().await;
            }
            let turn = loop {
                let turn = server.turn().await;
                if turn.text() == LATER {
                    break turn;
                }
                turn.complete().await;
            };
            assert_eq!(ran(&turn), expected, "sent with {sent}, restart {restart}");
            turn.complete().await;
            server.stays_quiet().await;
            let stored = server.stored().await;
            let now = stored.thread(&thread);
            assert_eq!(now["runtimeMode"], chat["runtimeMode"]);
            assert_eq!(now["interactionMode"], chat["interactionMode"]);
        }
    }
    Ok(())
}

/// The server ends before the agent took the turn. The message waits again, and what the user picks
/// for the chat until then gives it no more rights.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_the_agent_never_took_waits_with_its_modes() -> Outcome {
    let asks = modes("approval-required", "plan");
    let server = Server::new(json!({})).await?;
    let thread = server.create_thread("taken").await?;
    pick(&server, &thread, &asks).await?;
    // Held to the end: what the crash cuts off may run on for a moment, and would take the turn.
    let _held = server.hold_starts().await;
    server
        .write(&thread, LATER, json!({ "modes": asks }))
        .await?;
    server
        .until("the turn is written", |stored| {
            stored.statuses(&thread) == ["running"]
        })
        .await;
    let mut server = server.crash().await.start().await?;
    server.stays_quiet().await;
    pick(&server, &thread, &modes("full-access", "default")).await?;
    server
        .send(json!({ "type": "queue.resume", "threadId": thread }))
        .await?;
    let turn = server.turn().await;
    assert_eq!((turn.text(), ran(&turn)), (LATER, asks));
    turn.complete().await;
    server.stays_quiet().await;
    Ok(())
}

/// Moving a message changes nothing of it; editing it changes what the user changed.
#[tokio::test(flavor = "multi_thread")]
async fn a_moved_or_edited_message_keeps_its_modes() -> Outcome {
    let mut server = Server::new(json!({})).await?;
    let (thread, turn) = server.working("edited").await?;
    let (asks, full) = (
        modes("approval-required", "plan"),
        modes("full-access", "default"),
    );
    queue(&server, &thread, "First.", &full).await?;
    queue(&server, &thread, "Second.", &asks).await?;
    queue(&server, &thread, "Third.", &asks).await?;
    let runs: Vec<Value> = server.stored().await.runs;
    let id = |ordinal: usize| runs[ordinal]["id"].clone();
    server
        .send(json!({
            "type": "queued-run.reorder", "threadId": thread, "runId": id(2), "beforeRunId": id(1),
        }))
        .await?;
    let edit = json!({ "type": "queued-run.edit", "threadId": thread });
    let mut words = edit.clone();
    (words["runId"], words["text"]) = (id(2), json!("Second, in other words."));
    server.send(words).await?;
    let mut picked = edit;
    (picked["runId"], picked["text"], picked["modes"]) = (
        id(3),
        json!("Third."),
        modes("approval-required", "default"),
    );
    server.send(picked).await?;
    turn.complete().await;
    for (text, expected) in [
        ("Second, in other words.", asks),
        ("First.", full),
        ("Third.", modes("approval-required", "default")),
    ] {
        let turn = server.turn().await;
        assert_eq!((turn.text(), ran(&turn)), (text, expected));
        turn.complete().await;
    }
    server.stays_quiet().await;
    Ok(())
}

/// What goes on from a turn has no more rights than the turn had: after a restart, and when
/// something in the background wakes the agent. The user's next message is as the chat is.
#[tokio::test(flavor = "multi_thread")]
async fn what_follows_a_turn_keeps_its_modes() -> Outcome {
    let asks = modes("approval-required", "plan");
    let mut server = Server::new(json!({})).await?;
    let (thread, turn) = server.working("follows").await?;
    queue(&server, &thread, LATER, &asks).await?;
    turn.complete().await;
    let turn = server.turn().await;
    assert_eq!(turn.text(), LATER);
    server.settled().await;

    let mut server = server.stop().await?.start().await?;
    let turn = server.turn().await;
    assert_eq!(ran(&turn), asks, "after the restart");
    turn.go_on("A command finished.").await;
    turn.complete().await;
    let turn = server.turn().await;
    assert_eq!(ran(&turn), asks, "after background work");
    turn.complete().await;

    server.write(&thread, "Something else.", json!({})).await?;
    let turn = server.turn().await;
    assert_eq!(ran(&turn), modes("full-access", "default"));
    turn.complete().await;
    server.stays_quiet().await;
    Ok(())
}

/// A turn keeps the modes it began with, so a message that was to have fewer rights does not go
/// into it: it is the next turn.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_does_not_join_a_turn_with_more_rights() -> Outcome {
    let mut server = Server::new(json!({})).await?;
    let (thread, turn) = server.working("joins").await?;
    let same = modes("full-access", "default");
    let asks = modes("approval-required", "default");
    queue(&server, &thread, "Same.", &same).await?;
    queue(&server, &thread, "Other.", &asks).await?;
    let mode = json!({ "type": "steer_active", "targetRunId": turn.input.run_id });
    let fields = json!({ "dispatchMode": mode, "modes": modes("full-access", "plan") });
    server.write(&thread, "Planned.", fields).await?;
    server.settled().await;
    let runs = server.stored().await.runs;
    let now = |run: usize| {
        json!({
            "type": "queued-message.promote-to-steer", "threadId": thread,
            "queuedRunId": runs[run]["id"], "targetRunId": runs[0]["id"],
        })
    };
    server.send(now(2)).await?;
    let refused = format!("{:?}", server.send(now(2)).await.unwrap_err());
    assert!(refused.contains("other permissions"), "{refused}");
    server.send(now(1)).await?;
    let steer = server.steer().await;
    assert_eq!(steer.text(), "Same.");
    steer.read().await;
    server.settled().await;
    turn.complete().await;
    for (text, expected) in [("Other.", asks), ("Planned.", modes("full-access", "plan"))] {
        let turn = server.turn().await;
        assert_eq!((turn.text(), ran(&turn)), (text, expected));
        turn.complete().await;
    }
    server.stays_quiet().await;
    Ok(())
}
