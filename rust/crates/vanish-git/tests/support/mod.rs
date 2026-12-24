//! Temporary repositories, the TypeScript oracle and complete snapshots of a repository's state.

#![allow(dead_code)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "clippy.toml exempts test functions, not the helpers beside them"
)]

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Mutex, OnceLock};

use serde_json::{Value, json};
use vanish_git::{Git, GitOptions};
use vanish_recordings::renamed;

/// An empty file standing in for the user's global and system config.
pub fn empty_config() -> &'static Path {
    static EMPTY: OnceLock<PathBuf> = OnceLock::new();
    EMPTY.get_or_init(|| {
        let path = std::env::temp_dir().join(format!("vanish-git-empty-{}", std::process::id()));
        std::fs::write(&path, "").unwrap();
        path
    })
}

pub fn git_env() -> Vec<(OsString, OsString)> {
    let empty = empty_config().as_os_str().to_owned();
    [
        ("GIT_CONFIG_GLOBAL", empty.clone()),
        ("GIT_CONFIG_SYSTEM", empty.clone()),
        ("XDG_CONFIG_HOME", empty.clone()),
        ("HOME", empty),
        ("GIT_TERMINAL_PROMPT", OsString::from("0")),
    ]
    .into_iter()
    .map(|(name, value)| (OsString::from(name), value))
    .collect()
}

/// A [`Git`] that never reads the machine's configuration.
pub fn git() -> Git {
    Git::new(GitOptions {
        ceiling_directory: None,
        env: git_env()
            .into_iter()
            .map(|(name, value)| (name, Some(value)))
            .collect(),
    })
}

fn command(cwd: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .current_dir(cwd)
        .envs(git_env())
        .env("GIT_AUTHOR_NAME", "A")
        .env("GIT_AUTHOR_EMAIL", "a@example.com")
        .env("GIT_AUTHOR_DATE", "@1700000000 +0000")
        .env("GIT_COMMITTER_NAME", "A")
        .env("GIT_COMMITTER_EMAIL", "a@example.com")
        .env("GIT_COMMITTER_DATE", "@1700000000 +0000")
        .args([
            "-c",
            "init.defaultBranch=main",
            "-c",
            "protocol.file.allow=always",
            "-c",
            "core.longpaths=true",
        ]);
    command
}

/// Runs git for test setup; it must succeed.
pub fn run(cwd: &Path, args: &[&str]) -> String {
    let output = command(cwd).args(args).output().unwrap();
    assert!(
        output.status.success(),
        "git {args:?} in {} failed: {}",
        cwd.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Runs git that may fail, such as a merge that conflicts.
pub fn try_run(cwd: &Path, args: &[&str]) -> (bool, String) {
    let output = command(cwd).args(args).output().unwrap();
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
    )
}

pub fn write(root: &Path, path: &str, contents: impl AsRef<[u8]>) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

/// Removes a file or folder, if it is there.
pub fn remove(root: &Path, path: &str) {
    let path = root.join(path);
    if path.is_dir() {
        std::fs::remove_dir_all(path).unwrap();
    } else if path.symlink_metadata().is_ok() {
        std::fs::remove_file(path).unwrap();
    }
}

/// A repository with the given committed files.
pub fn init(root: &Path, files: &[(&str, &str)]) {
    std::fs::create_dir_all(root).unwrap();
    run(root, &["init", "-q"]);
    for (path, contents) in files {
        write(root, path, contents);
    }
    if !files.is_empty() {
        commit_all(root, "initial");
    }
}

pub fn commit_all(root: &Path, message: &str) {
    run(root, &["add", "-A"]);
    run(root, &["commit", "-q", "--allow-empty", "-m", message]);
}

fn hex(bytes: &[u8]) -> String {
    if bytes.len() > 200 {
        let sum = bytes
            .iter()
            .fold(0_u64, |h, &b| h.wrapping_mul(1099511628211) ^ u64::from(b));
        return format!("{} bytes #{sum:x}", bytes.len());
    }
    format!("{:?}", String::from_utf8_lossy(bytes))
}

/// Every file, directory and link below `directory`, except inside git directories.
fn walk(root: &Path, directory: &Path, out: &mut String, repositories: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        writeln!(out, "unreadable {}", directory.display()).unwrap();
        return;
    };
    let mut entries: Vec<_> = entries.map(Result::unwrap).collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let path = entry.path();
        let relative = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if entry.file_name() == ".git" {
            repositories.push(directory.to_path_buf());
            if path.is_dir() {
                continue;
            }
        }
        let metadata = std::fs::symlink_metadata(&path).unwrap();
        if metadata.file_type().is_symlink() {
            let target = std::fs::read_link(&path).unwrap();
            writeln!(out, "link {relative} -> {}", target.display()).unwrap();
        } else if metadata.is_dir() {
            writeln!(out, "dir  {relative}").unwrap();
            walk(root, &path, out, repositories);
        } else {
            let contents =
                std::fs::read(&path).map_or_else(|e| format!("{:?}", e.kind()), |c| hex(&c));
            writeln!(
                out,
                "file {relative} ro={} {contents}",
                metadata.permissions().readonly()
            )
            .unwrap();
        }
    }
}

/// `git lfs install` writes a section's keys in a random order.
fn sorted_within_sections(config: &str) -> String {
    let mut sections: Vec<Vec<&str>> = vec![Vec::new()];
    for line in config.lines() {
        if line.starts_with('[') {
            sections.push(vec![line]);
        } else if let Some(section) = sections.last_mut() {
            section.push(line);
        }
    }
    for section in &mut sections {
        if let Some(keys) = section.get_mut(1..) {
            keys.sort_unstable();
        }
    }
    sections.concat().join("\n")
}

/// Objects never change, so each is read once however many snapshots name it.
fn immutable(root: &Path, args: &[&str]) -> String {
    static CACHE: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());
    let key = args.join(" ");
    if let Some(known) = CACHE.lock().unwrap().get(&key) {
        return known.clone();
    }
    let (ok, output) = try_run(root, args);
    if !ok {
        return String::new();
    }
    CACHE.lock().unwrap().insert(key, output.clone());
    output
}

/// A commit without what differs between two runs: its ids and dates.
fn describe_commit(root: &Path, commit: &str, depth: usize) -> String {
    let info = renamed(&immutable(
        root,
        &["log", "-1", "--format=%T%x00%P%x00%an%x00%cn%x00%B", commit],
    ));
    let fields: Vec<&str> = info.splitn(5, '\0').collect();
    if fields.len() < 5 {
        return "missing object".to_owned();
    }
    let mut out = format!(
        "by {}/{} message {:?}\n",
        fields[2],
        fields[3],
        normalize_marks(fields[4])
    );
    out.push_str(&immutable(
        root,
        &["ls-tree", "-r", "--full-tree", fields[0]],
    ));
    for (index, parent) in fields[1].split_whitespace().enumerate() {
        let author = renamed(&immutable(root, &["log", "-1", "--format=%an", parent]));
        if author.trim() == "Vanish" && depth < 2 {
            let described = describe_commit(root, parent, depth + 1);
            writeln!(out, "parent {index}: {{\n{described}}}").unwrap();
        } else {
            writeln!(out, "parent {index}: {parent}").unwrap();
        }
    }
    out
}

/// Reflog marks carry wall-clock seconds; only their count compares.
fn normalize_marks(message: &str) -> String {
    message
        .lines()
        .map(|line| match line.strip_prefix("Vanish-Head-Moved-At: ") {
            Some(rest) => format!(
                "Vanish-Head-Moved-At: * {}",
                rest.split(' ').nth(1).unwrap_or("")
            ),
            None => line.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Index, HEAD, refs, config and leftovers of one repository.
fn repository_state(root: &Path, out: &mut String) {
    let (ok, git_dir) = try_run(root, &["rev-parse", "--absolute-git-dir"]);
    if !ok {
        writeln!(out, "not a repository").unwrap();
        return;
    }
    let git_dir = PathBuf::from(git_dir.trim());
    let (_, head) = try_run(root, &["symbolic-ref", "-q", "HEAD"]);
    let (_, oid) = try_run(root, &["rev-parse", "-q", "--verify", "HEAD"]);
    writeln!(out, "HEAD {} {}", head.trim(), oid.trim()).unwrap();
    let (_, index) = try_run(
        root,
        &["ls-files", "--stage", "-v", "-z", "--full-name", ":/"],
    );
    writeln!(out, "index:\n{}", index.replace('\0', "\n")).unwrap();
    let (_, status) = try_run(
        root,
        &[
            "--no-optional-locks",
            "-c",
            "core.quotePath=true",
            "status",
            "--porcelain=v2",
            "--untracked-files=all",
            "--ignored",
        ],
    );
    writeln!(out, "status:\n{status}").unwrap();
    let (_, refs) = try_run(
        root,
        &[
            "for-each-ref",
            "--format=%(refname) %(objectname) %(symref)",
        ],
    );
    let refs = renamed(&refs);
    let mut refs: Vec<&str> = refs.lines().collect();
    refs.sort_unstable();
    for line in refs {
        let name = line.split(' ').next().unwrap();
        if name.starts_with("refs/vanish/") {
            let commit = line.split(' ').nth(1).unwrap();
            writeln!(out, "ref {name}: {}", describe_commit(root, commit, 0)).unwrap();
        } else {
            writeln!(out, "ref {line}").unwrap();
        }
    }
    let config = std::fs::read_to_string(git_dir.join("config")).unwrap_or_default();
    writeln!(
        out,
        "config:\n{}",
        sorted_within_sections(&renamed(&config))
    )
    .unwrap();
    let mut names: Vec<String> = std::fs::read_dir(&git_dir)
        .unwrap()
        .map(|e| renamed(&e.unwrap().file_name().to_string_lossy()))
        .filter(|name| name != "index")
        // A split index's name hashes the file times inside it.
        .map(|name| match name.strip_prefix("sharedindex.") {
            Some(_) => "sharedindex.*".to_owned(),
            None => name,
        })
        .collect();
    names.sort();
    writeln!(out, "git dir: {names:?}").unwrap();
    let mut objects: Vec<String> = std::fs::read_dir(git_dir.join("objects"))
        .map(|entries| {
            entries
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|name| name.len() != 2)
                .collect()
        })
        .unwrap_or_default();
    objects.sort();
    writeln!(out, "object dirs: {objects:?}").unwrap();
}

/// Everything an operation could have changed below `root`, with `root` itself spelled `$ROOT`.
pub fn snapshot(root: &Path) -> String {
    let mut out = String::new();
    let mut repositories = Vec::new();
    walk(root, root, &mut out, &mut repositories);
    repositories.sort();
    repositories.dedup();
    for repository in repositories {
        let relative = repository
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        writeln!(out, "== repository /{relative}").unwrap();
        repository_state(&repository, &mut out);
    }
    normalize_root(root, &out)
}

/// `text` with `root` spelled `$ROOT` and the names of the TypeScript side as ours.
pub fn normalize_root(root: &Path, text: &str) -> String {
    let native = root.to_string_lossy().into_owned();
    let forward = native.replace('\\', "/");
    let escaped = native.replace('\\', "\\\\");
    let text = text
        .replace(&escaped, "$ROOT")
        .replace(&native, "$ROOT")
        .replace(&forward, "$ROOT");
    renamed(&text)
}

/// The TypeScript implementation, as a child process answering one request per line.
pub struct Oracle {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Oracle {
    /// `None` when the TypeScript code or Node is not available.
    pub fn start() -> Option<Self> {
        Self::start_script("oracle.mjs", &[])
    }

    /// Runs another script of `tests/oracle`, with extra variables. `VANISH_TS_SERVER` names the
    /// TypeScript server when the crate is not beside it.
    pub fn start_script(name: &str, env: &[(&str, &str)]) -> Option<Self> {
        let manifest = dunce::canonicalize(env!("CARGO_MANIFEST_DIR")).ok()?;
        let script = manifest.join("tests/oracle").join(name);
        let server = std::env::var_os("VANISH_TS_SERVER")
            .map_or_else(|| manifest.join("../../../apps/server"), PathBuf::from);
        if !server.join("node_modules").exists() {
            return None;
        }
        let mut child = Command::new("node")
            .arg(script)
            .envs(env.iter().copied())
            .env("VANISH_TS_SERVER", server)
            .envs(git_env())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .ok()?;
        let stdin = child.stdin.take()?;
        let stdout = BufReader::new(child.stdout.take()?);
        Some(Self {
            child,
            stdin,
            stdout,
        })
    }

    pub fn call(&mut self, op: &str, input: Value) -> Value {
        let request = json!({ "op": op, "input": input });
        writeln!(self.stdin, "{request}").unwrap();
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
