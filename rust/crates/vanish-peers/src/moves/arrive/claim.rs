//! One step under the per-move worker. Never decide ownership from a missing worker.

use vanish_contracts::{EnvironmentId, ThreadId};
use vanish_core::model::Error;
use vanish_db::rusqlite::{Connection, OptionalExtension as _, params};

use super::{Cut, Source, is_move_id, moved_thread_id};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Request {
    Land,
    Withdraw,
    Recover,
}

pub(super) enum Action {
    Done,
    Apply(Cut),
    Finish(Cut),
    Undo(Cut),
    Retire(Cut),
}

fn cancelled(conn: &Connection, id: &str, now: i64) -> Result<(), Error> {
    // Even an upload still on its way must see the withdrawal.
    conn.execute(
        "INSERT INTO peer_moves (id, source_environment, source_thread, state, updated_at)
         VALUES (?1, '', '', 'cancelled', ?2)
         ON CONFLICT (id) DO UPDATE SET state = 'cancelled', updated_at = ?2
           WHERE state IN ('received', 'failed')",
        params![id, now],
    )?;
    Ok(())
}

pub(super) fn next(conn: &Connection, id: &str, request: Request) -> Result<Action, Error> {
    let now = crate::now().epoch_millis();
    let current = conn.prepare_cached(
        "SELECT state, thread_id, repo_root, worktree, turn_saved = 0, upload, checkout_identity,
                source_environment, source_thread FROM peer_moves WHERE id = ?1"
    )?.query_row([id], |row| {
        let cut = Cut {
            id: id.to_owned(),
            thread_id: row.get(1)?,
            repo_root: row.get(2)?,
            worktree: row.get(3)?,
            legacy: row.get(4)?,
            upload: row.get(5)?,
            identity: row.get(6)?,
        };
        Ok((row.get::<_, String>(0)?, cut, row.get::<_, String>(7)?, row.get::<_, String>(8)?))
    }).optional()?;
    let Some((state, mut cut, environment, thread)) = current else {
        if request == Request::Withdraw {
            cancelled(conn, id, now)?;
        }
        return Ok(Action::Done);
    };
    if cut
        .upload
        .as_deref()
        .is_some_and(|generation| !is_move_id(generation))
    {
        return Err(crate::invalid("invalid upload generation"));
    }
    match state.as_str() {
        "imported" => return Ok(Action::Finish(cut)),
        "failed" if request == Request::Withdraw => {
            cancelled(conn, id, now)?;
            return Ok(Action::Retire(cut));
        }
        "received" | "landing" => {}
        _ => return Ok(Action::Done),
    }

    let source = Source {
        environment_id: EnvironmentId::new(environment).map_err(crate::invalid)?,
        thread_id: ThreadId::new(thread).map_err(crate::invalid)?,
        label: String::new(),
    };
    let expected = moved_thread_id(&source, id).ok_or_else(|| crate::invalid("invalid move id"))?;
    if cut
        .thread_id
        .as_deref()
        .is_some_and(|thread| thread != expected.as_str())
    {
        return Err(crate::invalid("inconsistent import receipt"));
    }
    if conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM threads WHERE id = ?1)",
        [expected.as_str()],
        |row| row.get::<_, bool>(0),
    )? {
        // A prior import wins, even if an old server had forgotten its receipt.
        conn.execute(
            "UPDATE peer_moves SET state = 'imported', thread_id = ?2, turn_saved = 1, updated_at = ?3 WHERE id = ?1",
            params![id, expected.as_str(), now],
        )?;
        cut.thread_id = Some(expected.as_str().to_owned());
        cut.legacy = false;
        return Ok(Action::Finish(cut));
    }
    if cut.thread_id.is_some() {
        return Err(crate::invalid("missing imported chat"));
    }
    cut.thread_id = Some(expected.as_str().to_owned());
    if state == "landing" {
        return Ok(Action::Undo(cut));
    }
    match request {
        Request::Withdraw => {
            cancelled(conn, id, now)?;
            Ok(Action::Retire(cut))
        }
        Request::Land => {
            conn.execute(
                "UPDATE peer_moves SET state = 'landing', message = NULL, updated_at = ?2 WHERE id = ?1 AND state = 'received'",
                params![id, now],
            )?;
            Ok(Action::Apply(cut))
        }
        Request::Recover => Ok(Action::Done),
    }
}

pub(super) fn another_owner(conn: &Connection, path: &str) -> Result<bool, Error> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM threads WHERE worktree = ?1
           UNION ALL SELECT 1 FROM peer_moves
             WHERE state IN ('imported','landed') AND worktree = ?1)",
        [path],
        |row| row.get(0),
    )?)
}

pub(super) fn recovered(conn: &Connection, id: &str, withdraw: bool) -> Result<bool, Error> {
    let state = if withdraw { "cancelled" } else { "received" };
    Ok(conn.execute(
        "UPDATE peer_moves SET state = ?2, updated_at = ?3, repo_root = NULL,
           worktree = NULL, checkout_identity = NULL WHERE id = ?1 AND state = 'landing'",
        params![id, state, crate::now().epoch_millis()],
    )? == 1)
}

#[cfg(test)]
mod tests {
    use super::super::{Status, row, status_of};
    use super::*;

    fn setup() -> Result<Connection, Error> {
        let conn = Connection::open_in_memory()?;
        for step in crate::SCHEMA.steps {
            conn.execute_batch(step)?;
        }
        conn.execute_batch(
            "CREATE TABLE threads(id TEXT PRIMARY KEY, worktree TEXT);
             INSERT INTO peer_moves (id,source_environment,source_thread,state,worktree,updated_at)
               VALUES ('move','desk','source','received','checkout',0);",
        )?;
        Ok(conn)
    }

    #[test]
    fn a_lost_failure_write_is_recovered_by_the_next_request() -> Result<(), Error> {
        for retry in [Request::Land, Request::Withdraw, Request::Recover] {
            let conn = setup()?;
            assert!(matches!(
                next(&conn, "move", Request::Land)?,
                Action::Apply(_)
            ));
            conn.execute_batch(
                "CREATE TRIGGER refuse BEFORE UPDATE OF state ON peer_moves
                   WHEN NEW.state = 'failed' BEGIN SELECT RAISE(FAIL,'disk full'); END;",
            )?;
            assert!(
                conn.execute("UPDATE peer_moves SET state = 'failed'", [])
                    .is_err()
            );
            conn.execute_batch("DROP TRIGGER refuse")?;
            let writes =
                || conn.query_row("SELECT total_changes()", [], |row| row.get::<_, i64>(0));
            let before = writes()?;
            let Action::Undo(cut) = next(&conn, "move", retry)? else {
                return Err(crate::invalid("the lost claim was not recovered"));
            };
            assert_eq!(writes()?, before);
            assert_eq!(cut.worktree.as_deref(), Some("checkout"));
            assert_eq!(status_of(row(&conn, "move")?), Status::Landing);
            // Until undo has succeeded there must be no withdrawal or second apply.
            assert!(recovered(&conn, "move", retry == Request::Withdraw)?);
            assert_eq!(writes()?, before + 1);
            match retry {
                Request::Withdraw => {
                    assert!(matches!(next(&conn, "move", retry)?, Action::Done));
                    assert_eq!(status_of(row(&conn, "move")?), Status::Cancelled);
                }
                _ => assert!(matches!(
                    next(&conn, "move", Request::Land)?,
                    Action::Apply(_)
                )),
            }
        }
        Ok(())
    }

    #[test]
    fn committed_import_wins_over_abandoned_claim_and_withdrawal() -> Result<(), Error> {
        for retry in [Request::Land, Request::Withdraw, Request::Recover] {
            let conn = setup()?;
            let Action::Apply(cut) = next(&conn, "move", Request::Land)? else {
                return Err(crate::invalid("missing initial claim"));
            };
            let thread = cut
                .thread_id
                .ok_or_else(|| crate::invalid("missing thread"))?;
            conn.execute("INSERT INTO threads VALUES (?1, 'checkout')", [&thread])?;
            assert!(matches!(next(&conn, "move", retry)?, Action::Finish(_)));
            assert!(
                matches!(status_of(row(&conn, "move")?), Status::Landed { thread_id } if thread_id.as_str() == thread)
            );
            assert!(matches!(
                next(&conn, "move", Request::Withdraw)?,
                Action::Finish(_)
            ));
        }
        Ok(())
    }

    #[test]
    fn either_committed_checkout_record_keeps_a_clashing_path() -> Result<(), Error> {
        let conn = setup()?;
        assert!(!another_owner(&conn, "checkout")?);
        conn.execute("INSERT INTO threads VALUES ('first', 'checkout')", [])?;
        assert!(another_owner(&conn, "checkout")?);
        conn.execute("DELETE FROM threads", [])?;
        conn.execute("UPDATE peer_moves SET state = 'landed'", [])?;
        assert!(another_owner(&conn, "checkout")?);
        assert!(!another_owner(&conn, "abandoned")?);
        Ok(())
    }
}
