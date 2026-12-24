//! Delegated tasks across threads: results, questions and stops reach the other side once, live
//! and when the server ended in between.

use serde_json::json;

use super::server::{Call, Outcome, Server};

#[tokio::test(flavor = "multi_thread")]
async fn a_finished_task_wakes_its_parent_and_lets_its_process_go() -> Outcome {
    for restart in [false, true] {
        let mut server = Server::new(json!({})).await?;
        let (parent, parent_turn) = server.working("parent").await?;
        let child_turn = server
            .delegate(&parent_turn, "Review it.", "always")
            .await?;
        let child = child_turn.thread_id().clone();
        parent_turn.complete().await;
        server.stays_quiet().await;
        if restart {
            server.stop_reacting();
        }
        child_turn.say("Looks good.").await;
        child_turn.complete().await;
        if restart {
            server.settled().await;
            server = server.crash().await.start().await?;
        }
        let wake = server.turn().await;
        assert_eq!(wake.thread_id(), &parent);
        wake.complete().await;
        server.stays_quiet().await;
        if !restart {
            let closed: Vec<_> = server
                .calls()
                .into_iter()
                .filter(|call| matches!(call, Call::Close(_)))
                .collect();
            assert_eq!(closed, [Call::Close(child)], "only the finished delegate");
        }
        let mut server = server.crash().await.start().await?;
        server.stays_quiet().await;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tasks_question_reaches_its_parent_once() -> Outcome {
    for (live, restart) in [(true, false), (false, false), (false, true)] {
        let mut server = Server::new(json!({})).await?;
        let (parent, parent_turn) = server.working("parent").await?;
        let child_turn = server
            .delegate(&parent_turn, "Review it.", "always")
            .await?;
        parent_turn.complete().await;
        server.stays_quiet().await;
        if restart {
            server.stop_reacting();
        }
        let question = child_turn.ask("colour", live).await;
        let mut child_turn = child_turn;
        if restart {
            server.settled().await;
            server = server.crash().await.start().await?;
            // The cut-off task goes on too.
            child_turn = server.turn_on(&child_turn.thread_id().clone()).await;
        }
        let told = server.turn_on(&parent).await;
        assert!(told.text().contains(&question), "{}", told.text());
        told.complete().await;
        server.stays_quiet().await;
        child_turn.complete().await;
        server.settled().await;
    }
    Ok(())
}

/// The parent still works when its task asks, and the user answers before it stops.
#[tokio::test(flavor = "multi_thread")]
async fn an_answered_question_no_longer_wakes_the_parent() -> Outcome {
    let mut server = Server::new(json!({})).await?;
    // Otherwise the parent would hear of the question at once.
    server.take_no_steers();
    let (parent, parent_turn) = server.working("parent").await?;
    let child_turn = server
        .delegate(&parent_turn, "Review it.", "always")
        .await?;
    let question = child_turn.ask("colour", true).await;
    server
        .until("the wake is queued", |stored| {
            stored.statuses(&parent) == ["running", "queued"]
        })
        .await;
    server
        .send(json!({
            "type": "runtime-request.respond", "threadId": child_turn.thread_id(),
            "requestId": question, "answers": { "colour": "Blue" },
        }))
        .await?;
    server
        .until("the wake is withdrawn", |stored| {
            stored.statuses(&parent) == ["running", "cancelled"]
        })
        .await;
    parent_turn.complete().await;
    server.stays_quiet().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_reaches_the_tasks_below() -> Outcome {
    for restart in [false, true] {
        let mut server = Server::new(json!({})).await?;
        let (parent, parent_turn) = server.working("parent").await?;
        let child_turn = server
            .delegate(&parent_turn, "Review it.", "always")
            .await?;
        let child = child_turn.thread_id().clone();
        let below_turn = server.delegate(&child_turn, "Read it.", "always").await?;
        let below = below_turn.thread_id().clone();
        server.settled().await;
        if restart {
            server.stop_executing();
        }
        server
            .send(json!({ "type": "thread.stop", "threadId": parent }))
            .await?;
        if restart {
            server = server.crash().await.start().await?;
        }
        server.settled().await;
        let stored = server.stored().await;
        for thread in [&parent, &child, &below] {
            let statuses = stored.statuses(thread);
            // A restart looks for a Stop one level up, so the lowest task may go on for a moment.
            let runs = if restart && *thread == below { 2 } else { 1 };
            assert!(
                statuses.len() <= runs
                    && statuses
                        .iter()
                        .all(|status| matches!(*status, "interrupted" | "cancelled")),
                "{thread}: {statuses:?}"
            );
        }
        let mut server = server.crash().await.start().await?;
        server.stays_quiet().await;
    }
    Ok(())
}

/// The server ends while a task works: the task goes on, and its parent hears of it once.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_cut_off_by_a_restart_goes_on_and_reports() -> Outcome {
    let mut server = Server::new(json!({})).await?;
    let (parent, parent_turn) = server.working("parent").await?;
    let child_turn = server
        .delegate(&parent_turn, "Review it.", "always")
        .await?;
    let child = child_turn.thread_id().clone();
    parent_turn.complete().await;
    server.stays_quiet().await;

    let mut server = server.crash().await.start().await?;
    let again = server.turn().await;
    assert_eq!(again.thread_id(), &child);
    server.stays_quiet().await;
    again.say("Looks good.").await;
    again.complete().await;
    let wake = server.turn().await;
    assert_eq!(wake.thread_id(), &parent);
    wake.complete().await;
    server.stays_quiet().await;
    let mut server = server.crash().await.start().await?;
    server.stays_quiet().await;
    Ok(())
}
