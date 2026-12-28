//! Messages written while the agent works: none is lost and none is given twice, whichever way the
//! turn or the server ends.

use serde_json::json;

use super::server::{Outcome, Server, Turn};

const STEER: &str = "Use the other file.";

/// Writes to the agent while it works.
async fn steer(server: &Server, turn: &Turn, text: &str) -> Outcome {
    let mode = json!({ "type": "steer_active", "targetRunId": turn.input.run_id });
    server
        .write(turn.thread_id(), text, json!({ "dispatchMode": mode }))
        .await?;
    Ok(())
}

/// The turn ends before the agent read the steer: it becomes the next turn.
#[tokio::test(flavor = "multi_thread")]
async fn an_unread_steer_becomes_the_next_turn() -> Outcome {
    for restart in [false, true] {
        let mut server = Server::new(json!({})).await?;
        let (thread, turn) = server.working("steered").await?;
        steer(&server, &turn, "Be quick.").await?;
        server.steer().await.read().await;
        steer(&server, &turn, STEER).await?;
        assert_eq!(server.steer().await.text(), STEER);
        server.settled().await;
        if restart {
            server.stop_reacting();
        }
        turn.complete().await;
        if restart {
            server.settled().await;
            server = server.crash().await.start().await?;
        }
        let next = server.turn().await;
        assert_eq!((next.thread_id(), next.text()), (&thread, STEER));
        next.complete().await;
        server.stays_quiet().await;
        let mut server = server.crash().await.start().await?;
        server.stays_quiet().await;
    }
    Ok(())
}

/// Written before the agent took the turn: it goes to that turn once it runs.
#[tokio::test(flavor = "multi_thread")]
async fn a_steer_waits_for_its_turn_to_run() -> Outcome {
    let mut server = Server::new(json!({})).await?;
    let thread = server.create_thread("starting").await?;
    let held = server.hold_starts().await;
    server.write(&thread, "Do the work.", json!({})).await?;
    let stored = server
        .until("the run starts", |stored| {
            matches!(stored.statuses(&thread)[..], ["starting" | "running"])
        })
        .await;
    let mode = json!({ "type": "steer_active", "targetRunId": stored.runs[0]["id"] });
    server
        .write(&thread, STEER, json!({ "dispatchMode": mode }))
        .await?;
    server.settled().await;
    drop(held);
    let turn = server.turn().await;
    let steer = server.steer().await;
    assert_eq!(steer.text(), STEER);
    steer.read().await;
    server.settled().await;
    turn.complete().await;
    server.stays_quiet().await;
    Ok(())
}

/// The server ends before the agent took the turn the steer is for. After a crash the user looks at
/// what never reached the agent; their next message starts, and lets the rest follow in its order.
#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_steer_survives_a_restart() -> Outcome {
    let server = Server::new(json!({})).await?;
    let thread = server.create_thread("starting").await?;
    // Held to the end: what the crash cuts off may run on for a moment, and would take the turn.
    let _held = server.hold_starts().await;
    server.write(&thread, "Do the work.", json!({})).await?;
    let stored = server
        .until("the run starts", |stored| {
            matches!(stored.statuses(&thread)[..], ["starting" | "running"])
        })
        .await;
    let mode = json!({ "type": "steer_active", "targetRunId": stored.runs[0]["id"] });
    server
        .write(&thread, STEER, json!({ "dispatchMode": mode }))
        .await?;
    server.settled().await;
    let mut server = server.crash().await.start().await?;
    server.stays_quiet().await;
    let stored = server.stored().await;
    assert_eq!(stored.statuses(&thread), ["queued", "queued"]);
    server.write(&thread, "Go on.", json!({})).await?;
    let mut given = Vec::new();
    while given.len() < 3 {
        let turn = server.turn().await;
        given.push(turn.text().to_owned());
        server.settled().await;
        // It may go into the turn it was written for, or be the next one.
        while let Some(steer) = server.steer_that_came() {
            given.push(steer.text().to_owned());
            steer.read().await;
            server.settled().await;
        }
        turn.complete().await;
    }
    server.stays_quiet().await;
    assert_eq!(given, ["Go on.", "Do the work.", STEER]);
    Ok(())
}

/// A Stop holds the queue for the user to look at. Nobody looks at what an agent queued, so the
/// next completed run lets that go; the user's own message stays held.
#[tokio::test(flavor = "multi_thread")]
async fn a_completed_run_releases_held_messages_of_agents() -> Outcome {
    for restart in [false, true] {
        let mut server = Server::new(json!({})).await?;
        let (thread, _) = server.working("held").await?;
        let queue = json!({ "type": "queue_after_active" });
        for (text, author) in [("From an agent.", "agent"), ("From the user.", "user")] {
            let fields = json!({ "dispatchMode": queue, "createdBy": author });
            server.write(&thread, text, fields).await?;
        }
        server
            .send(json!({ "type": "thread.stop", "threadId": thread }))
            .await?;
        server.stays_quiet().await;
        assert_eq!(
            server.stored().await.statuses(&thread),
            ["interrupted", "queued", "queued"]
        );

        // The user's own message would let the whole queue go: they looked at it.
        let by_agent = json!({ "createdBy": "agent", "creationSource": "mcp" });
        server.write(&thread, "Something else.", by_agent).await?;
        let turn = server.turn().await;
        assert!(turn.text().ends_with("Something else."), "{}", turn.text());
        if restart {
            server.stop_reacting();
        }
        turn.complete().await;
        if restart {
            server.settled().await;
            server = server.crash().await.start().await?;
        }
        let released = server.turn().await;
        let text = released.text();
        assert!(text.ends_with("From an agent."), "{text}");
        released.complete().await;
        server.stays_quiet().await;
        let queued = server.stored().await;
        let queued: Vec<_> = queued
            .runs
            .iter()
            .filter(|run| run["status"] == "queued")
            .collect();
        assert_eq!(queued.len(), 1, "the user's message waits");
        assert_eq!(queued[0]["queueHeld"], true);
    }
    Ok(())
}
