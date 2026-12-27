//! A waiting message that the user edits is not sent with its old text.

use std::time::Duration;

use serde_json::json;
use vanish_contracts::{EditedMessage, RunId, ThreadId};

use super::server::{Failed, Outcome, Server, Turn};

const MINUTE: Duration = Duration::from_mins(1);

/// A chat that works, with two messages that wait.
async fn queued(server: &mut Server) -> Failed<(ThreadId, Turn, [EditedMessage; 2])> {
    let (thread, turn) = server.working("chat").await?;
    for text in ["First.", "Second."] {
        let queue = json!({ "dispatchMode": { "type": "queue_after_active" } });
        server.write(&thread, text, queue).await?;
    }
    let stored = server.stored().await;
    let waiting = [1, 2].map(|at: usize| EditedMessage {
        thread_id: thread.clone(),
        run_id: RunId::new(stored.runs[at]["id"].as_str().unwrap()).unwrap(),
    });
    Ok((thread, turn, waiting))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_waits_until_nobody_edits_it() -> Outcome {
    let mut server = Server::new(json!({})).await?;
    let (thread, turn, [first, second]) = queued(&mut server).await?;
    for window in ["desktop", "phone"] {
        let edited = vec![first.clone()];
        server.dispatcher.edited_messages(window, edited).await;
    }
    turn.complete().await;
    server.stays_quiet().await;

    // The user can still send any of them now.
    let start = json!({ "type": "queued-run.start", "threadId": thread, "runId": second.run_id });
    server.send(start).await?;
    let turn = server.turn().await;
    assert_eq!(turn.text(), "Second.");
    turn.complete().await;
    server.stays_quiet().await;

    let edit = json!({
        "type": "queued-run.edit", "threadId": thread, "runId": first.run_id,
        "text": "First, but better.", "attachments": [],
    });
    server.send(edit).await?;
    server.dispatcher.edited_messages("phone", Vec::new()).await;
    server.stays_quiet().await;
    server
        .dispatcher
        .edited_messages("desktop", Vec::new())
        .await;
    let turn = server.turn().await;
    assert_eq!(turn.text(), "First, but better.");
    turn.complete().await;
    server.stays_quiet().await;
    Ok(())
}

/// The app was killed, or its connection broke and comes back.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_waits_a_moment_for_a_window_that_is_gone() -> Outcome {
    let mut server = Server::new(json!({})).await?;
    let (_, turn, [first, _]) = queued(&mut server).await?;
    let edited = vec![first];
    server
        .dispatcher
        .edited_messages("before", edited.clone())
        .await;
    turn.complete().await;
    server.dispatcher.window_gone("before");
    server.skip(MINUTE);
    server.stays_quiet().await;
    server.dispatcher.edited_messages("after", edited).await;
    server.skip(10 * MINUTE);
    server.stays_quiet().await;

    server.dispatcher.window_gone("after");
    server.skip(MINUTE);
    server.stays_quiet().await;
    server.skip(MINUTE);
    for text in ["First.", "Second."] {
        let turn = server.turn().await;
        assert_eq!(turn.text(), text);
        turn.complete().await;
    }
    server.stays_quiet().await;
    Ok(())
}

/// Also a message that was to go into a turn as soon as that runs.
#[tokio::test(flavor = "multi_thread")]
async fn a_steer_that_is_edited_becomes_the_next_turn() -> Outcome {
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
    let steer = json!({ "dispatchMode": mode });
    server.write(&thread, "Use the other file.", steer).await?;
    let run_id = server.stored().await.runs[1]["id"].clone();
    let edited = vec![EditedMessage {
        thread_id: thread,
        run_id: serde_json::from_value(run_id)?,
    }];
    server.dispatcher.edited_messages("desktop", edited).await;
    drop(held);
    let turn = server.turn().await;
    server.settled().await;
    assert!(server.steer_that_came().is_none());
    turn.complete().await;
    server.stays_quiet().await;
    server.dispatcher.window_gone("desktop");
    server.skip(2 * MINUTE);
    let next = server.turn().await;
    assert_eq!(next.text(), "Use the other file.");
    next.complete().await;
    server.stays_quiet().await;
    Ok(())
}
