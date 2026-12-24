//! Turns the server starts by itself: an agent that goes on after background work, and work a
//! restart cut off.

use std::time::Duration;

use serde_json::json;

use super::server::{Call, Outcome, Server};

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_goes_on_after_background_work() -> Outcome {
    for restart in [false, true] {
        let mut server = Server::new(json!({})).await?;
        let (thread, turn) = server.working("background").await?;
        turn.complete().await;
        server.stays_quiet().await;
        if restart {
            server.stop_executing();
        }
        turn.go_on("The build finished.").await;
        server
            .until("the request is stored", |stored| {
                stored.sent(&thread).len() == 2
            })
            .await;
        if restart {
            server = server.crash().await.start().await?;
        }
        let next = server.turn().await;
        assert_eq!(next.thread_id(), &thread);
        assert!(
            next.text().contains("The build finished."),
            "{}",
            next.text()
        );
        next.complete().await;
        server.stays_quiet().await;
        let mut server = server.crash().await.start().await?;
        server.stays_quiet().await;
    }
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
/// tried again after a pause, a few times.
#[tokio::test(flavor = "multi_thread")]
async fn a_continuation_that_never_started_is_tried_again() -> Outcome {
    for restart in [false, true] {
        let mut server = Server::new(json!({})).await?;
        let (thread, _) = server.working("cut").await?;
        server.settled().await;
        let mut server = server.crash().await.start().await?;
        let mut tries = 0;
        loop {
            let turn = server.turn().await;
            assert_eq!(turn.thread_id(), &thread);
            tries += 1;
            assert!(tries < 10, "never gives up");
            server.settled().await;
            if restart {
                server.stop_reacting();
            }
            turn.drop_prompt().await;
            server.settled().await;
            // Nothing starts before the pause is over, also after a restart.
            server = server.crash().await.start().await?;
            server.stays_quiet().await;
            let owed = server
                .read(|conn| {
                    Ok(conn.query_row(
                        "SELECT count(*) FROM outbox WHERE type = 'provider-runtime.continue'
                           AND status = 'pending'",
                        [],
                        |row| row.get::<_, i64>(0),
                    )?)
                })
                .await;
            if owed == 0 {
                break;
            }
            let disk = server.crash().await;
            disk.skip(Duration::from_secs(4 * 60));
            server = disk.start().await?;
        }
        assert_eq!(tries, 3, "the first one and two more");
    }
    Ok(())
}
