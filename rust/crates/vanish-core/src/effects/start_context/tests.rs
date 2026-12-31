use std::cell::Cell;

use rusqlite::trace::{TraceEvent, TraceEventCodes};
use vanish_contracts::{
    OrchestrationV2ContextHandoffDelivery, OrchestrationV2ContextHandoffDeliveryStatus,
};

use super::*;
use crate::model::Records;
use crate::testing::{Fixture, empty_store};

thread_local! {
    static READS: Cell<usize> = const { Cell::new(0) };
}

fn record(event: TraceEvent<'_>) {
    if let TraceEvent::Stmt(statement, _) = event
        && statement.sql().starts_with("SELECT")
    {
        READS.set(READS.get() + 1);
    }
}

fn imported_start() -> Result<Records, Box<dyn std::error::Error>> {
    let fixture = Fixture::load("writes")?;
    for case in &fixture.cases {
        if case["test"] != "src/orchestration-v2/ThreadImportService.test.ts" {
            continue;
        }
        let state = fixture.state(&case["state"])?;
        if state.runs.len() == 1
            && state.runs[0].status == RunStatus::Starting
            && !state.context_handoffs.is_empty()
        {
            return Ok(state);
        }
    }
    Err("missing recorded import".into())
}

async fn start_with_history(
    dir: &std::path::Path,
) -> Result<(Connection, Box<Loaded>), Box<dyn std::error::Error>> {
    let mut state = imported_start()?;
    let store = empty_store(dir, "history").await?;
    let current = state.runs[0].clone();
    let tid = current.thread_id.clone();
    state.runs[0].ordinal = 4;
    let prompt = state
        .messages
        .iter()
        .find(|m| m.id == current.user_message_id)
        .ok_or("missing prompt")?
        .clone();
    for i in 1..=3 {
        let mut run = current.clone();
        run.id = RunId::new(format!("earlier-{i}"))?;
        run.ordinal = i;
        run.status = RunStatus::Completed;
        run.user_message_id = MessageId::new(format!("prompt-{i}"))?;
        run.root_node_id = None;
        run.active_attempt_id = None;
        let mut message = prompt.clone();
        message.id = run.user_message_id.clone();
        message.text = format!("request {i}");
        message.run_id = Some(run.id.clone());
        state.runs.push(run);
        state.messages.push(message);
    }
    let handoff = &mut state.context_handoffs[0];
    handoff.target_run_id = state.runs[1].id.clone();
    handoff.delivery = Some(OrchestrationV2ContextHandoffDelivery {
        native_thread_id: "native".to_owned(),
        status: OrchestrationV2ContextHandoffDeliveryStatus::Inline,
        run_id: Some(handoff.target_run_id.clone()),
        item_ids: Vec::new(),
        omitted_item_ids: None,
    });
    store.transact(move |tx| tx.load(&state)).await?;
    store.close().await?;
    let mut conn = Connection::open(dir.join("history.sqlite"))?;
    conn.trace_v2(TraceEventCodes::SQLITE_TRACE_STMT, Some(record))?;
    READS.set(0);
    let Load::Ready(loaded) = load(&conn, &tid, &current.id)? else {
        return Err("missing starting run".into());
    };
    Ok((conn, loaded))
}

#[tokio::test]
async fn delivered_history_adds_no_prompt_reads() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let (conn, loaded) = start_with_history(dir.path()).await?;
    let starts = READS.get();
    let tid = &loaded.thread.id;
    assert!(loaded.handoffs().pending.is_empty());
    assert!(loaded.prompts.unsent.is_none());
    assert_eq!(
        conn.execute("DELETE FROM records WHERE kind='handoff'", [])?,
        1
    );
    READS.set(0);
    assert!(matches!(load(&conn, tid, &loaded.run.id)?, Load::Ready(_)));
    assert_eq!(READS.get(), starts);

    READS.set(0);
    let imported = history_items(&conn, tid, Some(&[None]), ReadMode::All)?;
    assert_eq!(READS.get(), 1);
    assert_eq!(imported.len(), 2);
    let both = history_items(
        &conn,
        tid,
        Some(&[None, Some(loaded.run.id.clone())]),
        ReadMode::All,
    )?;
    let all = history_items(&conn, tid, None, ReadMode::All)?;
    assert_eq!(both.len(), all.len());
    assert!(both.iter().zip(&all).all(|(a, b)| a.item() == b.item()));
    for mode in [ReadMode::Bounded, ReadMode::Switch] {
        READS.set(0);
        let selected = history_items(&conn, tid, Some(&[None]), mode)?;
        assert_eq!(READS.get(), 2);
        assert_eq!(selected.len(), imported.len());
        assert!(
            selected
                .iter()
                .zip(&imported)
                .all(|(a, b)| a.item() == b.item())
        );
    }
    Ok(())
}

#[tokio::test]
async fn pending_history_and_retries_follow_the_requested_prompts()
-> Result<(), Box<dyn std::error::Error>> {
    use vanish_contracts::{OrchestrationV2ContextHandoffStrategy as Strategy, ProviderThreadId};

    let dir = tempfile::tempdir()?;
    let (conn, mut loaded) = start_with_history(dir.path()).await?;
    conn.execute(
        "UPDATE messages SET body = json_set(body, '$.text', '/help') WHERE id = 'prompt-2'",
        [],
    )?;
    let first = loaded.runs[0].id.clone();
    let second = loaded.runs[1].id.clone();
    loaded.handoffs[0].delivery = None;
    loaded.handoffs[0].target_run_id = second.clone();
    READS.set(0);
    loaded.prompts = loaded.prior_prompts(&conn)?;
    assert_eq!(READS.get(), 1);
    let pending = loaded.handoffs().pending;
    assert_eq!(pending.len(), 1);
    let delivery = crate::effects::delivery::prepare(
        &pending,
        &loaded.provider_thread,
        64_000,
        false,
        false,
        &HashSet::new(),
    )
    .map_err(|_| "unexpected budget refusal")?;
    let crate::effects::delivery::Delivery::Send(prepared) = delivery else {
        return Err("deferred history was lost".into());
    };
    let history = pending[0]
        .history
        .as_ref()
        .ok_or("missing imported messages")?;
    assert!(
        history
            .messages
            .iter()
            .all(|message| prepared.text().contains(&message.text))
    );
    loaded.handoffs[0].target_run_id = first.clone();
    loaded.prompts = loaded.prior_prompts(&conn)?;
    assert!(loaded.handoffs().pending.is_empty());

    loaded.run.manual_continuation_of_run_id = Some(second.clone());
    loaded.runs[1].manual_continuation_of_run_id = Some(first.clone());
    loaded.prompts = loaded.prior_prompts(&conn)?;
    let (source, message) = loaded.prompts.unsent.as_ref().ok_or("missing retry")?;
    assert_eq!(source, &first);
    assert_eq!(message.id, loaded.runs[0].user_message_id);
    loaded.run.manual_continuation_of_run_id = None;

    loaded.message.text = " /COMPACT ".to_owned();
    loaded.prompts = loaded.prior_prompts(&conn)?;
    assert!(!loaded.prompts.empty_compaction);
    conn.execute(
        "UPDATE messages SET body = json_set(body, '$.text', '/compact') WHERE run_id IS NOT NULL",
        [],
    )?;
    loaded.prompts = loaded.prior_prompts(&conn)?;
    assert!(loaded.prompts.empty_compaction);

    let previous = ProviderThreadId::new("previous")?;
    loaded.message.text = "continue".to_owned();
    loaded.provider_thread.first_run_ordinal = Some(2);
    loaded.runs[0].status = RunStatus::Failed;
    loaded.runs[0].provider_thread_id = Some(previous.clone());
    loaded.runs[1].status = RunStatus::RolledBack;
    let handoff = &mut loaded.handoffs[0];
    handoff.target_run_id = second;
    handoff.from_provider_thread_ids = vec![previous];
    handoff.strategy = Strategy::FullThreadSummary;
    READS.set(0);
    loaded.prompts = loaded.prior_prompts(&conn)?;
    assert_eq!(READS.get(), 1);
    assert_eq!(loaded.handoffs().pending.len(), 1);
    conn.execute(
        "UPDATE messages SET body = json_set(body, '$.text', 'ordinary') WHERE id = 'prompt-3'",
        [],
    )?;
    loaded.prompts = loaded.prior_prompts(&conn)?;
    assert!(loaded.handoffs().pending.is_empty());

    let file = ChatAttachment::File(vanish_contracts::ChatFileAttachment {
        id: "request".to_owned(),
        name: "request.txt".to_owned(),
        mime_type: "text/plain".to_owned(),
        size_bytes: 8,
        source: None,
    });
    conn.execute(
        "UPDATE items SET run_id = ?1,
         body = json_set(body, '$.runId', ?1, '$.attachments', json(?2)) WHERE type = 'user_message' AND run_id IS NULL",
        [
            first.as_str(),
            serde_json::to_string(std::slice::from_ref(&file))?.as_str(),
        ],
    )?;
    let handoff = &mut loaded.handoffs[0];
    handoff.covered_run_ordinals.from = 1;
    handoff.covered_run_ordinals.to = 3;
    let group = || {
        loaded
            .unanswered(&loaded.handoffs[0])
            .ok_or("missing failed request")
    };
    READS.set(0);
    assert!(unanswered_attachments(&conn, &loaded.thread.id, vec![group()?])?.is_empty());
    assert_eq!(READS.get(), 1);
    conn.execute(
        "UPDATE messages SET body = json_set(body, '$.text', '/help') WHERE id = 'prompt-3'",
        [],
    )?;
    READS.set(0);
    assert_eq!(
        unanswered_attachments(&conn, &loaded.thread.id, vec![group()?])?,
        vec![file]
    );
    assert_eq!(READS.get(), 2);
    Ok(())
}
