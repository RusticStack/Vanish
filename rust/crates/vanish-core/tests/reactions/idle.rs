//! What happens to a thread nobody writes to: its conversation is put away or made smaller.

use std::time::Duration;

use serde_json::json;

use super::server::{Call, Outcome, Server};

/// The provider's own programs list a task like any conversation of the user.
#[tokio::test(flavor = "multi_thread")]
async fn a_finished_task_is_archived_once_its_parent_has_the_result() -> Outcome {
    let mut server = Server::new(json!({})).await?;
    server.share_process(Duration::from_secs(1));
    server.take_no_steers();
    let (parent, parent_turn) = server.working("parent").await?;
    let child_turn = server
        .delegate(&parent_turn, "Review it.", "always")
        .await?;
    let child = child_turn.thread_id().clone();
    child_turn.say("Looks good.").await;
    child_turn.complete().await;
    // The parent hears of the result after its turn, and works on.
    server.settled().await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(server.calls(), []);

    parent_turn.complete().await;
    let wake = server.turn().await;
    assert_eq!(wake.thread_id(), &parent);
    wake.complete().await;
    server.stays_quiet().await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    let mut calls = server.calls();
    calls.sort_by_key(|call| matches!(call, Call::Close(_)));
    // On a busy computer the parent's conversation may close once more, before the wake.
    calls.dedup();
    assert_eq!(calls, [Call::Archive(child), Call::Close(parent)]);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_idle_thread_compacts_once_before_its_cache_expires() -> Outcome {
    let chosen = json!({ "idleCompaction": "beforeCacheExpires" });
    for (settings, tokens, limited) in [
        (json!({}), 250_000, false),
        (chosen.clone(), 150_000, false),
        (chosen.clone(), 250_000, true),
        (chosen, 250_000, false),
    ] {
        let compacts = settings != json!({}) && tokens > 200_000 && !limited;
        let mut server = Server::new(settings).await?;
        let (_, turn) = server.working("chat").await?;
        if limited {
            // Another chat of the account met its limit.
            let (_, other) = server.working("other").await?;
            let reset = server.in_time(Duration::from_hours(3));
            other.reach_limit(Some(reset)).await;
        }
        turn.fill_context(tokens, server.in_time(Duration::from_mins(60)))
            .await;
        turn.complete().await;
        server.stays_quiet().await;
        server.skip(Duration::from_mins(57));
        server.stays_quiet().await;
        server.skip(Duration::from_mins(2));
        if compacts {
            let compaction = server.turn().await;
            assert_eq!(compaction.text(), "/compact");
            compaction
                .fill_context(tokens, server.in_time(Duration::from_mins(60)))
                .await;
            compaction.complete().await;
            server.stays_quiet().await;
            server.skip(Duration::from_mins(59));
        }
        server.stays_quiet().await;
        let mut server = server.crash().await.start().await?;
        server.stays_quiet().await;
        server.skip(Duration::from_mins(59));
        server.stays_quiet().await;
    }
    Ok(())
}

/// A restart cuts the compaction of an idle thread. It is done again only where the user's message
/// waits for it.
#[tokio::test(flavor = "multi_thread")]
async fn a_cut_compaction_of_an_idle_thread_comes_again_for_a_message() -> Outcome {
    for waits in [true, false] {
        let settings = json!({ "idleCompaction": "beforeCacheExpires" });
        let mut server = Server::new(settings).await?;
        let (thread, turn) = server.working("chat").await?;
        turn.fill_context(250_000, server.in_time(Duration::from_mins(60)))
            .await;
        turn.complete().await;
        server.stays_quiet().await;
        server.skip(Duration::from_mins(59));
        assert_eq!(server.turn().await.text(), "/compact");
        if waits {
            server.write(&thread, "Go on.", json!({})).await?;
        }
        server.settled().await;
        let mut server = server.crash().await.start().await?;
        if waits {
            let compaction = server.turn().await;
            assert_eq!(compaction.text(), "/compact");
            compaction.complete().await;
            let next = server.turn().await;
            assert_eq!(next.text(), "Go on.");
            next.fill_context(1_000, server.in_time(Duration::from_mins(60)))
                .await;
            next.complete().await;
        }
        server.stays_quiet().await;
    }
    Ok(())
}
