//! Antigravity keeps one SQLite database per conversation, with protobuf rows. They are
//! opened read-only, and read again only when the file or its write-ahead log changed.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use vanish_db::rusqlite::types::ValueRef;
use vanish_db::rusqlite::{Connection, OpenFlags, Row};

use crate::records::{self, Totals};

/// What one database held. `data` is `None` for a database that is not a conversation.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Database {
    fingerprint: String,
    data: Option<Data>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Data {
    candidates: Vec<Candidate>,
    /// Model names this database gives for numeric ids; `None` when it gives two.
    models: Vec<(u64, Option<String>)>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Candidate {
    at_ms: i64,
    model: String,
    session: String,
    totals: Totals,
    identity: String,
    model_id: u64,
    model_quality: u8,
    time_quality: u8,
    keys: Vec<String>,
}

pub(crate) type Databases = IndexMap<PathBuf, Database>;

#[derive(Debug)]
pub(crate) struct Found {
    pub at_ms: i64,
    pub model: String,
    pub session: String,
    pub totals: Totals,
    pub key: u64,
}

#[derive(Debug)]
pub(crate) struct Folder {
    pub dir: PathBuf,
    /// `None` when the folder does not exist; otherwise the records of each database.
    pub files: Option<Vec<Vec<Found>>>,
    pub failed: bool,
}

// ---- protobuf ----

const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

#[derive(Clone, Copy)]
enum Value<'a> {
    Int(u64),
    Bytes(&'a [u8]),
}

struct Fields<'a>(Vec<(u64, Value<'a>)>);

#[derive(Debug, thiserror::Error)]
enum Decode {
    #[error("invalid Antigravity metadata: {0}")]
    Invalid(&'static str),
    #[error(transparent)]
    Sqlite(#[from] vanish_db::rusqlite::Error),
}

fn varint(bytes: &[u8], at: &mut usize) -> Result<u64, Decode> {
    let mut value = 0_u64;
    for shift in (0..70).step_by(7) {
        let byte = *bytes.get(*at).ok_or(Decode::Invalid("varint"))?;
        *at += 1;
        if shift == 63 && byte > 1 {
            break;
        }
        value |= u64::from(byte & 127) << shift;
        if byte < 128 {
            return Ok(value);
        }
    }
    Err(Decode::Invalid("varint"))
}

fn fields(bytes: &[u8]) -> Result<Fields<'_>, Decode> {
    let mut at = 0;
    let mut out = Vec::new();
    while at < bytes.len() {
        let tag = varint(bytes, &mut at)?;
        let (number, wire) = (tag / 8, tag % 8);
        if number == 0 || tag > MAX_SAFE_INTEGER {
            return Err(Decode::Invalid("field"));
        }
        let value = match wire {
            0 => Value::Int(varint(bytes, &mut at)?),
            1 | 2 | 5 => {
                let length = match wire {
                    2 => varint(bytes, &mut at)?,
                    1 => 8,
                    _ => 4,
                };
                if length > (bytes.len() - at) as u64 {
                    return Err(Decode::Invalid("truncated field"));
                }
                let start = at;
                at += length as usize;
                if wire != 2 {
                    continue;
                }
                Value::Bytes(&bytes[start..at])
            }
            _ => return Err(Decode::Invalid("wire type")),
        };
        out.push((number, value));
    }
    Ok(Fields(out))
}

impl<'a> Fields<'a> {
    fn first(&self, number: u64) -> Option<Value<'a>> {
        self.0.iter().find(|field| field.0 == number).map(|f| f.1)
    }

    fn number(&self, number: u64) -> u64 {
        match self.first(number) {
            Some(Value::Int(value)) if value <= MAX_SAFE_INTEGER => value,
            _ => 0,
        }
    }

    fn bytes(&self, number: u64) -> Option<&'a [u8]> {
        match self.first(number) {
            Some(Value::Bytes(bytes)) => Some(bytes),
            _ => None,
        }
    }

    fn nested(&self, number: u64) -> Result<Fields<'a>, Decode> {
        self.bytes(number)
            .map_or_else(|| Ok(Fields(Vec::new())), fields)
    }

    fn text(&self, number: u64) -> Result<&'a str, Decode> {
        let bytes = self.bytes(number).unwrap_or_default();
        std::str::from_utf8(bytes)
            .map(str::trim)
            .map_err(|_| Decode::Invalid("text"))
    }

    fn timestamp(&self) -> Option<i64> {
        let seconds = i64::try_from(self.number(1)).ok()?;
        (seconds > 0).then(|| {
            seconds
                .saturating_mul(1000)
                .saturating_add((self.number(2) / 1_000_000) as i64)
        })
    }
}

// ---- model names ----

/// Ids of records that carry no name. Cross-checked against ccusage's Antigravity parser and
/// mrexodia/agent-cost-dashboard.
fn known_model(id: u64) -> Option<&'static str> {
    Some(match id {
        246 => "gemini-2.5-pro",
        312 => "gemini-2.5-flash",
        313 | 329 => "gemini-2.5-flash-thinking",
        330 => "gemini-2.5-flash-lite",
        281 | 282 => "claude-sonnet-4",
        290 | 291 => "claude-opus-4",
        333 | 334 => "claude-sonnet-4-5",
        340 | 341 => "claude-haiku-4-5",
        342 => "gpt-oss-120b-medium",
        1026 => "claude-opus-4-6",
        1035 => "claude-sonnet-4-6",
        1016 | 1036 | 1037 => "gemini-3.1-pro",
        1018 | 1047 | 1084 => "gemini-3-flash-preview",
        1020 => "gemini-3.5-flash-medium",
        1021 => "gemini-3.1-flash-image",
        1050 => "gemini-3.1-flash-lite",
        1071 => "gemini-3.6-flash-high",
        1072 => "gemini-3.6-flash-medium",
        1073 => "gemini-3.6-flash-low",
        1132 | 1133 => "gemini-3.5-flash-high",
        1187 => "gemini-3.5-flash-extra-low",
        1196 | 1266 => "gemini-3.6-flash",
        1298 => "gemini-3.7-flash-high",
        1299 => "gemini-3.7-flash-medium",
        1300 => "gemini-3.7-flash-low",
        1301 => "gemini-3.7-flash-tiered",
        1318 => "gemini-3.8-flash-high",
        1319 => "gemini-3.8-flash-medium",
        1320 => "gemini-3.8-flash-low",
        1322 => "gemini-3.8-flash-tiered",
        1402 => "claude-opus-5-5",
        1417..=1419 => "gemini-4-argon",
        1427 | 1437 => "gemini-4-carbon",
        1525..=1527 => "gemini-4-hydrogen",
        1532 | 1533 => "gemini-4-neon",
        1537 => "gemini-pro-orchestrator-neon",
        1667 => "gemini-pro-orchestrator",
        1669 => "gemini-4-hydrogen-orchestrator",
        1681 => "gemini-pro-orchestrator-argon",
        _ => return None,
    })
}

/// `gemini-3-flash-agent`, `-agent-a`, `-a` and `-b`: routing names that are not a model.
fn is_flash_route(model: &str) -> bool {
    model
        .strip_prefix("gemini-3-flash-")
        .is_some_and(|rest| matches!(rest, "agent" | "agent-a" | "agent-b" | "a" | "b"))
}

/// The name a price table knows: effort and routing variants share the base model's price.
pub(crate) fn rate_model(model: &str) -> String {
    const SUFFIXES: [&str; 12] = [
        "-extra-low",
        "-low",
        "-medium",
        "-high",
        "-tiered",
        "-control",
        "-thinking",
        "-agent",
        "-orchestrator",
        "-trial",
        "-n",
        "-r",
    ];
    // `-h` is Gemini only: the table prices other `-h` ids separately.
    let base = if model.starts_with("gemini-") && (model.ends_with("-b") || model.ends_with("-h")) {
        &model[..model.len() - 2]
    } else {
        SUFFIXES
            .iter()
            .find_map(|suffix| model.strip_suffix(suffix))
            .unwrap_or(model)
    };
    let name = match model {
        _ if is_flash_route(model) => "gemini-3.5-flash",
        "gemini-3.7-flash-safety-le" => "gemini-3.7-flash",
        "gemini-pro-orchestrator-neon" => "gemini-4-neon",
        "gemini-pro-orchestrator-argon" | "gemini-pro-orchestrator-g1-pro" => "gemini-4-argon",
        "gemini-pro-orchestrator" => "gemini-4-carbon",
        _ if base == "gemini-3-flash" => "gemini-3-flash-preview",
        _ => base,
    };
    name.to_owned()
}

fn model_name(name: &str) -> String {
    let mut name = name.to_lowercase();
    // "Name (High)" becomes "name-high".
    let trimmed = name.trim_end();
    if let Some(body) = trimmed.strip_suffix(')') {
        let from = body.rfind(')').map_or(0, |at| at + 1);
        if let Some(open) = body[from..].find('(').map(|at| at + from) {
            name = format!("{}-{}", body[..open].trim_end(), &body[open + 1..]);
        }
    }
    let mut dashed = String::with_capacity(name.len());
    let mut space = false;
    for c in name.chars() {
        if !c.is_whitespace() {
            dashed.push(c);
        } else if !space {
            dashed.push('-');
        }
        space = c.is_whitespace();
    }
    let Some(rest) = dashed.strip_prefix("claude-") else {
        return dashed;
    };
    // "claude-4.5-sonnet" is written "claude-sonnet-4-5".
    let digits = rest
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(rest.len());
    let (version, after) = rest.split_at(digits);
    let family = ["sonnet", "opus", "haiku"].into_iter().find_map(|family| {
        let tail = after.strip_prefix('-')?.strip_prefix(family)?;
        Some((family, tail))
    });
    match family {
        Some((family, tail)) if version.starts_with(|c: char| c.is_ascii_digit()) => {
            format!("claude-{family}-{version}{tail}").replace('.', "-")
        }
        _ => dashed.replace('.', "-"),
    }
}

fn is_concrete(model: &str) -> bool {
    let digit = |rest: &str| rest.starts_with(|c: char| c.is_ascii_digit());
    let claude = model.strip_prefix("claude-").is_some_and(|rest| {
        ["sonnet-", "opus-", "haiku-"]
            .iter()
            .any(|family| rest.strip_prefix(family).is_some_and(digit))
    });
    (model.strip_prefix("gemini-").is_some_and(digit) || claude || model.starts_with("gpt-"))
        && !is_flash_route(model)
}

/// Two different names for one id make it unusable, unless they are priced alike.
fn remember(models: &mut IndexMap<u64, Option<String>>, id: u64, model: Option<&str>) {
    match models.get_mut(&id) {
        None => {
            models.insert(id, model.map(str::to_owned));
        }
        Some(held) if held.as_deref() != model => {
            let alike = held
                .as_deref()
                .zip(model)
                .is_some_and(|(a, b)| rate_model(a) == rate_model(b));
            if !alike {
                *held = None;
            }
        }
        Some(_) => {}
    }
}

// ---- one database ----

struct Metadata {
    model: String,
    model_id: u64,
    at_ms: Option<i64>,
    /// Token counts of the request and its retries: model id, totals, ids.
    usages: Vec<Usage>,
}

struct Usage {
    model_id: u64,
    totals: Totals,
    keys: Vec<String>,
}

fn usage(bytes: &[u8]) -> Result<Usage, Decode> {
    let usage = fields(bytes)?;
    let count = |number| records::clamp_u32(usage.number(number));
    let output = count(3).max(count(9).saturating_add(count(10)));
    let mut keys = Vec::new();
    for number in [11, 12, 7] {
        let id = usage.text(number)?;
        if !id.is_empty() {
            keys.push(format!("antigravity:{number}:{id}"));
        }
    }
    Ok(Usage {
        model_id: usage.number(1),
        totals: Totals {
            uncached: count(2),
            cached: count(5),
            cache_creation: count(4),
            output,
            reasoning: output.min(count(9)),
        },
        keys,
    })
}

fn metadata(bytes: &[u8], step: bool) -> Result<Metadata, Decode> {
    let root = fields(bytes)?;
    let data = if step {
        root
    } else if root.bytes(1).is_some() {
        root.nested(1)?
    } else {
        return Err(Decode::Invalid("generation without metadata"));
    };
    let inner;
    let model = if step {
        inner = data.nested(24)?;
        &inner
    } else {
        &data
    };
    let primary = data.bytes(if step { 9 } else { 4 });
    let mut usages = Vec::new();
    if let Some(primary) = primary {
        usages.push(usage(primary)?);
    }
    let primary_model = usages.first().map_or(0, |usage| usage.model_id);
    let retries = if step { 28 } else { 17 };
    for (_, retry) in data.0.iter().filter(|field| field.0 == retries) {
        let Value::Bytes(retry) = retry else {
            return Err(Decode::Invalid("retry"));
        };
        if let Some(retry) = fields(retry)?.bytes(2) {
            usages.push(usage(retry)?);
        }
    }
    let names = [
        model_name(model.text(if step { 12 } else { 19 })?),
        model_name(model.text(if step { 8 } else { 21 })?),
    ];
    let name = names
        .iter()
        .find(|name| is_concrete(name))
        .or_else(|| {
            names.iter().find(|name| {
                !name.is_empty() && !name.starts_with("model_") && !name.starts_with("model-")
            })
        })
        .cloned()
        .unwrap_or_default();
    let model_id = match model.number(if step { 1 } else { 3 }) {
        0 => primary_model,
        id => id,
    };
    let at_ms = if step {
        data.nested(8)?.timestamp().map_or_else(
            || Ok::<_, Decode>(data.nested(1)?.timestamp()),
            |at| Ok(Some(at)),
        )?
    } else {
        data.nested(9)?.nested(4)?.timestamp()
    };
    Ok(Metadata {
        model: name,
        model_id,
        at_ms,
        usages,
    })
}

fn blob<'a>(row: &'a Row<'_>, column: usize) -> Result<Option<&'a [u8]>, Decode> {
    match row.get_ref(column)? {
        ValueRef::Null => Ok(None),
        ValueRef::Blob(bytes) => Ok(Some(bytes)),
        _ => Err(Decode::Invalid("blob")),
    }
}

/// The rows of one table, one at a time, ordered by `idx`.
fn table(connection: &Connection, sql: &str, step: bool) -> Result<Vec<(i64, Metadata)>, Decode> {
    let mut statement = connection.prepare(sql)?;
    let mut rows = statement.query([])?;
    let mut entries = Vec::new();
    while let Some(row) = rows.next()? {
        let data = blob(row, 1)?;
        if step && data.is_none() {
            continue;
        }
        let idx = row.get(0)?;
        let data = data.ok_or(Decode::Invalid("blob"))?;
        entries.push((idx, metadata(data, step)?));
    }
    entries.sort_by_key(|entry| entry.0);
    Ok(entries)
}

fn candidates(
    session: &str,
    generations: &[(i64, Metadata)],
    steps: &[(i64, Metadata)],
    trajectory_at: Option<i64>,
    file_at: i64,
) -> Vec<Candidate> {
    let by_idx: HashMap<i64, &Metadata> = generations.iter().map(|(idx, m)| (*idx, m)).collect();
    let mut out = Vec::new();
    for (source, entries) in [("step", steps), ("generation", generations)] {
        for (index, (idx, entry)) in entries.iter().enumerate() {
            for (usage_index, usage) in entry.usages.iter().enumerate() {
                let totals = usage.totals;
                if totals.uncached == 0
                    && totals.cached == 0
                    && totals.cache_creation == 0
                    && totals.output == 0
                {
                    continue;
                }
                let model_id = match usage.model_id {
                    0 => entry.model_id,
                    id => id,
                };
                // A retry can use another model than the request around it.
                let matches = |m: &Metadata| model_id == 0 || m.model_id == model_id;
                let generation = (source == "step").then(|| by_idx.get(idx)).flatten();
                let model = if matches(entry) && !entry.model.is_empty() {
                    entry.model.clone()
                } else {
                    generation
                        .filter(|generation| matches(generation))
                        .map(|generation| generation.model.clone())
                        .unwrap_or_default()
                };
                out.push(Candidate {
                    at_ms: entry.at_ms.or(trajectory_at).unwrap_or(file_at),
                    model_quality: if is_concrete(&model) {
                        4
                    } else {
                        u8::from(!model.is_empty())
                    },
                    model,
                    session: session.to_owned(),
                    totals,
                    identity: usage.keys.first().cloned().unwrap_or_else(|| {
                        format!("antigravity:{session}:{source}:{index}:{usage_index}")
                    }),
                    model_id,
                    time_quality: if entry.at_ms.is_some() {
                        2
                    } else {
                        u8::from(trajectory_at.is_some())
                    },
                    keys: usage.keys.clone(),
                });
            }
        }
    }
    out
}

fn read_database(path: &Path, session: &str, file_at: i64) -> Result<Option<Data>, Decode> {
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    connection.busy_timeout(Duration::from_millis(100))?;
    // One snapshot for all tables; dropping the connection ends it.
    connection.execute_batch("BEGIN")?;
    let tables: HashSet<String> = connection
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let has = |name: &str| tables.contains(name);
    // Not a conversation, such as agy's conversation_summaries.db index.
    if !has("gen_metadata") && !has("steps") {
        return Ok(None);
    }
    let generations = if has("gen_metadata") {
        table(
            &connection,
            "SELECT idx, data FROM gen_metadata ORDER BY rowid",
            false,
        )?
    } else {
        Vec::new()
    };
    let mut trajectory_at = None;
    if has("trajectory_metadata_blob") {
        let mut statement = connection.prepare("SELECT data FROM trajectory_metadata_blob")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            if trajectory_at.is_none() {
                let data = blob(row, 0)?.ok_or(Decode::Invalid("blob"))?;
                trajectory_at = fields(data)?.nested(2)?.timestamp();
            }
        }
    }
    let steps = if has("steps") {
        table(
            &connection,
            "SELECT idx, metadata FROM steps ORDER BY rowid",
            true,
        )?
    } else {
        Vec::new()
    };
    let mut models = IndexMap::new();
    for (_, entry) in generations.iter().chain(&steps) {
        if entry.model_id > 0 && is_concrete(&entry.model) {
            remember(&mut models, entry.model_id, Some(&entry.model));
        }
    }
    Ok(Some(Data {
        candidates: candidates(session, &generations, &steps, trajectory_at, file_at),
        models: models.into_iter().collect(),
    }))
}

// ---- all databases ----

/// Databases below `directory` in entry-name order. Links are not followed.
fn walk(directory: &Path, real: &Path, out: &mut Vec<PathBuf>, failed: &mut Vec<PathBuf>) -> bool {
    let entries =
        std::fs::read_dir(directory).and_then(Iterator::collect::<std::io::Result<Vec<_>>>);
    let mut entries = match entries {
        Ok(entries) => entries,
        Err(error) => {
            if error.kind() != std::io::ErrorKind::NotFound {
                failed.push(real.to_path_buf());
            }
            return false;
        }
    };
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let child = real.join(entry.file_name());
        if kind.is_dir() {
            walk(&entry.path(), &child, out, failed);
        } else if kind.is_file() && entry.file_name().to_string_lossy().ends_with(".db") {
            out.push(child);
        }
    }
    true
}

/// Size and times of the database and of its write-ahead log, which holds new rows.
fn fingerprint(path: &Path) -> std::io::Result<(String, i64)> {
    let describe = |metadata: &std::fs::Metadata| {
        #[cfg(unix)]
        let changed = {
            use std::os::unix::fs::MetadataExt;
            format!("{}.{}", metadata.ctime(), metadata.ctime_nsec())
        };
        #[cfg(not(unix))]
        let changed = String::new();
        format!(
            "{}:{}:{changed}",
            metadata.len(),
            crate::reader::mtime_ns(metadata)
        )
    };
    let main = std::fs::metadata(path)?;
    let mut wal = path.as_os_str().to_owned();
    wal.push("-wal");
    // A read-only open leaves an empty log, which holds nothing.
    let wal = std::fs::metadata(wal)
        .ok()
        .filter(|wal| wal.len() > 0)
        .map_or_else(String::new, |wal| describe(&wal));
    Ok((
        format!("{}/{wal}", describe(&main)),
        crate::reader::mtime_ns(&main) / 1_000_000,
    ))
}

/// Reads what changed below `dirs` into `databases`. A deleted database keeps counting while
/// any of its usage is inside the retention period. With `only` the databases of other sessions
/// stay as they are known. Returns whether anything changed.
pub(crate) fn scan(
    databases: &mut Databases,
    dirs: &[PathBuf],
    since_ms: i64,
    retention_cutoff_ms: i64,
    only: Option<&[&str]>,
) -> (Vec<Folder>, bool) {
    let mut changed = false;
    let mut failed = Vec::new();
    let mut existing = HashSet::new();
    let mut visited = HashSet::new();
    // (index of its folder, path), in walk order.
    let mut listed: Vec<(usize, PathBuf)> = Vec::new();
    for (root, dir) in dirs.iter().enumerate() {
        let real = dunce::canonicalize(dir).unwrap_or_else(|_| dir.clone());
        let mut found = Vec::new();
        if walk(dir, &real, &mut found, &mut failed) {
            existing.insert(root);
        }
        for path in found {
            if visited.insert(path.clone()) {
                listed.push((root, path));
            }
        }
    }

    let mut retained = Vec::new();
    databases.retain(|path, database| {
        if visited.contains(path) {
            return true;
        }
        let root = dirs.iter().position(|dir| path.starts_with(dir));
        let recent = database.data.as_ref().is_some_and(|data| {
            data.candidates
                .iter()
                .any(|candidate| candidate.at_ms >= retention_cutoff_ms)
        });
        match root.filter(|_| recent) {
            Some(root) => {
                retained.push((root, path.clone()));
                true
            }
            None => {
                changed = true;
                false
            }
        }
    });

    let mut present = Vec::new();
    for (root, path) in listed {
        let wanted = |session: &str| path.file_stem().is_some_and(|stem| stem == session);
        if only.is_some_and(|only| !only.iter().any(|session| wanted(session))) {
            if databases.contains_key(&path) {
                present.push((root, path));
            }
            continue;
        }
        let read = fingerprint(&path)
            .map_err(|_| ())
            .and_then(|(now, file_at)| {
                if databases.get(&path).is_some_and(|d| d.fingerprint == now) {
                    return Ok(());
                }
                let session = path
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let data = read_database(&path, &session, file_at).map_err(|error| {
                    tracing::debug!(%error, path = %path.display(), "Antigravity database unread");
                })?;
                databases.insert(
                    path.clone(),
                    Database {
                        fingerprint: now,
                        data,
                    },
                );
                changed = true;
                Ok(())
            });
        if read.is_ok() {
            present.push((root, path));
        } else {
            changed |= databases.shift_remove(&path).is_some();
            failed.push(path);
        }
    }
    if !retained.is_empty() {
        for (root, path) in retained {
            existing.insert(root);
            present.push((root, path));
        }
        present.sort();
    }

    let mut resolved = resolve(&present, databases);
    let folders = dirs
        .iter()
        .enumerate()
        .map(|(root, dir)| {
            let failed = failed.iter().any(|path| path.starts_with(dir));
            let files = (existing.contains(&root) || failed).then(|| {
                present
                    .iter()
                    .zip(&mut resolved)
                    .filter(|((owner, _), _)| *owner == root)
                    .map(|(_, records)| {
                        let mut records = std::mem::take(records);
                        records.retain(|record| record.at_ms >= since_ms);
                        records
                    })
                    .collect()
            });
            Folder {
                dir: dir.clone(),
                files,
                failed,
            }
        })
        .collect();
    (folders, changed)
}

fn find(parents: &mut [usize], mut index: usize) -> usize {
    while parents[index] != index {
        parents[index] = parents[parents[index]];
        index = parents[index];
    }
    index
}

/// Fills in model names and merges the records that are one request, which may sit in the
/// steps and the generations of several databases.
fn resolve(present: &[(usize, PathBuf)], databases: &Databases) -> Vec<Vec<Found>> {
    let data: Vec<Option<&Data>> = present
        .iter()
        .map(|(_, path)| databases.get(path).and_then(|d| d.data.as_ref()))
        .collect();
    let mut models = IndexMap::new();
    for data in data.iter().flatten() {
        for (id, model) in &data.models {
            remember(&mut models, *id, model.as_deref());
        }
    }

    struct Group {
        record: Candidate,
        size: usize,
        /// The first candidate of the group decides session and database.
        owner: usize,
        file: usize,
    }
    let mut parents: Vec<usize> = Vec::new();
    let mut groups: Vec<Group> = Vec::new();
    let mut identities: HashMap<&str, usize> = HashMap::new();
    for (file, data) in data.iter().enumerate() {
        for candidate in data.iter().flat_map(|data| &data.candidates) {
            let learned = models.get(&candidate.model_id).and_then(Option::as_deref);
            let ambiguous = models.get(&candidate.model_id).is_some_and(Option::is_none);
            let fallback = known_model(candidate.model_id).filter(|_| !ambiguous);
            let mut record = candidate.clone();
            if record.model_quality != 4 {
                if let Some(name) = learned {
                    record.model = name.to_owned();
                    record.model_quality = 3;
                } else if let Some(name) = fallback {
                    record.model = name.to_owned();
                    record.model_quality = 2;
                } else if record.model.is_empty() {
                    record.model = if record.model_id > 0 {
                        format!("antigravity-model-{}", record.model_id)
                    } else {
                        "antigravity-unknown".to_owned()
                    };
                }
            }
            let index = groups.len();
            parents.push(index);
            groups.push(Group {
                record,
                size: 1,
                owner: index,
                file,
            });
            for key in &candidate.keys {
                if let Some(&existing) = identities.get(key.as_str()) {
                    merge(&mut parents, index, existing, &mut groups);
                }
                identities.insert(key, index);
            }
        }
    }

    fn merge(parents: &mut [usize], left: usize, right: usize, groups: &mut [Group]) {
        let (mut a, mut b) = (find(parents, left), find(parents, right));
        if a == b {
            return;
        }
        if groups[a].size < groups[b].size {
            std::mem::swap(&mut a, &mut b);
        }
        let (target, source) = (&groups[a], &groups[b]);
        let first = if target.owner < source.owner { a } else { b };
        let best_model = match source
            .record
            .model_quality
            .cmp(&target.record.model_quality)
        {
            std::cmp::Ordering::Equal => first,
            std::cmp::Ordering::Greater => b,
            std::cmp::Ordering::Less => a,
        };
        let best_time = if source.record.time_quality > target.record.time_quality
            || (source.record.time_quality == target.record.time_quality
                && source.record.at_ms < target.record.at_ms)
        {
            b
        } else {
            a
        };
        let mut record = groups[first].record.clone();
        record.model.clone_from(&groups[best_model].record.model);
        record.model_quality = groups[best_model].record.model_quality;
        record.at_ms = groups[best_time].record.at_ms;
        record.time_quality = groups[best_time].record.time_quality;
        record.totals = target.record.totals.max(source.record.totals);
        let (owner, file) = (groups[first].owner, groups[first].file);
        let size = target.size + source.size;
        groups[a] = Group {
            record,
            size,
            owner,
            file,
        };
        parents[b] = a;
    }

    let mut files: Vec<Vec<Found>> = present.iter().map(|_| Vec::new()).collect();
    for (index, group) in groups.into_iter().enumerate() {
        if parents[index] != index {
            continue;
        }
        let record = group.record;
        files[group.file].push(Found {
            at_ms: record.at_ms,
            key: records::key(&["antigravity", &record.identity]),
            model: record.model,
            session: record.session,
            totals: record.totals,
        });
    }
    files
}
