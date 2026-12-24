//! A turn stopped by its account's usage limit goes on by itself once the limit resets, when the
//! user turned that on: at the reset and never before, once, and on the account that reached it.
//! Mirrors `UsageLimitRecoveryWorker.test.ts` over the whole core.

use std::time::Duration;

use serde_json::{Value, json};
use vanish_contracts::{DateTimeUtc, ThreadId};

use super::server::{ACCOUNT, Call, OTHER_ACCOUNT, Outcome, Server};

const MINUTE: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_secs(60 * 60);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const WORK: &str = "Do the work.";
const GO_ON: &str = "Continue where you left off.";

fn resuming() -> Value {
    json!({ "autoResumeLimitedThreads": true })
}

/// Waits until the thread holds the reset it waits for.
async fn armed(server: &Server, thread: &ThreadId, reset: DateTimeUtc) {
    let reset = json!(reset);
    server
        .until("the recovery is armed", |stored| {
            stored.thread(thread)["limitRecovery"]["resetAt"] == reset
        })
        .await;
}

/// A thread whose first turn reached the limit, waiting for the reset in an hour.
async fn limited(server: &mut Server, name: &str) -> (ThreadId, DateTimeUtc) {
    let (thread, turn) = server.working(name).await.expect("a working thread");
    let reset = server.in_time(HOUR);
    turn.reach_limit(Some(reset)).await;
    armed(server, &thread, reset).await;
    (thread, reset)
}

#[tokio::test(flavor = "multi_thread")]
async fn goes_on_at_the_reset_once() -> Outcome {
    let mut server = Server::new(resuming()).await?;
    let (thread, reset) = limited(&mut server, "limited").await;
    server.stays_quiet().await;
    server.skip(59 * MINUTE);
    server.stays_quiet().await;

    server.skip(MINUTE);
    let turn = server.turn().await;
    assert!(server.now() >= reset);
    assert_eq!(turn.thread_id(), &thread);
    assert_eq!(turn.text(), GO_ON);
    assert_eq!(turn.instance_id.as_str(), ACCOUNT);
    server.skip(HOUR);
    server.stays_quiet().await;
    turn.complete().await;
    server.skip(DAY);
    server.stays_quiet().await;

    let mut server = server.stop().await?.start().await?;
    server.skip(DAY);
    server.stays_quiet().await;
    assert_eq!(server.stored().await.sent(&thread), [WORK, GO_ON]);
    let limits = server
        .calls()
        .into_iter()
        .filter(|call| matches!(call, Call::Limit(_)));
    assert_eq!(limits.count(), 1, "the account hears of the limit once");
    Ok(())
}

/// The timer itself, on the real clock.
#[tokio::test(flavor = "multi_thread")]
async fn wakes_by_itself_and_not_early() -> Outcome {
    let mut server = Server::new(resuming()).await?;
    let (thread, turn) = server.working("limited").await?;
    let reset = server.in_time(Duration::from_secs(4));
    turn.reach_limit(Some(reset)).await;
    armed(&server, &thread, reset).await;
    let turn = server.turn().await;
    assert!(server.now() >= reset, "started before the reset");
    assert_eq!(turn.text(), GO_ON);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reset_while_the_server_is_off_is_made_up_for() -> Outcome {
    let mut server = Server::new(resuming()).await?;
    let (thread, _) = limited(&mut server, "limited").await;

    // A restart before the reset starts nothing.
    let mut server = server.stop().await?.start().await?;
    server.stays_quiet().await;
    let disk = server.crash().await;
    disk.skip(2 * HOUR);

    let mut server = disk.start().await?;
    let turn = server.turn().await;
    assert_eq!((turn.thread_id(), turn.text()), (&thread, GO_ON));
    turn.complete().await;
    server.stays_quiet().await;
    let mut server = server.crash().await.start().await?;
    server.stays_quiet().await;
    assert_eq!(server.stored().await.sent(&thread), [WORK, GO_ON]);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn without_the_setting_nothing_starts() -> Outcome {
    let mut server = Server::new(json!({})).await?;
    let (old, turn) = server.working("old").await?;
    turn.reach_limit(Some(server.in_time(HOUR))).await;
    server.skip(2 * HOUR);
    server.stays_quiet().await;
    let mut server = server.stop().await?.start().await?;
    server.skip(2 * DAY);
    server.stays_quiet().await;
    assert_eq!(server.stored().await.sent(&old), [WORK]);

    // Turned on, it takes up what just stopped, and leaves what stopped days ago alone.
    let (recent, turn) = server.working("recent").await?;
    turn.reach_limit(Some(server.in_time(HOUR))).await;
    server.stays_quiet().await;
    server.change_settings(&resuming())?;
    server.stays_quiet().await;
    server.skip(HOUR);
    let turn = server.turn().await;
    assert_eq!((turn.thread_id(), turn.text()), (&recent, GO_ON));
    turn.complete().await;
    server.stays_quiet().await;
    assert_eq!(server.stored().await.sent(&old), [WORK]);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_moved_to_another_account_is_left_alone() -> Outcome {
    let mut server = Server::new(resuming()).await?;
    let (moved, _) = limited(&mut server, "moved").await;
    server
        .send(json!({
            "type": "provider.switch", "threadId": moved,
            "modelSelection": { "instanceId": OTHER_ACCOUNT, "model": "claude-sonnet-4-6" },
        }))
        .await?;
    server.skip(HOUR);
    server.stays_quiet().await;
    let mut server = server.stop().await?.start().await?;
    server.stays_quiet().await;
    assert_eq!(server.stored().await.sent(&moved), [WORK]);

    // The user's own message goes to the account they chose, and nothing follows it.
    server.write(&moved, "Go on here.", json!({})).await?;
    let turn = server.turn().await;
    assert_eq!(turn.instance_id.as_str(), OTHER_ACCOUNT);
    turn.complete().await;
    server.skip(HOUR);
    server.stays_quiet().await;
    assert_eq!(server.stored().await.sent(&moved), [WORK, "Go on here."]);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_ends_the_recovery() -> Outcome {
    let mut server = Server::new(resuming()).await?;
    let (after, _) = limited(&mut server, "after").await;
    server
        .send(json!({ "type": "thread.stop", "threadId": after }))
        .await?;

    // The limit is reported by the turn that is being stopped.
    let (during, turn) = server.working("during").await?;
    turn.reach_limit_when_stopped(server.in_time(HOUR));
    server
        .send(json!({ "type": "thread.stop", "threadId": during }))
        .await?;
    server.stays_quiet().await;

    server.skip(2 * HOUR);
    server.stays_quiet().await;
    let mut server = server.stop().await?.start().await?;
    server.stays_quiet().await;
    let stored = server.stored().await;
    assert_eq!(stored.sent(&after), [WORK]);
    assert_eq!(stored.sent(&during), [WORK]);
    Ok(())
}

/// A continuation that meets the limit again is not repeated at once, and not for ever.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_continuation_waits_and_gives_up() -> Outcome {
    let mut server = Server::new(resuming()).await?;
    let (thread, _) = limited(&mut server, "limited").await;
    server.skip(HOUR);
    for pause in [2 * MINUTE, 5 * MINUTE, 15 * MINUTE] {
        server.turn().await.reach_limit(None).await;
        // The reaction rests a little after everything it does.
        for _ in 0..2 {
            server.settled().await;
            server.skip(MINUTE / 6);
        }
        server.settled().await;
        server.skip(pause - MINUTE);
        server.stays_quiet().await;
        server.skip(MINUTE);
    }
    server.turn().await.reach_limit(None).await;
    for _ in 0..2 {
        server.skip(DAY);
        server.stays_quiet().await;
    }
    let again = [WORK, GO_ON, GO_ON, GO_ON, GO_ON];
    assert_eq!(server.stored().await.sent(&thread), again);
    Ok(())
}

/// The reaction decided to go on, and before its command came the user put the thread away.
#[tokio::test(flavor = "multi_thread")]
async fn a_continuation_that_came_at_the_wrong_time_is_asked_for_again() -> Outcome {
    let mut server = Server::new(resuming()).await?;
    let (thread, reset) = limited(&mut server, "limited").await;
    let recovery = server.stored().await.thread(&thread)["limitRecovery"].clone();
    let run = recovery["runId"].as_str().expect("a run").to_owned();
    let request = recovery["requestId"]
        .as_str()
        .unwrap_or("legacy")
        .to_owned();
    let id = format!(
        "limit-resume:{}:{run}:{}:{request}",
        thread.as_str(),
        reset.epoch_millis()
    );
    let mut command = json!({
        "type": "message.dispatch", "commandId": id, "messageId": id, "threadId": thread,
        "usageLimitContinuationOfRunId": run, "text": GO_ON, "attachments": [],
        "dispatchMode": { "type": "start_immediately" }, "createdBy": "agent",
        "creationSource": "server",
    });
    if !recovery["requestId"].is_null() {
        command["usageLimitRecoveryRequestId"] = recovery["requestId"].clone();
    }

    server
        .send(json!({ "type": "thread.archive", "threadId": thread }))
        .await?;
    server.skip(HOUR);
    let _ = server.send(command.clone()).await;
    let _ = server.send(command.clone()).await;
    server.stays_quiet().await;
    server
        .send(json!({ "type": "thread.unarchive", "threadId": thread }))
        .await?;
    server.reactors.settings_changed();
    let turn = server.turn().await;
    assert_eq!(turn.text(), GO_ON);
    let _ = server.send(command).await;
    turn.complete().await;
    server.stays_quiet().await;
    assert_eq!(server.stored().await.sent(&thread), [WORK, GO_ON]);
    Ok(())
}

/// The parent hears of the limit as of any failure; the task goes on by itself like any thread.
#[tokio::test(flavor = "multi_thread")]
async fn a_delegated_task_goes_on_unless_it_was_cancelled() -> Outcome {
    let mut server = Server::new(resuming()).await?;
    let (_, parent_turn) = server.working("parent").await?;
    // Both work before the first limit: from then on no task starts on this account.
    let kept = server.delegate(&parent_turn, "kept", "always").await?;
    let cancelled = server.delegate(&parent_turn, "cancelled", "always").await?;
    let mut children = Vec::new();
    for turn in [kept, cancelled] {
        let child = turn.thread_id().clone();
        let reset = server.in_time(HOUR);
        turn.reach_limit(Some(reset)).await;
        armed(&server, &child, reset).await;
        let told = server.steer().await;
        assert!(told.text().contains("hit your limit"), "{}", told.text());
        told.read().await;
        children.push(child);
    }
    server
        .send(json!({ "type": "thread.stop", "threadId": children[1] }))
        .await?;
    server.stays_quiet().await;
    server.skip(HOUR);
    let turn = server.turn().await;
    assert_eq!((turn.thread_id(), turn.text()), (&children[0], GO_ON));
    server.stays_quiet().await;
    let stored = server.stored().await;
    assert_eq!(stored.sent(&children[0]), ["kept", GO_ON]);
    assert_eq!(stored.sent(&children[1]), ["cancelled"]);
    Ok(())
}
