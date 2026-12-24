//! The thread list: every shell row and project, as values and as the text a stream sends.

use std::collections::HashMap;
use std::fmt::Write as _;

use serde_json::{Value, json};
use vanish_contracts::{DateTimeUtc, OrchestrationProjectShell, ProjectId, ThreadId};
use vanish_db::rusqlite::{Connection, params_from_iter};

use super::rows::{BETWEEN, SLOT, slotted};
use crate::model::{Error, ProjectRecord};
use crate::store::{decode, reads};

/// Finds the repository a project folder belongs to. Reading it is git's work, not storage's.
pub type RepositoryIdentities<'a> =
    &'a dyn Fn(&str) -> Option<vanish_contracts::RepositoryIdentity>;

fn stored(error: serde_json::Error) -> Error {
    Error::StoredRecord {
        table: "shell",
        cause: error.to_string(),
    }
}

/// The project as a shell snapshot lists it.
pub(crate) fn project_shell(
    project: &ProjectRecord,
    repository: RepositoryIdentities<'_>,
) -> Result<OrchestrationProjectShell, Error> {
    let mut row = json!({
        "id": project.project_id,
        "title": project.title,
        "hasCustomTitle": project.has_custom_title,
        "workspaceRoot": project.workspace_root,
        "defaultModelSelection": project.default_model_selection,
        "defaultThreadEnvMode": project.default_thread_env_mode,
        "autoPull": project.auto_pull,
        "faviconPath": project.favicon_path,
        "projectIcon": project.project_icon,
        "scripts": project.scripts,
        "trackedFolders": project.tracked_folders,
        "pinnedAt": project.pinned_at,
        "archivedAt": project.archived_at,
        "createdAt": project.created_at,
        "updatedAt": project.updated_at,
    });
    if let Some(identity) = repository(&project.workspace_root)
        && let Some(row) = row.as_object_mut()
    {
        row.insert(
            "repositoryIdentity".to_owned(),
            serde_json::to_value(identity).map_err(stored)?,
        );
    }
    serde_json::from_value(row).map_err(stored)
}

fn live_projects(conn: &Connection) -> Result<Vec<ProjectRecord>, Error> {
    Ok(reads::projects(conn)?
        .into_iter()
        .filter(|project| project.deleted_at.is_none())
        .collect())
}

/// The stored text of one column for every thread listed, oldest change first.
fn listed(
    conn: &Connection,
    sql: &str,
    mut each: impl FnMut(&vanish_db::rusqlite::Row<'_>) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut statement = conn.prepare_cached(sql)?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        each(row)?;
    }
    Ok(())
}

fn text<'a>(row: &'a vanish_db::rusqlite::Row<'_>, column: usize) -> Result<&'a str, Error> {
    Ok(row
        .get_ref(column)?
        .as_str()
        .map_err(vanish_db::rusqlite::Error::from)?)
}

const ACTIVE_BODIES: &str = "SELECT s.body FROM threads t JOIN shell s ON s.thread_id = t.id
    WHERE t.deleted_at IS NULL AND t.archived_at IS NULL ORDER BY t.updated_at, t.id";
const ARCHIVED_BODIES: &str = "SELECT s.body FROM threads t JOIN shell s ON s.thread_id = t.id
    WHERE t.deleted_at IS NULL AND t.archived_at IS NOT NULL ORDER BY t.updated_at, t.id";
const ACTIVE_WIRE: &str =
    "SELECT s.wire, s.slots FROM threads t JOIN shell_wire s ON s.thread_id = t.id
    WHERE t.deleted_at IS NULL AND t.archived_at IS NULL ORDER BY t.updated_at, t.id";

/// Every thread that is not deleted, the archived ones apart.
pub(crate) fn threads(
    conn: &Connection,
    archived: bool,
) -> Result<Vec<vanish_contracts::OrchestrationV2ThreadShell>, Error> {
    let mut found = Vec::new();
    let sql = if archived {
        ARCHIVED_BODIES
    } else {
        ACTIVE_BODIES
    };
    listed(conn, sql, |row| {
        found.push(decode("shell", text(row, 0)?)?);
        Ok(())
    })?;
    Ok(found)
}

fn slots(stored: &str) -> impl Iterator<Item = &str> {
    stored.split(BETWEEN).filter(|slot| !slot.is_empty())
}

/// How often each slot occurs, and its place in `ids` once it has one.
type Uses<'a> = HashMap<&'a str, (u32, Option<u32>)>;

/// `,"name":[rows]`, putting each slot back as its text, or as its place in `ids` if it repeats.
fn write_list<'a>(
    out: &mut String,
    name: &str,
    rows: &'a [(String, String)],
    uses: &mut Uses<'a>,
    ids: &mut Vec<&'a str>,
) {
    let _ = write!(out, r#","{name}":["#);
    for (at, (row, stored)) in rows.iter().enumerate() {
        if at > 0 {
            out.push(',');
        }
        let mut parts = row.split(SLOT);
        out.push_str(parts.next().unwrap_or_default());
        for (slot, after) in slots(stored).zip(parts) {
            match uses.get_mut(slot) {
                Some((count, position)) if *count >= 2 => {
                    let position = *position.get_or_insert_with(|| {
                        ids.push(slot);
                        u32::try_from(ids.len() - 1).unwrap_or(u32::MAX)
                    });
                    let _ = write!(out, "{position}");
                }
                _ => out.push_str(slot),
            }
            out.push_str(after);
        }
    }
    out.push(']');
}

/// A shell snapshot item in the making: rows as JSON text, joined without decoding them.
pub(crate) struct ShellText {
    pub sequence: u64,
    /// Whether rows leave their default fields out.
    compact: bool,
    projects: Vec<(String, String)>,
    threads: Vec<(String, String)>,
}

impl ShellText {
    /// Reads the rows of the active threads. Cheap enough to run on a reader; [`Self::item`] does
    /// the joining afterwards.
    pub(crate) fn read(
        conn: &Connection,
        compact: bool,
        repository: RepositoryIdentities<'_>,
    ) -> Result<Self, Error> {
        let sequence = reads::latest_sequence(conn, None)?;
        let mut projects = Vec::new();
        for project in live_projects(conn)? {
            let row = serde_json::to_value(project_shell(&project, repository)?).map_err(stored)?;
            projects.push(if compact {
                let mut row = row;
                if let Some(row) = row.as_object_mut() {
                    vanish_contracts::compact_shell_project_row(row);
                }
                slotted(row, &["id", "workspaceRoot"], "defaultModelSelection")?
            } else {
                (row.to_string(), String::new())
            });
        }
        let mut threads = Vec::new();
        if compact {
            listed(conn, ACTIVE_WIRE, |row| {
                threads.push((text(row, 0)?.to_owned(), text(row, 1)?.to_owned()));
                Ok(())
            })?;
        } else {
            listed(conn, ACTIVE_BODIES, |row| {
                threads.push((text(row, 0)?.to_owned(), String::new()));
                Ok(())
            })?;
        }
        Ok(Self {
            sequence,
            compact,
            projects,
            threads,
        })
    }

    /// The whole `{"kind":"snapshot",..}` item. With `intern`, strings used twice are sent once, in
    /// `ids`.
    pub(crate) fn item(&self, intern: bool) -> String {
        let rows = || self.projects.iter().chain(&self.threads);
        let mut uses = Uses::new();
        if intern {
            for (_, stored) in rows() {
                for slot in slots(stored) {
                    uses.entry(slot).or_default().0 += 1;
                }
            }
        }
        let size: usize = rows()
            .map(|(row, stored)| row.len() + stored.len() + 1)
            .sum();
        let mut ids: Vec<&str> = Vec::new();
        let mut out = String::with_capacity(size + 256);
        let _ = write!(
            out,
            r#"{{"kind":"snapshot","snapshot":{{"schemaVersion":2,"snapshotSequence":{}"#,
            self.sequence
        );
        write_list(&mut out, "threads", &self.threads, &mut uses, &mut ids);
        write_list(&mut out, "projects", &self.projects, &mut uses, &mut ids);
        // A compact snapshot leaves the empty list out.
        if !self.compact {
            out.push_str(r#","archivedThreads":[]"#);
        }
        out.push('}');
        if self.compact {
            out.push_str(r#","compactShell":true"#);
        }
        if !ids.is_empty() {
            out.push_str(r#","ids":["#);
            out.push_str(&ids.join(","));
            out.push(']');
        }
        out.push('}');
        out
    }
}

/// Thread ids, newest settled first, and how many more settled threads each project has.
pub type OlderSettled = (Vec<ThreadId>, Vec<(ProjectId, u64)>);

/// The settled threads below a point of the settled list, for a client that was not sent them.
pub(crate) fn older_settled(
    conn: &Connection,
    before: (DateTimeUtc, Option<&ThreadId>),
    projects: Option<&[ProjectId]>,
    limit: usize,
) -> Result<OlderSettled, Error> {
    let mut sql = String::from(
        "SELECT id, project_id FROM threads
         WHERE settled_at IS NOT NULL AND deleted_at IS NULL AND archived_at IS NULL
           AND json_extract(body, '$.settledOverride') = 'settled'
           AND json_extract(body, '$.lineage.relationshipToParent') IS NOT 'subagent'
           AND json_extract(body, '$.lineage.sideChat') IS NOT 1
           AND json_extract(body, '$.lineage.workflowStep') IS NOT 1
           AND (json_extract(body, '$.delegatedFrom.environmentId') IS NULL
             OR json_extract(body, '$.delegatedFrom.threadId') IS NULL)
           AND (settled_at < ?1 OR (settled_at = ?1 AND ?2 IS NOT NULL AND id > ?2))",
    );
    let mut values: Vec<vanish_db::rusqlite::types::Value> = vec![
        before.0.epoch_millis().into(),
        before
            .1
            .map(|id| id.as_str().to_owned())
            .map_or(vanish_db::rusqlite::types::Value::Null, Into::into),
    ];
    if let Some(projects) = projects {
        let names = serde_json::to_string(projects).map_err(stored)?;
        sql.push_str(" AND project_id IN (SELECT value FROM json_each(?3))");
        values.push(names.into());
    }
    sql.push_str(" ORDER BY settled_at DESC, id");
    let mut statement = conn.prepare_cached(&sql)?;
    let mut rows = statement.query(params_from_iter(values))?;
    let mut ids = Vec::new();
    let mut counts: indexmap::IndexMap<ProjectId, u64> = indexmap::IndexMap::new();
    while let Some(row) = rows.next()? {
        // Without a page the caller asked how many there are.
        if limit == 0 {
            if let Ok(project) = ProjectId::new(row.get::<_, String>(1)?) {
                *counts.entry(project).or_default() += 1;
            }
            continue;
        }
        if let Ok(id) = ThreadId::new(row.get::<_, String>(0)?) {
            ids.push(id);
        }
        if ids.len() >= limit {
            break;
        }
    }
    Ok((ids, counts.into_iter().collect()))
}

/// Parses a row of the thread list back, for tests and callers that need values.
pub(crate) fn parse(text: &str) -> Result<Value, Error> {
    serde_json::from_str(text).map_err(stored)
}
