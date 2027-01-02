//! Temporary repositories, complete snapshots of their state, and what was recorded of them.

#![allow(dead_code, unused_imports)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "clippy.toml exempts test functions, not the helpers beside them"
)]

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};

use serde_json::Value;
use vanish_git::{Git, GitOptions, VcsError};

mod recording;

pub use recording::{Recording, Scenario, step_name};

/// The name an error is recorded under.
pub fn tag(error: &VcsError) -> &'static str {
    match error {
        VcsError::Spawn { .. } => "VcsProcessSpawnError",
        VcsError::Exit { .. } => "VcsProcessExitError",
        VcsError::Timeout { .. } => "VcsProcessTimeoutError",
        VcsError::OutputRead { .. } => "VcsProcessOutputReadError",
        VcsError::OutputLimit { .. } => "VcsProcessOutputLimitError",
        VcsError::MissingExitCode { .. } => "VcsProcessMissingExitCodeError",
        VcsError::RepositoryDetection { .. } => "VcsRepositoryDetectionError",
        VcsError::Unsupported { .. } => "VcsUnsupportedOperationError",
        VcsError::CheckpointStorage { .. } => "VcsCheckpointStorageError",
        VcsError::Cancelled => "Interrupted",
        _ => "unknown",
    }
}

/// An empty file standing in for the user's global and system config.
pub fn empty_config() -> &'static Path {
    static EMPTY: OnceLock<PathBuf> = OnceLock::new();
    EMPTY.get_or_init(|| {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("vanish-git-empty");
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
        // Git words an error differently where the temporary folder is a disk of its own.
        ("GIT_DISCOVERY_ACROSS_FILESYSTEM", OsString::from("1")),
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

/// Writes a hook that git runs, on Linux too.
pub fn write_hook(root: &Path, path: &str, script: impl AsRef<[u8]>) {
    write(root, path, script);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(root.join(path), mode).unwrap();
    }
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

/// Every file, directory and link below `directory`, except inside git directories. Of a bare
/// repository without what `git init` puts there itself: that depends on the system and on the
/// version of Git.
fn walk(root: &Path, directory: &Path, out: &mut String, repositories: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        writeln!(out, "unreadable {}", directory.display()).unwrap();
        return;
    };
    let mut entries: Vec<_> = entries.map(Result::unwrap).collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    let is_bare = directory.join("HEAD").exists();
    for entry in entries {
        let path = entry.path();
        if is_bare && entry.file_name() == "branches"
            || path
                .extension()
                .is_some_and(|extension| extension == "sample")
        {
            continue;
        }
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
            let target = target.to_string_lossy().replace('\\', "/");
            writeln!(out, "link {relative} -> {target}").unwrap();
        } else if metadata.is_dir() {
            writeln!(out, "dir  {relative}").unwrap();
            walk(root, &path, out, repositories);
        } else {
            let contents = std::fs::read(&path);
            let contents = contents.map_or_else(
                |error| format!("{:?}", error.kind()),
                |bytes| match std::str::from_utf8(&bytes) {
                    Ok(text) if is_bare && entry.file_name() == "config" => {
                        let kept = sorted_within_sections(text);
                        hex(normalize_root(root, &kept, "\\\\").as_bytes())
                    }
                    // Paths in it are as long as this PC has them.
                    Ok(text) => hex(normalize_root(root, text, "\\\\").as_bytes()),
                    Err(_) => hex(&bytes),
                },
            );
            writeln!(
                out,
                "file {relative} ro={} {contents}",
                metadata.permissions().readonly()
            )
            .unwrap();
        }
    }
}

/// What `git init` finds out about the file system.
const OF_THE_FILE_SYSTEM: [&str; 3] = ["filemode", "symlinks", "ignorecase"];

/// `git lfs install` writes a section's keys in a random order.
fn sorted_within_sections(config: &str) -> String {
    let mut sections: Vec<Vec<&str>> = vec![Vec::new()];
    let is_kept = |line: &&str| {
        let key = line.split('=').next().unwrap_or_default().trim();
        !OF_THE_FILE_SYSTEM.contains(&key)
    };
    for line in config.lines().filter(is_kept) {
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
    let info = immutable(
        root,
        &["log", "-1", "--format=%T%x00%P%x00%an%x00%cn%x00%B", commit],
    );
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
        let author = immutable(root, &["log", "-1", "--format=%an", parent]);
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

/// Keep the recording independent of the status parser under test.
fn head_and_status(mut status: &str) -> (Option<String>, &str) {
    let (mut branch, mut oid) = ("", "");
    while let Some((header, rest)) = status.split_once('\n')
        && header.starts_with("# branch.")
    {
        status = rest;
        match header.rsplit_once(' ') {
            Some(("# branch.head", value)) => branch = value,
            Some(("# branch.oid", value)) => oid = value,
            _ => {}
        }
    }
    // A branch can literally be called "(detached)". HEAD can also point outside refs/heads.
    let attached = !branch.is_empty()
        && !branch.starts_with('(')
        && !branch.starts_with("refs/")
        && matches!(oid.len(), 40 | 64)
        && oid.bytes().all(|byte| byte.is_ascii_hexdigit());
    (
        attached.then(|| format!("refs/heads/{branch} {oid}")),
        status,
    )
}

/// Index, HEAD, refs, config and leftovers of one repository.
fn repository_state(root: &Path, out: &mut String) {
    let (ok, git_dir) = try_run(root, &["rev-parse", "--absolute-git-dir"]);
    if !ok {
        writeln!(out, "not a repository").unwrap();
        return;
    }
    let git_dir = PathBuf::from(git_dir.trim());
    let args = [
        "--no-optional-locks",
        "-c",
        "core.quotePath=true",
        "status",
        "--porcelain=v2",
        "--untracked-files=all",
        "--ignored",
    ];
    let (ok, status) = try_run(
        root,
        &[&args[..], &["--branch", "--no-ahead-behind"]].concat(),
    );
    let status = if ok { status } else { try_run(root, &args).1 };
    let (head, status) = head_and_status(&status);
    let head = head.unwrap_or_else(|| {
        let (_, head) = try_run(root, &["symbolic-ref", "-q", "HEAD"]);
        let (_, oid) = try_run(root, &["rev-parse", "-q", "--verify", "HEAD"]);
        format!("{} {}", head.trim(), oid.trim())
    });
    writeln!(out, "HEAD {head}").unwrap();
    let (_, index) = try_run(
        root,
        &["ls-files", "--stage", "-v", "-z", "--full-name", ":/"],
    );
    writeln!(out, "index:\n{}", index.replace('\0', "\n")).unwrap();
    writeln!(out, "status:\n{status}").unwrap();
    let (_, refs) = try_run(
        root,
        &[
            "for-each-ref",
            "--format=%(refname) %(objectname) %(symref)",
        ],
    );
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
    writeln!(out, "config:\n{}", sorted_within_sections(&config)).unwrap();
    let is_linked = git_dir.join("commondir").exists();
    let mut names: Vec<String> = std::fs::read_dir(&git_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name != "index")
        // Depends on the version of Git, the second one in a linked worktree.
        .filter(|name| name != "branches" && (name != "refs" || !is_linked))
        // A split index's name hashes the file times inside it.
        .map(|name| match name.strip_prefix("sharedindex.") {
            Some(_) => "sharedindex.*".to_owned(),
            None => name,
        })
        .collect();
    names.sort();
    writeln!(out, "git dir: {names:?}").unwrap();
    let mut objects: Vec<String> = match std::fs::read_dir(git_dir.join("objects")) {
        Ok(entries) => entries
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.len() != 2)
            .collect(),
        // A linked worktree has none of its own.
        Err(error) if is_linked && error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => panic!("the objects of {}: {error}", git_dir.display()),
    };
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
    // File contents are written with their backslashes doubled.
    normalize_root(root, &out, "\\\\")
}

/// `text` with `root` spelled `$ROOT` and `/` for the `separator` in the paths below it.
pub fn normalize_root(root: &Path, text: &str, separator: &str) -> String {
    let native = root.to_string_lossy().into_owned();
    let text = text
        .replace(&native.replace('\\', "\\\\"), "$ROOT")
        .replace(&native, "$ROOT")
        .replace(&native.replace('\\', "/"), "$ROOT");
    let mut parts = text.split("$ROOT");
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let end = part.find(['\n', '"', '\'']).unwrap_or(part.len());
        out.push_str("$ROOT");
        out.push_str(&part[..end].replace(separator, "/"));
        out.push_str(&part[end..]);
    }
    number_hashes(&out)
}

/// The folder of a worktree ends in a hash of the repository's place: `-$HASH1` for the first one in
/// `text`, `-$HASH2` for the next other one.
fn number_hashes(text: &str) -> String {
    let mut parts = text.split('-');
    let mut out = parts.next().unwrap_or_default().to_owned();
    let mut known: Vec<&str> = Vec::new();
    for part in parts {
        out.push('-');
        let end = part
            .find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(part.len());
        let (word, rest) = part.split_at(end);
        if word.len() != 16 || !word.bytes().all(|b| b.is_ascii_hexdigit()) {
            out.push_str(part);
            continue;
        }
        let at = known.iter().position(|&hash| hash == word);
        let at = at.unwrap_or_else(|| {
            known.push(word);
            known.len() - 1
        });
        write!(out, "$HASH{}{rest}", at + 1).unwrap();
    }
    out
}

/// An answer as it is on every PC: without the place of `root` and what depends on its length.
pub fn normalized(root: &Path, value: &Value) -> Value {
    match value {
        Value::String(text) => normalize_root(root, text, "\\").into(),
        Value::Array(items) => items.iter().map(|item| normalized(root, item)).collect(),
        Value::Object(map) => map
            .iter()
            .map(|(key, item)| {
                let item = match key.as_str() {
                    "stdoutLength" | "stderrLength" | "outputLength" => item
                        .as_u64()
                        .map_or(Value::Null, |length| (length > 0).into()),
                    _ => normalized(root, item),
                };
                (key.clone(), item)
            })
            .collect(),
        other => other.clone(),
    }
}
