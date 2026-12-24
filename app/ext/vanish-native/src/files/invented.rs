//! The files and changes of the invented projects, for tests and pictures. They answer what a
//! server would, so everything else here runs as it does in the app.
//!
//! What goes wrong is chosen by what is asked: a text with "CONFLICT" finds the file changed on
//! disk, one with "DISK FULL" cannot be written, comparing with `fix/upload-timeout` fails, with
//! `feature/health-check` finds nothing, with `origin/release/2.3` never ends.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::Deserialize;
use serde_json::{Value, json};
use vanish_client::files::diff::Query;
use vanish_client::files::document::revision;
use vanish_client::files::search::letters;
use vanish_client::files::wire::Turn;

use crate::ask::SILENCE;

const HARBOR: &str = "C:/work/harbor-api";
const QUEUE: &str = "C:/work/worktrees/harbor-api/refactor-queue";
const LANTERN: &str = "C:/work/paper-lantern";
const ORCHARD: &str = "C:/work/orchard";
const SCRATCH: &str = "C:/work/scratch";
/// As much of a file as the server sends.
const READ: usize = 1024 * 1024;
/// Not read at first: the server leaves it out of its answer.
const GONE: &str = "docs/notes.md";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Change {
    path: String,
    previous_path: Option<String>,
    change_type: String,
    additions: u32,
    deletions: u32,
    patch: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Commit {
    sha: String,
    subject: String,
    committed_at: String,
    files: Vec<Change>,
}

#[derive(Deserialize)]
struct InventedTurn {
    number: u32,
    at: String,
    diff: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Scopes {
    branch: Vec<Change>,
    working_tree: Vec<Change>,
}

/// By this name `Deserialize` does not see a borrowed field.
type Included = &'static [u8];

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Content {
    Text(String),
    /// An image.
    Base64(String),
    #[serde(skip)]
    Binary,
    #[serde(skip)]
    Bytes(Included),
}

#[derive(Deserialize)]
struct Project {
    branch: String,
    files: BTreeMap<String, Content>,
    ignored: Vec<String>,
    scopes: Scopes,
    commits: Vec<Commit>,
    turns: Vec<InventedTurn>,
}

type Disk = BTreeMap<String, Content>;

thread_local! {
    static PROJECT: Project = serde_json::from_str(include_str!("invented.json")).expect("the invented project is JSON");
    static DISKS: RefCell<HashMap<String, Disk>> = RefCell::default();
    /// How often the file that is gone is still left out.
    static MISSES: Cell<u32> = const { Cell::new(0) };
}

fn harbor() -> Disk {
    let mut files = PROJECT.with(|project| project.files.clone());
    let line = |n: u32| {
        format!(
            "2026-12-24T10:{:02}:00Z info job {n} taken by worker {}, kind mail, attempt 1\n",
            n % 60,
            n % 4
        )
    };
    let tide = |n: u32| {
        let (low, high) = (n % 12, (n + 6) % 12);
        format!(
            "{n},{low}:{:02},{high}:{:02},station {}\n",
            (n * 7) % 60,
            (n * 11) % 60,
            n % 9
        )
    };
    let tides = format!(
        "day,low,high,station\n{}",
        (0..5_000).map(tide).collect::<String>()
    );
    files.extend([
        ("assets/broken.ttf".to_owned(), Content::Bytes(b"no font")),
        ("assets/harbor.bin".to_owned(), Content::Binary),
        ("assets/horn.wav".to_owned(), Content::Bytes(b"no sound")),
        (
            "assets/private.zip".to_owned(),
            Content::Bytes(include_bytes!("invented/private.zip")),
        ),
        (
            "assets/release.zip".to_owned(),
            Content::Bytes(include_bytes!("invented/release.zip")),
        ),
        ("assets/tour.mp4".to_owned(), Content::Bytes(b"no film")),
        (
            "data/harbor.sqlite".to_owned(),
            Content::Bytes(include_bytes!("invented/harbor.sqlite")),
        ),
        (
            "data/events.log".to_owned(),
            Content::Text((0..30_000).map(line).collect()),
        ),
        ("data/tides.csv".to_owned(), Content::Text(tides)),
        (
            "docs/arrival.mmd".to_owned(),
            Content::Text("flowchart LR\n  Ship --> Berth\n  Berth --> Unload\n".to_owned()),
        ),
        (
            "docs/broken.mmd".to_owned(),
            Content::Text("flowchart LR\n  Ship[Never closed --> Berth\n".to_owned()),
        ),
        (
            "data/tides.ipynb".to_owned(),
            Content::Text(include_str!("invented/tides.ipynb").to_owned()),
        ),
        (
            "docs/locked.md".to_owned(),
            Content::Text("# Locked\n\nThis file may only be read.\n".to_owned()),
        ),
    ]);
    files
}

fn lantern() -> Disk {
    let file = |n: u32| {
        let path = format!("src/area{}/part{}/file{n}.ts", n % 60, n % 7);
        (
            path,
            Content::Text(format!("export const value{n} = {n};\n")),
        )
    };
    let readme = (
        "README.md".to_owned(),
        Content::Text("# paper-lantern\n".to_owned()),
    );
    (0..3_000).map(file).chain([readme]).collect()
}

fn disk<T>(folder: &str, look: impl FnOnce(&mut Disk) -> T) -> T {
    let text = |path: &str, text: &str| (path.to_owned(), Content::Text(text.to_owned()));
    DISKS.with(|disks| {
        let mut disks = disks.borrow_mut();
        let disk = disks
            .entry(folder.to_owned())
            .or_insert_with(|| match folder {
                HARBOR | QUEUE => harbor(),
                LANTERN => lantern(),
                ORCHARD => Disk::from([
                    text("README.md", "# orchard\n"),
                    text("seed/orchards.sql", "insert into orchards values (1);\n"),
                    text("src/seed.ts", "export const seed = 1;\n"),
                ]),
                _ => Disk::new(),
            });
        look(disk)
    })
}

/// Where an invented chat works; without one, where a new chat of the project would.
pub fn folder(thread: Option<&str>, project: Option<&str>) -> Option<String> {
    let folder = match (thread, project) {
        (Some("queue"), _) => QUEUE,
        (_, Some("harbor")) | (Some("flaky" | "limits"), None) => HARBOR,
        (_, Some("lantern")) | (Some("theme" | "docs"), None) => LANTERN,
        (_, Some("orchard")) | (Some("seed"), None) => ORCHARD,
        (_, Some(project)) => {
            return Some(format!("C:/work/{}", project.trim_start_matches("clone-")));
        }
        (Some(_), None) => SCRATCH,
        (None, None) => return None,
    };
    Some(folder.to_owned())
}

/// The turns of an invented chat, the newest first.
pub fn turns(thread: Option<&str>) -> Vec<Turn> {
    if thread != Some("queue") {
        return Vec::new();
    }
    let turn = |turn: &InventedTurn| Turn {
        number: turn.number,
        at: turn
            .at
            .parse::<jiff::Timestamp>()
            .map_or(0, |at| at.as_millisecond()),
        files: turn.diff.matches("diff --git ").count() as u64,
        lines: turn
            .diff
            .lines()
            .filter(|line| line.starts_with(['+', '-']))
            .count() as u64,
    };
    PROJECT.with(|project| project.turns.iter().rev().map(turn).collect())
}

/// The bytes of a file.
pub fn bytes(folder: &str, path: &str) -> Option<Vec<u8>> {
    disk(folder, |files| match files.get(path)? {
        Content::Text(text) => Some(text.clone().into_bytes()),
        Content::Bytes(bytes) => Some(bytes.to_vec()),
        Content::Base64(_) | Content::Binary => Some(vec![0; 48_213]),
    })
}

fn field<'a>(input: &'a Value, name: &str) -> &'a str {
    input[name].as_str().unwrap_or_default()
}

/// Answers a method for the invented projects.
pub fn answer(method: &str, input: &Value) -> Option<Result<Value, String>> {
    let folder = field(input, "cwd");
    Some(match method {
        "projects.listEntries" => list(folder, field(input, "directoryPath")),
        "projects.searchEntries" => Ok(search(folder, field(input, "query"), limit(input))),
        "projects.searchContents" => Ok(search_contents(folder, input)),
        "projects.readFile" => read(folder, input),
        "projects.writeFile" => write(folder, input),
        "assets.createUrl" => address(&input["resource"]),
        "review.getDiffPreview" => preview(folder, input),
        "review.getDiffFileContents" => contents(folder, field(input, "newPath")),
        "review.getBranchCommits" => Ok(commits(folder)),
        "orchestration.getTurnDiff" | "orchestration.getFullThreadDiff" => turn(input),
        "orchestration.getTurnItem" => Ok(step(input)),
        _ => return None,
    })
}

fn limit(input: &Value) -> usize {
    input["limit"]
        .as_u64()
        .and_then(|limit| usize::try_from(limit).ok())
        .unwrap_or(usize::MAX)
}

/// Whether Git ignores a file, or everything in a folder.
fn ignored(files: &Disk, path: &str) -> bool {
    let inside = format!("{path}/");
    PROJECT.with(|project| {
        let is = |file: &str| project.ignored.iter().any(|ignored| ignored == file);
        let mut below = files
            .keys()
            .filter(|file| file.starts_with(&inside))
            .peekable();
        is(path) || (below.peek().is_some() && below.all(|file| is(file)))
    })
}

fn entry(files: &Disk, path: &str, folder: bool) -> Value {
    let kind = if folder { "directory" } else { "file" };
    json!({ "path": path, "kind": kind, "ignored": ignored(files, path) })
}

fn list(folder: &str, path: &str) -> Result<Value, String> {
    if path == "deploy" {
        return Err("The folder could not be read.".to_owned());
    }
    let above = if path.is_empty() {
        String::new()
    } else {
        format!("{path}/")
    };
    disk(folder, |files| {
        let mut found = BTreeSet::new();
        for file in files.keys() {
            let Some(rest) = file.strip_prefix(&above) else {
                continue;
            };
            found.insert(match rest.split_once('/') {
                Some((name, _)) => (format!("{above}{name}"), true),
                None => (file.clone(), false),
            });
        }
        if found.is_empty() && !path.is_empty() {
            return Err(format!("There is no folder {path}."));
        }
        let entries: Vec<Value> = found
            .iter()
            .map(|(path, folder)| entry(files, path, *folder))
            .collect();
        Ok(json!({ "entries": entries, "truncated": false }))
    })
}

fn search(folder: &str, query: &str, limit: usize) -> Value {
    disk(folder, |files| {
        let found = files
            .keys()
            .filter(|path| query.trim().is_empty() || !letters(path, query).is_empty());
        let entries: Vec<Value> = found
            .clone()
            .take(limit)
            .map(|path| entry(files, path, false))
            .collect();
        json!({ "entries": entries, "truncated": found.count() > limit })
    })
}

fn search_contents(folder: &str, input: &Value) -> Value {
    let on = |name: &str| input[name].as_bool().unwrap_or_default();
    let mut query = Query {
        text: field(input, "query").to_owned(),
        case: on("caseSensitive"),
        word: on("wholeWord"),
        regex: on("useRegex"),
    };
    let mut failure = None;
    let regex = query.compile().or_else(|why| {
        failure = Some(why);
        query.regex = false;
        query.compile()
    });
    let Ok(regex) = regex else {
        return json!({ "matches": [], "truncated": false });
    };
    let limit = limit(input);
    let mut matches = Vec::new();
    disk(folder, |files| {
        for (path, content) in files.iter().filter(|(path, _)| !ignored(files, path)) {
            let Content::Text(text) = content else {
                continue;
            };
            for (index, line) in text.lines().enumerate() {
                let place = |byte: usize| line[..byte].encode_utf16().count();
                let found = regex.find_iter(line).filter(|found| !found.is_empty());
                let ranges: Vec<Value> = found
                    .map(
                        |found| json!({ "start": place(found.start()), "end": place(found.end()) }),
                    )
                    .collect();
                if !ranges.is_empty() {
                    matches.push(json!({ "path": path, "lineNumber": index + 1, "lineContent": line, "matchRanges": ranges }));
                }
                if matches.len() > limit {
                    return;
                }
            }
        }
    });
    let truncated = matches.len() > limit;
    matches.truncate(limit);
    let mut answer = json!({ "matches": matches, "truncated": truncated });
    if let Some(why) = failure {
        answer["regexFallbackError"] = why.into();
    }
    answer
}

fn read(folder: &str, input: &Value) -> Result<Value, String> {
    let path = field(input, "relativePath");
    disk(folder, |files| match files.get(path) {
        Some(Content::Text(text)) => {
            let start = &text[..text.floor_char_boundary(READ)];
            Ok(json!({
                "relativePath": path,
                "contents": start,
                "byteLength": text.len(),
                "truncated": start.len() < text.len(),
                "readOnly": path == "docs/locked.md",
            }))
        }
        Some(_) => Err(format!(
            "Workspace file '{path}' is binary and cannot be previewed as text."
        )),
        None if files
            .keys()
            .any(|file| file.starts_with(&format!("{path}/"))) =>
        {
            Err(format!("Workspace path is not a file: {path}"))
        }
        None if input["allowMissing"] == true => Ok(
            json!({ "relativePath": path, "contents": "", "byteLength": 0, "truncated": false, "exists": false }),
        ),
        None => Err(format!("'{path}' does not exist.")),
    })
}

fn write(folder: &str, input: &Value) -> Result<Value, String> {
    let (path, text) = (field(input, "relativePath"), field(input, "contents"));
    if text.contains("DISK FULL") {
        return Err("There is not enough space on the disk.".to_owned());
    }
    disk(folder, |files| {
        if let (Some(known), Some(Content::Text(now))) =
            (input["ifRevisions"].as_array(), files.get(path))
        {
            let now = revision(now);
            if text.contains("CONFLICT") || known.iter().all(|known| known.as_str() != Some(&now)) {
                return Err(format!(
                    "Workspace file '{path}' changed on disk and was not written."
                ));
            }
        }
        files.insert(path.to_owned(), Content::Text(text.to_owned()));
        Ok(json!({ "relativePath": path }))
    })
}

fn address(resource: &Value) -> Result<Value, String> {
    disk(field(resource, "cwd"), |files| {
        match files.get(field(resource, "path")) {
            Some(Content::Base64(image)) => Ok(
                json!({ "relativeUrl": format!("data:image/png;base64,{image}"), "expiresAt": 0 }),
            ),
            Some(Content::Bytes(bytes)) => Ok(
                json!({ "relativeUrl": super::as_url("application/octet-stream", bytes), "expiresAt": 0 }),
            ),
            _ => Err("The file could not be loaded.".to_owned()),
        }
    })
}

/// 500 files with 50 changed lines each.
fn many() -> Vec<Change> {
    let file = |n: u32| {
        let line =
            |at: u32| format!("-  old({n}, {at});\n+  const value{at} = compute({n}, {at});\n");
        let path = format!("src/area{}/file{n}.ts", n % 20);
        let lines: String = (0..50).map(line).collect();
        Change {
            patch: format!(
                "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,50 +1,50 @@\n{lines}"
            ),
            path,
            previous_path: None,
            change_type: "change".to_owned(),
            additions: 50,
            deletions: 50,
        }
    };
    (0..500).map(file).collect()
}

fn preview(folder: &str, input: &Value) -> Result<Value, String> {
    let base = input["baseRef"].as_str().unwrap_or("main");
    match base {
        "fix/upload-timeout" => return Err(format!("fatal: bad revision '{base}'")),
        "origin/release/2.3" => return Err(SILENCE.to_owned()),
        _ => {}
    }
    if folder == LANTERN {
        return Ok(answered(
            input,
            "branch-range",
            (Some(base), Some("main")),
            None,
            &many(),
        ));
    }
    PROJECT.with(|project| {
        if let Some(sha) = input["commitSha"].as_str() {
            let commit = project
                .commits
                .iter()
                .find(|commit| commit.sha.starts_with(sha));
            let commit = commit.ok_or_else(|| format!("Unknown commit {sha}"))?;
            let parent = format!("{}^", commit.sha);
            let refs = (Some(parent.as_str()), Some(commit.sha.as_str()));
            return Ok(answered(
                input,
                "commit",
                refs,
                Some(&commit.subject),
                &commit.files,
            ));
        }
        let own = folder == QUEUE;
        if field(input, "sourceKind") == "working-tree" {
            let files: &[Change] = if own {
                &project.scopes.working_tree
            } else {
                &[]
            };
            if input["metadataOnly"] == true {
                MISSES.set(2);
            }
            return Ok(answered(input, "working-tree", (None, None), None, files));
        }
        let files: &[Change] = if own && base != "feature/health-check" {
            &project.scopes.branch
        } else {
            &[]
        };
        let refs = (Some(base), Some(project.branch.as_str()));
        Ok(answered(input, "branch-range", refs, None, files))
    })
}

fn answered(
    input: &Value,
    kind: &str,
    (base, head): (Option<&str>, Option<&str>),
    subject: Option<&str>,
    files: &[Change],
) -> Value {
    let on = |name: &str| input[name] == true;
    let mut answer = json!({ "cwd": input["cwd"], "generatedAt": "2026-12-24T10:00:00.000Z" });
    let new = |file: &&Change| file.change_type == "new" && kind != "commit";
    let listed: Vec<&Change> = if on("trackedOnly") {
        let later = files.iter().any(|file| new(&file));
        if later {
            answer["incomplete"] = true.into();
            answer["completionToken"] = "later".into();
        }
        files.iter().filter(|file| !new(file)).collect()
    } else if on("completionDelta") {
        answer["completionMode"] = "append-files".into();
        files.iter().filter(new).collect()
    } else if let Some(wanted) = input["files"].as_array() {
        let is_wanted = |file: &&Change| {
            wanted
                .iter()
                .any(|wanted| field(wanted, "path") == file.path)
        };
        let gone = |file: &&Change| kind == "working-tree" && file.path == GONE && miss();
        files
            .iter()
            .filter(is_wanted)
            .filter(|file| !gone(file))
            .collect()
    } else {
        files.iter().collect()
    };
    let stat = |file: &&Change| {
        json!({
            "path": file.path,
            "previousPath": file.previous_path,
            "changeType": file.change_type,
            "additions": file.additions,
            "deletions": file.deletions,
            "fingerprint": format!("{}:{}", file.path, file.patch.len()),
        })
    };
    let deferred = on("metadataOnly");
    let diff: String = if deferred {
        String::new()
    } else {
        listed.iter().map(|file| file.patch.as_str()).collect()
    };
    let mut source = json!({
        "id": kind,
        "kind": kind,
        "title": kind,
        "baseRef": base,
        "headRef": head,
        "diff": diff,
        "diffHash": "invented",
        "truncated": false,
        "patchesDeferred": deferred,
        "files": listed.iter().map(stat).collect::<Vec<Value>>(),
    });
    if let Some(subject) = subject {
        source["commitSubject"] = subject.into();
    }
    answer["sources"] = json!([source]);
    answer
}

/// Whether the file is left out this time.
fn miss() -> bool {
    let left = MISSES.get();
    MISSES.set(left.saturating_sub(1));
    left > 0
}

fn contents(folder: &str, path: &str) -> Result<Value, String> {
    disk(folder, |files| match files.get(path) {
        Some(Content::Text(text)) => Ok(json!({ "oldContents": "", "newContents": text })),
        _ => Err("This file has no text.".to_owned()),
    })
}

fn commits(folder: &str) -> Value {
    let commit = |commit: &Commit| json!({ "sha": commit.sha, "subject": commit.subject, "committedAt": commit.committed_at });
    let commits: Vec<Value> = PROJECT.with(|project| {
        let own = folder == QUEUE;
        project.commits.iter().filter(|_| own).map(commit).collect()
    });
    json!({ "commits": commits, "truncated": false })
}

fn turn(input: &Value) -> Result<Value, String> {
    let number = input["toTurnCount"].as_u64().unwrap_or_default();
    PROJECT.with(|project| {
        let turn = project
            .turns
            .iter()
            .find(|turn| u64::from(turn.number) == number);
        let turn =
            turn.ok_or_else(|| format!("Checkpoint ref is unavailable for turn {number}."))?;
        Ok(json!({
            "fromTurnCount": number.saturating_sub(1),
            "toTurnCount": number,
            "threadId": input["threadId"],
            "diff": turn.diff,
        }))
    })
}

fn step(input: &Value) -> Value {
    let patch = PROJECT.with(|project| {
        let mut files = project.scopes.branch.iter();
        files
            .find(|file| file.path == "src/queue/worker.ts")
            .map(|file| file.patch.clone())
    });
    let time = "2026-12-24T10:00:00.000Z";
    json!({
        "item": {
            "type": "file_change",
            "id": input["itemId"],
            "threadId": input["threadId"],
            "runId": null,
            "nodeId": null,
            "providerThreadId": null,
            "providerTurnId": null,
            "nativeItemRef": null,
            "parentItemId": null,
            "ordinal": 0,
            "status": "completed",
            "title": null,
            "startedAt": time,
            "completedAt": time,
            "updatedAt": time,
            "fileName": "src/queue/worker.ts",
            "operation": "edit",
            "diffStr": patch,
        }
    })
}
