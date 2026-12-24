//! Turns the server starts by itself: an agent that goes on after background work, and work a
//! restart cut off.

use std::time::Duration;

use serde_json::json;

use super::server::{Call, Outcome, Server};

const HALF_MINUTE: Duration = Duration::from_secs(30);

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_goes_on_after_background_work() -> Outcome {
    let mut server = Server::new(json!({})).await?;
    let (thread, turn) = server.working("background").await?;
    turn.complete().await;
    server.stays_quiet().await;
    turn.go_on("The build finished.").await;
    let next = server.turn().await;
    assert_eq!(next.thread_id(), &thread);
    let text = next.text();
    assert!(text.contains("The build finished."), "{text}");
    next.complete().await;
    server.stays_quiet().await;
    let mut server = server.crash().await.start().await?;
    server.stays_quiet().await;
    Ok(())
}

/// The process that had the news is gone, so a turn about them starts nothing after a restart.
#[tokio::test(flavor = "multi_thread")]
async fn news_that_a_restart_overtook_start_nothing() -> Outcome {
    let mut server = Server::new(json!({})).await?;
    let (thread, turn) = server.working("background").await?;
    turn.complete().await;
    server.stays_quiet().await;
    server.stop_executing();
    turn.go_on("The build finished.").await;
    server
        .until("the request is stored", |stored| {
            stored.sent(&thread).len() == 2
        })
        .await;
    let mut server = server.crash().await.start().await?;
    server.stays_quiet().await;
    let stored = server.stored().await;
    assert_eq!(stored.statuses(&thread), ["completed", "cancelled"]);
    Ok(())
}

/// Nobody wants the turn any more: the session is told, so that it drops what it holds.
#[tokio::test(flavor = "multi_thread")]
async fn an_archived_thread_does_not_go_on() -> Outcome {
    let mut server = Server::new(json!({})).await?;
    let (thread, turn) = server.working("background").await?;
    turn.complete().await;
    server.stays_quiet().await;
    server
        .send(json!({ "type": "thread.archive", "threadId": thread }))
        .await?;
    turn.go_on("The build finished.").await;
    server.stays_quiet().await;
    assert_eq!(server.stored().await.sent(&thread).len(), 1);
    // The archive may already have closed the session, and with it what it held.
    let gone = [
        Call::ReleaseContinuation(thread.clone()),
        Call::Close(thread),
    ];
    assert!(server.calls().iter().any(|call| gone.contains(call)));
    Ok(())
}

/// A restart cut the turn, and its continuation failed before the agent took the prompt: it is
/// tried again after a pause, twice.
#[tokio::test(flavor = "multi_thread")]
async fn a_continuation_that_never_started_is_tried_again() -> Outcome {
    for restart in [false, true] {
        let mut server = Server::new(json!({})).await?;
        let (thread, _) = server.working("cut").await?;
        server.settled().await;
        let mut server = server.crash().await.start().await?;
        for pause in [Duration::from_mins(1), Duration::from_mins(3)] {
            let turn = server.turn().await;
            assert_eq!(turn.thread_id(), &thread);
            server.settled().await;
            if restart {
                server.stop_reacting();
            }
            turn.drop_prompt().await;
            server.settled().await;
            if restart {
                server = server.crash().await.start().await?;
                server.settled().await;
            }
            for (time, over) in [(pause - HALF_MINUTE, false), (HALF_MINUTE, true)] {
                let disk = server.crash().await;
                disk.skip(time);
                server = disk.start().await?;
                if !over {
                    server.stays_quiet().await;
                }
            }
        }
        server.turn().await.drop_prompt().await;
        server.settled().await;
        let disk = server.crash().await;
        disk.skip(Duration::from_hours(1));
        let mut server = disk.start().await?;
        server.stays_quiet().await;
    }
    Ok(())
}
