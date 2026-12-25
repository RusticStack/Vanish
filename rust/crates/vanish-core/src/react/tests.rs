#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use vanish_db::Database;

use super::startup::{
    DROPPED_STEERS, FAILED_CONTINUATIONS, OWING_CHILDREN, OWING_RUNS, PASSED_HOLDS,
    PENDING_QUESTIONS, QUESTION_WAKES, QUEUED_THREADS, UNREAD_STEERS,
};
use crate::decide::limit_recovery::CANDIDATES;
use crate::store::Store;
use crate::testing::folder;

/// What the reactions look for after a restart is found through an index, so a long history costs
/// nothing.
#[tokio::test]
async fn startup_reads_no_table_from_end_to_end() {
    let dir = folder().unwrap();
    let db = Database::open(dir.join("store.sqlite")).unwrap();
    let store = Store::open(db).await.unwrap();
    for sql in [
        UNREAD_STEERS,
        OWING_CHILDREN,
        OWING_RUNS,
        FAILED_CONTINUATIONS,
        PASSED_HOLDS,
        QUEUED_THREADS,
        PENDING_QUESTIONS,
        QUESTION_WAKES,
        DROPPED_STEERS,
        CANDIDATES,
        "SELECT body FROM messages WHERE thread_id = 'a'
           AND json_extract(body, '$.delegatedCompletion.parentRunId') = 'b'",
    ] {
        let plan: Vec<String> = store
            .read(move |conn| {
                let mut statement = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
                let steps = statement
                    .query_map([], |row| row.get(3))?
                    .collect::<Result<_, _>>()?;
                Ok(steps)
            })
            .await
            .unwrap();
        for step in &plan {
            // A whole-index walk of one of these is bounded by what is still owed.
            let owed = [
                "items_open",
                "items_dropped",
                "items_failed",
                "runs_owing",
                "runs_failed_continuation",
                "runs_live",
                "subagents_owing",
                "records_asking",
                "threads_limit_recovery",
            ];
            let walks = [
                "items",
                "item",
                "runs",
                "run",
                "failed",
                "threads",
                "thread",
                "messages",
                "records",
                "subagents",
            ]
            .iter()
            .any(|table| step.split(' ').take(2).eq(["SCAN", table]));
            // "run" is also the name of a subquery's own rows.
            assert!(
                !walks || step == "SCAN run" || owed.iter().any(|index| step.contains(index)),
                "{sql}\n{plan:#?}"
            );
        }
    }
}
