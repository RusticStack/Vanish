//! Runs one scenario through the TypeScript driver and then through the Rust one, at the same
//! path, and compares every answer and the complete state after every step.

#![allow(dead_code)]

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use vanish_git::worktree::{CreateWorktreeOptions, ProgressSink, SubmoduleMode, WorktreeProgress};
use vanish_git::{DriverError, DriverPaths, Git, GitDriver, GitOptions};

use crate::support;

pub fn ts_server() -> Option<PathBuf> {
    let server = std::env::var_os("VANISH_TS_SERVER").map_or_else(
        || {
            let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
            dunce::canonicalize(manifest)
                .unwrap_or_else(|_| manifest.to_path_buf())
                .join("../../../apps/server")
        },
        PathBuf::from,
    );
    server.join("node_modules").exists().then_some(server)
}

pub struct Oracle {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    _base: tempfile::TempDir,
}

impl Oracle {
    /// `None` when the TypeScript code is not there to compare with.
    pub fn start() -> Option<Self> {
        let Some(server) = ts_server() else {
            eprintln!("skipped: no TypeScript server to compare with (set VANISH_TS_SERVER)");
            return None;
        };
        let base = tempfile::tempdir().unwrap();
        let script = dunce::canonicalize(env!("CARGO_MANIFEST_DIR"))
            .unwrap()
            .join("tests/oracle/driver.mjs");
        let mut child = Command::new("node")
            .arg(script)
            .current_dir(&server)
            .envs(support::git_env())
            .env(ALLOW_PROTOCOL.0, ALLOW_PROTOCOL.1)
            .env("VANISH_TS_SERVER", &server)
            .env("VANISH_ORACLE_BASE", base.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Some(Self {
            child,
            stdin,
            stdout,
            _base: base,
        })
    }

    pub fn call(&mut self, op: &str, args: &Value) -> Value {
        writeln!(self.stdin, "{}", json!({ "op": op, "args": args })).unwrap();
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|_| panic!("oracle answered {line:?} to {op}"))
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub enum Step<'a> {
    /// A driver call, with `$ROOT` in string arguments standing for the scenario's directory.
    Call(&'static str, Value),
    /// Something that happens outside the driver.
    Do(&'a dyn Fn(&Path)),
}

pub fn call<'a>(op: &'static str, args: Value) -> Step<'a> {
    Step::Call(op, args)
}

/// Submodules in these tests are cloned from folders.
const ALLOW_PROTOCOL: (&str, &str) = ("GIT_ALLOW_PROTOCOL", "file");

pub fn driver(root: &Path) -> GitDriver {
    let env = support::git_env()
        .into_iter()
        .chain([(ALLOW_PROTOCOL.0.into(), ALLOW_PROTOCOL.1.into())])
        .map(|(name, value)| (name, Some(value)))
        .collect();
    GitDriver::new(
        Git::new(GitOptions {
            ceiling_directory: None,
            env,
        }),
        DriverPaths {
            worktrees_dir: root.join("default-worktrees"),
            home_dir: root.join("home"),
        },
    )
}

fn substitute(value: &Value, root: &Path) -> Value {
    match value {
        Value::String(text) => match text.strip_prefix("$ROOT") {
            Some(rest) => {
                let rest = rest.replace('/', std::path::MAIN_SEPARATOR_STR);
                Value::String(format!("{}{rest}", root.display()))
            }
            None => value.clone(),
        },
        Value::Array(items) => items.iter().map(|item| substitute(item, root)).collect(),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, item)| (key.clone(), substitute(item, root)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn normalized(root: &Path, value: &Value) -> Value {
    serde_json::from_str(&support::normalize_root(root, &value.to_string())).unwrap()
}

/// The shared snapshot plus the worktree registrations, which live inside git directories.
pub fn snapshot(root: &Path) -> String {
    // An index inside a bare repository holds file times.
    let mut out: String = support::snapshot(root)
        .lines()
        .map(|line| match line.split_once("/index ro=") {
            Some((path, _)) if path.contains(".git/") => format!("{path}/index\n"),
            _ => format!("{line}\n"),
        })
        .collect();
    let mut admin = String::new();
    registrations(root, root, &mut admin);
    out.push_str(&support::normalize_root(root, &admin));
    out
}

fn sorted(directory: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    entries
}

fn registrations(root: &Path, directory: &Path, out: &mut String) {
    for path in sorted(directory) {
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !metadata.is_dir() {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        // A repository's git directory, or a bare one.
        if name == ".git" || name.ends_with(".git") {
            for admin in sorted(&path.join("worktrees")) {
                let relative = admin
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                writeln!(out, "registration {relative}").unwrap();
                for file in [
                    "HEAD",
                    "gitdir",
                    "commondir",
                    "locked",
                    "config.worktree",
                    "info/sparse-checkout",
                ] {
                    if let Ok(content) = std::fs::read_to_string(admin.join(file)) {
                        let content = vanish_recordings::renamed(&content);
                        let content = match file {
                            // Each side makes its own lock identity.
                            "locked" if content.starts_with("vanish-create-") => {
                                "vanish-create-*".to_owned()
                            }
                            _ => content,
                        };
                        writeln!(out, "  {file}: {content:?}").unwrap();
                    }
                }
            }
        } else {
            registrations(root, &path, out);
        }
    }
}

struct Recorded {
    answer: Value,
    state: String,
}

fn scenario_root() -> (tempfile::TempDir, PathBuf) {
    let base = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(base.path()).unwrap().join("root");
    (base, root)
}

/// Returns the answers, after checking that both implementations gave them and left the same
/// state behind.
pub async fn compare(
    oracle: &mut Oracle,
    name: &str,
    setup: &dyn Fn(&Path),
    steps: &[Step<'_>],
) -> Vec<Value> {
    let (base, root) = scenario_root();
    let build = || {
        std::fs::create_dir_all(&root).unwrap();
        setup(&root);
    };

    build();
    let mut expected = Vec::new();
    for step in steps {
        match step {
            Step::Do(change) => change(&root),
            Step::Call(op, args) => {
                let answer = oracle.call(op, &substitute(args, &root));
                expected.push(Recorded {
                    answer: normalized(&root, &answer),
                    state: snapshot(&root),
                });
            }
        }
    }
    std::fs::rename(&root, root.with_file_name("by-typescript")).unwrap();

    build();
    let rust = driver(&root);
    let mut answers = Vec::new();
    let mut expected = expected.into_iter();
    for step in steps {
        match step {
            Step::Do(change) => change(&root),
            Step::Call(op, args) => {
                let answer = dispatch(&rust, op, &substitute(args, &root)).await;
                let answer = normalized(&root, &answer);
                let want = expected.next().unwrap();
                let number = answers.len();
                assert_eq!(
                    answer, want.answer,
                    "{name}: answer to step {number} ({op} {args})"
                );
                rust.finish_index_refreshes().await;
                assert_same_state(
                    &snapshot(&root),
                    &want.state,
                    &format!("{name}: step {number} ({op} {args})"),
                );
                answers.push(answer);
            }
        }
    }
    drop(base);
    answers
}

fn assert_same_state(rust: &str, typescript: &str, context: &str) {
    if rust == typescript {
        return;
    }
    let (rust, typescript): (Vec<&str>, Vec<&str>) =
        (rust.lines().collect(), typescript.lines().collect());
    let at = rust
        .iter()
        .zip(&typescript)
        .position(|(a, b)| a != b)
        .unwrap_or_else(|| rust.len().min(typescript.len()));
    let around = |lines: &[&str]| lines[at.saturating_sub(3)..lines.len().min(at + 8)].join("\n");
    panic!(
        "{context}: state differs at line {at}\n--- typescript\n{}\n--- rust\n{}",
        around(&typescript),
        around(&rust)
    );
}

fn input<T: DeserializeOwned>(value: &Value) -> T {
    serde_json::from_value(value.clone()).unwrap()
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap()
}

fn path(value: &Value) -> &Path {
    Path::new(text(value))
}

fn reply<T: serde::Serialize>(result: Result<T, DriverError>) -> Value {
    match result {
        Ok(value) => json!({ "ok": value }),
        Err(DriverError::Git(error)) => json!({ "error": *error }),
        Err(other) => json!({ "error": { "_tag": "Defect", "detail": other.to_string() } }),
    }
}

async fn create_worktree(driver: &GitDriver, args: &Value) -> Value {
    let events: Arc<Mutex<Vec<Value>>> = Arc::default();
    let sink: Arc<ProgressSink> = {
        let events = events.clone();
        Arc::new(move |event| {
            let event = match event {
                WorktreeProgress::BranchCreated => json!("branchCreated"),
                WorktreeProgress::Claimed(path) => json!({ "claimed": path }),
                WorktreeProgress::SubmodulesStarted => json!("submodulesStarted"),
                WorktreeProgress::SubmodulesDisabled(by) => json!({ "submodulesDisabled": by }),
                WorktreeProgress::SubmodulesFinished { ok, .. } => {
                    json!({ "submodulesFinished": ok })
                }
                WorktreeProgress::Checkout { .. } | WorktreeProgress::SubmoduleLine(_) => return,
            };
            events.lock().unwrap().push(event);
        })
    };
    let settings = &args[1];
    let options = CreateWorktreeOptions {
        worktrees_directory: settings["worktreesDirectory"]
            .as_str()
            .unwrap_or("")
            .to_owned(),
        submodules: settings.get("submodules").map(input::<SubmoduleMode>),
        refresh_index_before_returning: settings["refreshIndexBeforeReturning"] == json!(true),
        progress: Some(sink),
    };
    let result = driver
        .create_worktree(&input(&args[0]), &options, &CancellationToken::new())
        .await;
    let succeeded = result.is_ok();
    let mut answer = reply(result);
    let events = json!(*events.lock().unwrap());
    if succeeded {
        answer["ok"]["events"] = events;
    } else {
        answer["events"] = events;
    }
    answer
}

pub async fn dispatch(driver: &GitDriver, op: &str, args: &Value) -> Value {
    let cancel = &CancellationToken::new();
    let first = &args[0];
    let field = |name: &str| text(&first[name]);
    let cwd = || path(&first["cwd"]);
    match op {
        "listRefs" => reply(driver.list_refs(&input(first), cancel).await),
        "createRef" => reply(driver.create_ref(&input(first), cancel).await),
        "switchRef" => reply(driver.switch_ref(&input(first), cancel).await),
        "renameBranch" => reply(driver.rename_branch(&input(first), cancel).await),
        "deleteLocalBranch" => reply(void(
            driver.delete_local_branch(&input(first), cancel).await,
        )),
        "initRepo" => reply(void(driver.init_repo(cwd(), cancel).await)),
        "listLocalBranchNames" => reply(driver.list_local_branch_names(path(first), cancel).await),
        "createBranch" => reply(void(
            driver
                .create_branch(cwd(), field("branch"), field("startPoint"), cancel)
                .await,
        )),
        "resolveCommit" => reply(
            driver
                .resolve_commit(cwd(), field("revision"), cancel)
                .await
                .map(|sha| json!({ "commitSha": sha })),
        ),
        "readBranchBase" => reply(
            driver
                .read_branch_base(path(first), text(&args[1]), cancel)
                .await,
        ),
        "resolvePrimaryRemoteName" => reply(
            driver
                .resolve_primary_remote_name(path(first), cancel)
                .await,
        ),
        "resolvePublishedBranchRef" => reply(
            driver
                .resolve_published_branch_ref(path(first), text(&args[1]), cancel)
                .await,
        ),
        "resolveDefaultBranchName" => reply(
            driver
                .resolve_default_branch_name(path(first), text(&args[1]), cancel)
                .await,
        ),
        "remoteExists" => reply(
            driver
                .remote_exists(cwd(), field("remoteName"), cancel)
                .await,
        ),
        "remoteBranchExists" => reply(
            driver
                .remote_branch_exists(cwd(), field("remoteName"), field("refName"), cancel)
                .await,
        ),
        "ensureRemote" => reply(
            driver
                .ensure_remote(cwd(), field("preferredName"), field("url"), cancel)
                .await,
        ),
        "fetchRemote" => reply(void(
            driver
                .fetch_remote(
                    cwd(),
                    field("remoteName"),
                    first["refName"].as_str(),
                    cancel,
                )
                .await,
        )),
        "fetchRemoteBranch" => reply(void(
            driver
                .fetch_remote_branch(
                    cwd(),
                    field("remoteName"),
                    field("remoteBranch"),
                    field("localBranch"),
                    cancel,
                )
                .await,
        )),
        "fetchRemoteTrackingBranch" => reply(void(
            driver
                .fetch_remote_tracking_branch(
                    cwd(),
                    field("remoteName"),
                    field("remoteBranch"),
                    cancel,
                )
                .await,
        )),
        "setBranchUpstream" => reply(void(
            driver
                .set_branch_upstream(
                    cwd(),
                    field("branch"),
                    field("remoteName"),
                    field("remoteBranch"),
                    cancel,
                )
                .await,
        )),
        "fetchRefIntoBranch" => reply(void(
            driver
                .fetch_ref_into_branch(
                    cwd(),
                    first["remoteName"].as_str(),
                    field("ref"),
                    field("branch"),
                    cancel,
                )
                .await,
        )),
        "fetchRefCommit" => reply(
            driver
                .fetch_ref_commit(cwd(), first["remoteName"].as_str(), field("ref"), cancel)
                .await
                .map(|sha| json!({ "commitSha": sha })),
        ),
        "resolveRemoteTrackingCommit" => reply(
            driver
                .resolve_remote_tracking_commit(
                    cwd(),
                    field("refName"),
                    field("fallbackRemoteName"),
                    cancel,
                )
                .await,
        ),
        "resolveWorktreeBaseRemote" => reply(
            driver
                .resolve_worktree_base_remote(cwd(), field("refName"), cancel)
                .await,
        ),
        "fetchWorktreeBaseCommit" => reply(
            driver
                .fetch_worktree_base_commit(cwd(), field("refName"), None, cancel)
                .await,
        ),
        "refreshCheckedOutBranch" => reply(
            driver
                .refresh_checked_out_branch(&input(first), cancel)
                .await,
        ),
        "pullCurrentBranch" => reply(driver.pull_current_branch(path(first), cancel).await),
        "createWorktree" => create_worktree(driver, args).await,
        "removeWorktree" => reply(void(driver.remove_worktree(&input(first), cancel).await)),
        "pruneWorktrees" => reply(void(driver.prune_worktrees(cwd(), cancel).await)),
        "listWorktreePaths" => reply(driver.list_worktree_paths(path(first), None, cancel).await),
        other => panic!("no such operation: {other}"),
    }
}

/// The TypeScript side answers `null` for operations that return nothing.
fn void(result: Result<(), DriverError>) -> Result<Value, DriverError> {
    result.map(|()| Value::Null)
}
