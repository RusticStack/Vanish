//! Runs every checkpoint operation through the TypeScript original and the port on two identical
//! repositories, and compares the answers and the complete resulting tree, index and refs.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failed step fails the test"
)]

mod support;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};
use support::{Oracle, commit_all, git, init, remove, run, snapshot, try_run, write};
use vanish_git::VcsError;
use vanish_git::checkpoint::{
    AuthoredPathsInput, CaptureInput, CheckpointRange, Checkpoints, DiffFormat, DiffInput,
    RestoreInput,
};

/// Keeps something held open while both sides run.
type Held = Box<dyn std::any::Any>;

struct Scenario {
    name: &'static str,
    /// Creates the repository below the case root.
    build: fn(&Path),
    /// The folder captured, below the case root.
    cwd: &'static str,
    excludes: &'static [&'static str],
    /// The turn between the first and second checkpoint.
    turn: fn(&Path),
    /// Changes made before restoring.
    after: fn(&Path),
    /// Held during the captures and restores, such as a lock on a file.
    hold: fn(&Path) -> Held,
}

fn nothing(_: &Path) {}
fn hold_nothing(_: &Path) -> Held {
    Box::new(())
}

const BASE: Scenario = Scenario {
    name: "",
    build: nothing,
    cwd: "repo",
    excludes: &[],
    turn: nothing,
    after: nothing,
    hold: hold_nothing,
};

fn r(root: &Path) -> PathBuf {
    root.join("repo")
}

fn plain(root: &Path) {
    init(
        &r(root),
        &[
            (".gitignore", "*.log\nbuild/\n"),
            ("a.txt", "one\ntwo\nthree\n"),
            ("b.txt", "bee\n"),
            ("dir/c.txt", "sea\n"),
            ("dir/sub/d.txt", "dee\n"),
            ("keep.txt", "keep\n"),
        ],
    );
}

fn edit_plain(root: &Path) {
    let repo = r(root);
    write(&repo, "a.txt", "one\nTWO\nthree\nfour\n");
    remove(&repo, "b.txt");
    write(&repo, "new.txt", "new\n");
    write(&repo, "fresh/deep/e.txt", "e\n");
    write(&repo, "debug.log", "ignored\n");
    write(&repo, "build/out.bin", [0_u8, 1, 2, 3]);
    std::fs::create_dir_all(repo.join("empty/inner")).unwrap();
}

fn scramble(root: &Path) {
    let repo = r(root);
    write(&repo, "a.txt", "scrambled\n");
    write(&repo, "later.txt", "later\n");
    write(&repo, "later/more.txt", "more\n");
    write(&repo, "other.log", "still ignored\n");
    write(&repo, "keep.txt", "changed keep\n");
}

fn staged(root: &Path) {
    let repo = r(root);
    write(&repo, "a.txt", "staged version\n");
    run(&repo, &["add", "a.txt"]);
    write(&repo, "a.txt", "working version\n");
    write(&repo, "added.txt", "added\n");
    run(&repo, &["add", "added.txt"]);
    run(&repo, &["rm", "-q", "b.txt"]);
    write(&repo, "intent.txt", "intent\n");
    run(&repo, &["add", "-N", "intent.txt"]);
    write(&repo, "forced.log", "forced\n");
    run(&repo, &["add", "-f", "forced.log"]);
    write(&repo, "gone-after-add.txt", "x\n");
    run(&repo, &["add", "gone-after-add.txt"]);
    remove(&repo, "gone-after-add.txt");
}

fn renames(root: &Path) {
    let repo = r(root);
    run(&repo, &["mv", "a.txt", "renamed.txt"]);
    std::fs::rename(repo.join("dir/c.txt"), repo.join("dir/c-moved.txt")).unwrap();
    std::fs::rename(repo.join("keep.txt"), repo.join("Keep.txt")).unwrap();
}

fn case_folder(root: &Path) {
    let repo = r(root);
    std::fs::rename(repo.join("dir"), repo.join("tmp-dir")).unwrap();
    std::fs::rename(repo.join("tmp-dir"), repo.join("Dir")).unwrap();
}

fn staged_case_folder(root: &Path) {
    let repo = r(root);
    run(&repo, &["mv", "dir", "tmp-dir"]);
    run(&repo, &["mv", "tmp-dir", "Dir"]);
}

fn new_ignore_rules(root: &Path) {
    let repo = r(root);
    write(&repo, ".gitignore", "*.log\nbuild/\nsecret*\nlater/\n");
    write(&repo, "secret.txt", "s\n");
    write(&repo, "later/hidden.txt", "h\n");
    write(&repo, "nest/.gitignore", "*.tmp\n");
    write(&repo, "nest/x.tmp", "x\n");
    write(&repo, "nest/y.txt", "y\n");
    write(&repo, "nest/deeper/.gitignore", "*\n!.gitignore\n");
    write(&repo, "nest/deeper/z", "z\n");
}

fn with_submodule(root: &Path) {
    let module = root.join("module");
    init(&module, &[("m.txt", "module\n"), ("inner/n.txt", "n\n")]);
    plain(root);
    let repo = r(root);
    run(&repo, &["submodule", "add", "-q", "../module", "vendor"]);
    commit_all(&repo, "add submodule");
}

fn edit_submodule(root: &Path) {
    let repo = r(root);
    write(&repo, "vendor/m.txt", "module changed\n");
    write(&repo, "vendor/untracked.txt", "u\n");
    remove(&repo, "vendor/inner/n.txt");
    write(&repo, "a.txt", "outer\n");
}

fn scramble_submodule(root: &Path) {
    let repo = r(root);
    write(&repo, "vendor/m.txt", "scrambled module\n");
    write(&repo, "vendor/extra/file.txt", "extra\n");
    write(&repo, "a.txt", "scrambled\n");
}

fn advance_submodule(root: &Path) {
    let vendor = r(root).join("vendor");
    write(&vendor, "m.txt", "committed in submodule\n");
    run(&vendor, &["commit", "-q", "-am", "inside"]);
}

fn unpopulated_submodule(root: &Path) {
    with_submodule(root);
    run(&r(root), &["submodule", "deinit", "-q", "-f", "vendor"]);
}

fn nested_repositories(root: &Path) {
    let repo = r(root);
    let committed = repo.join("nested");
    init(&committed, &[("n.txt", "nested\n")]);
    let unborn = repo.join("unborn");
    std::fs::create_dir_all(&unborn).unwrap();
    run(&unborn, &["init", "-q"]);
    write(&unborn, "u.txt", "unborn\n");
    write(&repo, "beside.txt", "beside\n");
}

fn scramble_nested(root: &Path) {
    let repo = r(root);
    write(&repo, "nested/n.txt", "nested changed\n");
    write(&repo, "unborn/u.txt", "unborn changed\n");
    write(&repo, "later-nested/.keep", "");
    run(&repo.join("later-nested"), &["init", "-q"]);
}

fn crlf(root: &Path) {
    let repo = r(root);
    std::fs::create_dir_all(&repo).unwrap();
    run(&repo, &["init", "-q"]);
    run(&repo, &["config", "core.autocrlf", "true"]);
    write(&repo, "crlf.txt", "a\r\nb\r\n");
    write(&repo, "lf.txt", "a\nb\n");
    write(&repo, "mixed.txt", "a\r\nb\n");
    write(&repo, "bin.dat", [13_u8, 10, 0, 13, 10]);
    commit_all(&repo, "initial");
}

fn edit_crlf(root: &Path) {
    let repo = r(root);
    write(&repo, "crlf.txt", "a\r\nchanged\r\n");
    write(&repo, "lf.txt", "a\nchanged\n");
    write(&repo, "mixed.txt", "a\r\nchanged\n");
    write(&repo, "new-lf.txt", "n\n");
    write(&repo, "new-crlf.txt", "n\r\n");
}

fn attributes(root: &Path) {
    let repo = r(root);
    init(
        &repo,
        &[
            (
                ".gitattributes",
                "*.txt text eol=lf\n*.win eol=crlf\n*.raw -text\n",
            ),
            ("t.txt", "t\n"),
            ("w.win", "w\n"),
            ("r.raw", "r\n"),
        ],
    );
}

fn edit_attributes(root: &Path) {
    let repo = r(root);
    write(&repo, "t.txt", "t\r\nmore\r\n");
    write(&repo, "w.win", "w\r\nmore\r\n");
    write(&repo, "r.raw", "r\r\nmore\n");
}

fn change_attributes(root: &Path) {
    let repo = r(root);
    write(&repo, ".gitattributes", "*.txt -text\n");
    write(&repo, "t.txt", "t\r\n");
}

fn odd_names(root: &Path) {
    let repo = r(root);
    let long = format!(
        "{}/{}/{}.txt",
        "d".repeat(90),
        "e".repeat(90),
        "f".repeat(90)
    );
    init(
        &repo,
        &[
            ("sp ace.txt", "s\n"),
            ("ünïcödé/файл.txt", "u\n"),
            ("emoji-😀.txt", "e\n"),
            ("[brackets].txt", "b\n"),
            ("b.txt", "plain b\n"),
            ("#hash", "h\n"),
            ("!bang", "b\n"),
            ("-dash", "d\n"),
            ("{brace}", "c\n"),
            (&long, "long\n"),
        ],
    );
}

fn edit_odd_names(root: &Path) {
    let repo = r(root);
    let long = format!(
        "{}/{}/{}.txt",
        "d".repeat(90),
        "e".repeat(90),
        "f".repeat(90)
    );
    write(&repo, &long, "longer\n");
    write(
        &repo,
        &format!("{}/{}/new.txt", "g".repeat(120), "h".repeat(120)),
        "n\n",
    );
    write(&repo, "ünïcödé/файл.txt", "changed\n");
    write(&repo, "новый файл 漢字.txt", "new\n");
    remove(&repo, "[brackets].txt");
    write(&repo, "-dash", "dd\n");
    write(&repo, "it's \u{a0}odd.txt", "o\n");
}

fn locked_file(root: &Path) -> Held {
    let path = r(root).join("a.txt");
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(path);
        Box::new(file.ok())
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o000));
        Box::new(())
    }
}

fn locked_new_file(root: &Path) -> Held {
    let repo = r(root);
    write(&repo, "locked-new.txt", "locked\n");
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(repo.join("locked-new.txt"));
        Box::new(file.ok())
    }
    #[cfg(unix)]
    {
        Box::new(())
    }
}

fn read_only(root: &Path) {
    let repo = r(root);
    write(&repo, "ro-new.txt", "ro\n");
    for name in ["ro-new.txt", "a.txt"] {
        let path = repo.join(name);
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(path, permissions).unwrap();
    }
}

fn index_flags(root: &Path) {
    plain(root);
    let repo = r(root);
    run(&repo, &["update-index", "--assume-unchanged", "a.txt"]);
    run(&repo, &["update-index", "--skip-worktree", "b.txt"]);
}

fn edit_flagged(root: &Path) {
    let repo = r(root);
    write(&repo, "a.txt", "hidden edit\n");
    write(&repo, "b.txt", "hidden bee\n");
}

fn sparse_cone(root: &Path) {
    let repo = r(root);
    init(
        &repo,
        &[
            ("top.txt", "t\n"),
            ("in/a.txt", "a\n"),
            ("in/b.txt", "b\n"),
            ("out/c.txt", "c\n"),
            ("out/deep/d.txt", "d\n"),
        ],
    );
    run(&repo, &["sparse-checkout", "set", "--cone", "in"]);
}

fn sparse_no_cone(root: &Path) {
    sparse_cone(root);
    run(
        &r(root),
        &["sparse-checkout", "set", "--no-cone", "/in/", "/top.txt"],
    );
}

fn sparse_manual_skip(root: &Path) {
    sparse_cone(root);
    run(&r(root), &["update-index", "--skip-worktree", "in/b.txt"]);
}

fn edit_sparse(root: &Path) {
    let repo = r(root);
    write(&repo, "in/a.txt", "a changed\n");
    write(&repo, "in/b.txt", "b changed\n");
    write(&repo, "in/new.txt", "n\n");
    write(&repo, "out/stray.txt", "stray\n");
}

fn subdirectory(root: &Path) {
    plain(root);
    let repo = r(root);
    write(&repo, "dir/owned/inner.txt", "i\n");
    init(&repo.join("dir/clone"), &[("z.txt", "z\n")]);
    write(&repo, "outside.txt", "o\n");
}

fn edit_subdirectory(root: &Path) {
    let repo = r(root);
    write(&repo, "dir/c.txt", "changed\n");
    write(&repo, "dir/added.txt", "added\n");
    write(&repo, "dir/owned/inner.txt", "changed inner\n");
    write(&repo, "dir/clone/z.txt", "changed z\n");
    write(&repo, "a.txt", "outside change\n");
}

fn scramble_subdirectory(root: &Path) {
    let repo = r(root);
    write(&repo, "dir/c.txt", "scrambled\n");
    write(&repo, "dir/junk.txt", "junk\n");
    write(&repo, "dir/owned/junk.txt", "junk\n");
    write(&repo, "outside-junk.txt", "junk\n");
    write(&repo, "b.txt", "outside scrambled\n");
}

fn remove_subdirectory(root: &Path) {
    remove(&r(root), "dir");
}

fn unborn(root: &Path) {
    let repo = r(root);
    std::fs::create_dir_all(&repo).unwrap();
    run(&repo, &["init", "-q"]);
    write(&repo, "first.txt", "1\n");
    write(&repo, "staged.txt", "s\n");
    run(&repo, &["add", "staged.txt"]);
}

fn edit_unborn(root: &Path) {
    let repo = r(root);
    write(&repo, "first.txt", "2\n");
    write(&repo, "second.txt", "s\n");
}

fn empty_repository(root: &Path) {
    let repo = r(root);
    std::fs::create_dir_all(&repo).unwrap();
    run(&repo, &["init", "-q"]);
}

fn conflict(root: &Path) {
    plain(root);
    let repo = r(root);
    run(&repo, &["checkout", "-q", "-b", "other"]);
    write(&repo, "a.txt", "other\n");
    remove(&repo, "b.txt");
    commit_all(&repo, "other");
    run(&repo, &["checkout", "-q", "main"]);
    write(&repo, "a.txt", "main\n");
    write(&repo, "b.txt", "main bee\n");
    commit_all(&repo, "main");
}

fn merge_other(root: &Path) {
    let (merged, _) = try_run(&r(root), &["merge", "other"]);
    assert!(!merged, "the merge should conflict");
}

fn branches(root: &Path) {
    plain(root);
    let repo = r(root);
    run(&repo, &["checkout", "-q", "-b", "feature"]);
    write(&repo, "feature.txt", "f\n");
    write(&repo, "a.txt", "feature a\n");
    commit_all(&repo, "feature");
    run(&repo, &["checkout", "-q", "main"]);
}

fn switch_branch(root: &Path) {
    let repo = r(root);
    run(&repo, &["checkout", "-q", "feature"]);
    write(&repo, "turn.txt", "t\n");
}

fn commit_during_turn(root: &Path) {
    let repo = r(root);
    write(&repo, "a.txt", "committed by the turn\n");
    commit_all(&repo, "turn commit");
    write(&repo, "b.txt", "uncommitted\n");
}

fn with_remote(root: &Path) {
    let upstream = root.join("upstream");
    init(&upstream, &[("u.txt", "u\n"), ("a.txt", "a\n")]);
    run(root, &["clone", "-q", "upstream", "repo"]);
    write(&upstream, "pulled.txt", "from upstream\n");
    commit_all(&upstream, "upstream work");
}

fn pull_during_turn(root: &Path) {
    let repo = r(root);
    run(&repo, &["pull", "-q"]);
    write(&repo, "mine.txt", "mine\n");
    commit_all(&repo, "my work");
}

fn merge_during_turn(root: &Path) {
    let repo = r(root);
    write(&repo, "local.txt", "local\n");
    commit_all(&repo, "local");
    run(&repo, &["fetch", "-q"]);
    // A message without the upstream's path, which differs between the two sides.
    run(
        &repo,
        &["merge", "-q", "-m", "merge upstream", "origin/main"],
    );
    write(&repo, "after.txt", "after\n");
}

fn file_becomes_directory(root: &Path) {
    let repo = r(root);
    remove(&repo, "a.txt");
    write(&repo, "a.txt/inside", "i\n");
    remove(&repo, "dir");
    write(&repo, "dir", "now a file\n");
}

fn ignored_workspace(root: &Path) {
    plain(root);
    let repo = r(root);
    write(&repo, "build/tracked.txt", "t\n");
    run(&repo, &["add", "-f", "build/tracked.txt"]);
    run(&repo, &["commit", "-q", "-m", "tracked in ignored"]);
    write(&repo, "build/untracked.txt", "u\n");
}

fn edit_ignored_workspace(root: &Path) {
    let repo = r(root);
    write(&repo, "build/tracked.txt", "changed\n");
    write(&repo, "build/another.txt", "a\n");
    write(&repo, "a.txt", "outside\n");
}

fn wholly_ignored_workspace(root: &Path) {
    plain(root);
    write(&r(root), "build/untracked.txt", "u\n");
}

fn linked_worktree(root: &Path) {
    plain(root);
    run(
        &r(root),
        &["worktree", "add", "-q", "-b", "wt", "../linked"],
    );
}

fn edit_linked(root: &Path) {
    let linked = root.join("linked");
    write(&linked, "a.txt", "linked change\n");
    write(&linked, "linked-new.txt", "n\n");
}

/// Folder junctions need no privilege on Windows, and can point outside the repository.
#[cfg(windows)]
fn junction(target: &Path, at: &Path) {
    let made = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(at)
        .arg(target)
        .output()
        .unwrap();
    assert!(made.status.success());
}

#[cfg(windows)]
fn junctions(root: &Path) {
    write(root, "outside/victim.txt", "must survive\n");
    junction(&root.join("outside"), &r(root).join("jump"));
    junction(&r(root).join("dir"), &r(root).join("alias"));
}

#[cfg(windows)]
fn scramble_junctions(root: &Path) {
    write(root, "outside/later.txt", "later\n");
    write(root, "second/victim.txt", "must also survive\n");
    junction(&root.join("second"), &r(root).join("jump-later"));
    remove(&r(root), "keep.txt");
    junction(&root.join("second"), &r(root).join("keep.txt"));
}

/// A lock file left by another git command, removed again when dropped.
struct Lock(PathBuf);

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn lock(root: &Path, name: &str) -> Held {
    let path = r(root).join(".git").join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "").unwrap();
    Box::new(Lock(path))
}

fn locked_index(root: &Path) -> Held {
    lock(root, "index.lock")
}

fn locked_ref(root: &Path) -> Held {
    lock(
        root,
        "refs/vanish/orchestration-v2/checkpoints/thread/turn/2.lock",
    )
}

fn symlinks_allowed() -> bool {
    let directory = std::env::temp_dir().join(format!("vanish-link-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&directory);
    let link = directory.join("probe");
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file("target", &link).is_ok();
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink("target", &link).is_ok();
    let _ = std::fs::remove_dir_all(&directory);
    made
}

fn link(target: &str, at: &Path, directory: bool) {
    #[cfg(windows)]
    if directory {
        std::os::windows::fs::symlink_dir(target, at).unwrap();
    } else {
        std::os::windows::fs::symlink_file(target, at).unwrap();
    }
    #[cfg(unix)]
    {
        let _ = directory;
        std::os::unix::fs::symlink(target, at).unwrap();
    }
}

fn links(root: &Path) {
    plain(root);
    let repo = r(root);
    run(&repo, &["config", "core.symlinks", "true"]);
    link("a.txt", &repo.join("to-a"), false);
    link("dir", &repo.join("to-dir"), true);
    commit_all(&repo, "links");
}

fn edit_links(root: &Path) {
    let repo = r(root);
    remove(&repo, "to-a");
    link("b.txt", &repo.join("to-a"), false);
    link("missing", &repo.join("dangling"), false);
    write(root, "outside/victim.txt", "must survive\n");
    link("../outside", &repo.join("escape"), true);
}

fn exotic_index(root: &Path) {
    plain(root);
    let repo = r(root);
    run(&repo, &["config", "index.version", "4"]);
    run(&repo, &["config", "core.splitIndex", "true"]);
    run(&repo, &["config", "core.untrackedCache", "true"]);
    run(&repo, &["update-index", "--split-index"]);
}

fn hooks_and_filters(root: &Path) {
    plain(root);
    let repo = r(root);
    run(&repo, &["config", "filter.up.clean", "tr a-z A-Z"]);
    run(&repo, &["config", "filter.up.smudge", "tr A-Z a-z"]);
    write(&repo, ".gitattributes", "*.up filter=up\n");
    write(&repo, "x.up", "shout\n");
    commit_all(&repo, "filtered");
}

fn edit_filtered(root: &Path) {
    write(&r(root), "x.up", "louder\n");
    write(&r(root), "y.up", "new shout\n");
}

fn diff_config(root: &Path) {
    plain(root);
    let repo = r(root);
    for (key, value) in [
        ("diff.noprefix", "true"),
        ("diff.mnemonicPrefix", "true"),
        ("diff.renames", "copies"),
        ("diff.algorithm", "histogram"),
        ("diff.context", "7"),
        ("color.ui", "always"),
        ("core.quotePath", "false"),
        ("diff.external", "false"),
        ("log.showSignature", "true"),
        ("status.showUntrackedFiles", "no"),
    ] {
        run(&repo, &["config", key, value]);
    }
}

fn edit_media(root: &Path) {
    let repo = r(root);
    write(&repo, "doc.pdf", "%PDF-1.4\ntext\n");
    write(&repo, "picture.png", "not really\n");
    write(&repo, "vector.svg", "<svg/>\n");
    write(&repo, "a.txt", "one\n    two\nthree\n");
    std::fs::rename(repo.join("dir/c.txt"), repo.join("dir/moved.txt")).unwrap();
}

fn failing_filter(root: &Path) {
    plain(root);
    let repo = r(root);
    run(&repo, &["config", "filter.bad.clean", "exit 1"]);
    run(&repo, &["config", "filter.bad.required", "true"]);
}

fn edit_rejected(root: &Path) {
    let repo = r(root);
    write(&repo, ".gitattributes", "*.bad filter=bad\n");
    write(&repo, "x.bad", "rejected\n");
    write(&repo, "a.txt", "changed\n");
}

fn lfs(root: &Path) {
    plain(root);
    let repo = r(root);
    run(&repo, &["lfs", "install", "--local", "--skip-repo"]);
    write(
        &repo,
        ".gitattributes",
        "*.big filter=lfs diff=lfs merge=lfs -text\n",
    );
    write(&repo, "first.big", "first large file\n");
    commit_all(&repo, "lfs");
}

fn edit_lfs(root: &Path) {
    let repo = r(root);
    write(&repo, "first.big", "changed large file\n");
    write(&repo, "second.big", "second large file\n");
}

fn lfs_available() -> bool {
    try_run(&std::env::temp_dir(), &["lfs", "version"]).0
}

/// Stat data is trusted for files older than the index; make sure one file changed within it.
fn racy(root: &Path) {
    let repo = r(root);
    write(&repo, "a.txt", "onf\ntwo\nthree\n");
}

fn scenarios() -> Vec<Scenario> {
    let mut list = vec![
        Scenario {
            name: "edits",
            build: plain,
            turn: edit_plain,
            after: scramble,
            ..BASE
        },
        Scenario {
            name: "staged",
            build: plain,
            turn: staged,
            after: scramble,
            ..BASE
        },
        Scenario {
            name: "staged before turn",
            build: |root| {
                plain(root);
                staged(root);
            },
            turn: edit_plain,
            after: scramble,
            ..BASE
        },
        Scenario {
            name: "renames",
            build: plain,
            turn: renames,
            after: scramble,
            ..BASE
        },
        Scenario {
            name: "case folder",
            build: plain,
            turn: case_folder,
            after: scramble,
            ..BASE
        },
        Scenario {
            name: "staged case folder",
            build: plain,
            turn: staged_case_folder,
            after: scramble,
            ..BASE
        },
        Scenario {
            name: "new ignore rules",
            build: plain,
            turn: new_ignore_rules,
            after: scramble,
            ..BASE
        },
        Scenario {
            name: "ignore rules after restore target",
            build: plain,
            turn: edit_plain,
            after: new_ignore_rules,
            ..BASE
        },
        Scenario {
            name: "submodule",
            build: with_submodule,
            turn: edit_submodule,
            after: scramble_submodule,
            ..BASE
        },
        Scenario {
            name: "submodule commit",
            build: with_submodule,
            turn: advance_submodule,
            after: scramble_submodule,
            ..BASE
        },
        Scenario {
            name: "unpopulated submodule",
            build: unpopulated_submodule,
            turn: edit_plain,
            after: scramble,
            ..BASE
        },
        Scenario {
            name: "nested repositories",
            build: |root| {
                plain(root);
                nested_repositories(root);
            },
            turn: edit_plain,
            after: scramble_nested,
            ..BASE
        },
        Scenario {
            name: "nested repositories appear",
            build: plain,
            turn: nested_repositories,
            after: scramble_nested,
            ..BASE
        },
        Scenario {
            name: "autocrlf",
            build: crlf,
            turn: edit_crlf,
            after: |root| write(&r(root), "lf.txt", "x\r\n"),
            ..BASE
        },
        Scenario {
            name: "attributes",
            build: attributes,
            turn: edit_attributes,
            after: change_attributes,
            ..BASE
        },
        Scenario {
            name: "attributes change in turn",
            build: attributes,
            turn: change_attributes,
            after: edit_attributes,
            ..BASE
        },
        Scenario {
            name: "odd names",
            build: odd_names,
            turn: edit_odd_names,
            after: |root| {
                remove(&r(root), "ünïcödé");
                write(&r(root), "b.txt", "x\n");
            },
            ..BASE
        },
        Scenario {
            name: "locked tracked file",
            build: plain,
            turn: edit_plain,
            after: scramble,
            hold: locked_file,
            ..BASE
        },
        Scenario {
            name: "locked new file",
            build: plain,
            turn: edit_plain,
            after: scramble,
            hold: locked_new_file,
            ..BASE
        },
        Scenario {
            name: "index locked",
            build: plain,
            turn: staged,
            after: scramble,
            hold: locked_index,
            ..BASE
        },
        Scenario {
            name: "ref locked",
            build: plain,
            turn: edit_plain,
            after: scramble,
            hold: locked_ref,
            ..BASE
        },
        Scenario {
            name: "read only",
            build: plain,
            turn: read_only,
            after: nothing,
            ..BASE
        },
        Scenario {
            name: "index flags",
            build: index_flags,
            turn: edit_flagged,
            after: scramble,
            ..BASE
        },
        Scenario {
            name: "sparse cone",
            build: sparse_cone,
            turn: edit_sparse,
            after: scramble,
            ..BASE
        },
        Scenario {
            name: "sparse no cone",
            build: sparse_no_cone,
            turn: edit_sparse,
            after: scramble,
            ..BASE
        },
        Scenario {
            name: "sparse manual skip",
            build: sparse_manual_skip,
            turn: edit_sparse,
            after: scramble,
            ..BASE
        },
        Scenario {
            name: "subdirectory",
            build: subdirectory,
            cwd: "repo/dir",
            excludes: &["owned", "clone"],
            turn: edit_subdirectory,
            after: scramble_subdirectory,
            ..BASE
        },
        Scenario {
            name: "subdirectory removed",
            build: subdirectory,
            cwd: "repo/dir",
            excludes: &["owned", "clone"],
            turn: edit_subdirectory,
            after: remove_subdirectory,
            ..BASE
        },
        Scenario {
            name: "root with exclusions",
            build: subdirectory,
            excludes: &["dir/owned", "dir/clone"],
            turn: edit_subdirectory,
            after: scramble_subdirectory,
            ..BASE
        },
        Scenario {
            name: "unborn head",
            build: unborn,
            turn: edit_unborn,
            after: scramble,
            ..BASE
        },
        Scenario {
            name: "empty repository",
            build: empty_repository,
            turn: edit_unborn,
            after: scramble,
            ..BASE
        },
        Scenario {
            name: "conflict",
            build: conflict,
            turn: merge_other,
            after: |root| write(&r(root), "a.txt", "resolved\n"),
            ..BASE
        },
        Scenario {
            name: "restore over conflict",
            build: conflict,
            turn: edit_plain,
            after: merge_other,
            ..BASE
        },
        Scenario {
            name: "branch switch",
            build: branches,
            turn: switch_branch,
            after: scramble,
            ..BASE
        },
        Scenario {
            name: "commit during turn",
            build: plain,
            turn: commit_during_turn,
            after: scramble,
            ..BASE
        },
        Scenario {
            name: "pull during turn",
            build: with_remote,
            turn: pull_during_turn,
            after: scramble,
            ..BASE
        },
        Scenario {
            name: "merge during turn",
            build: with_remote,
            turn: merge_during_turn,
            after: scramble,
            ..BASE
        },
        Scenario {
            name: "file becomes directory",
            build: plain,
            turn: file_becomes_directory,
            after: scramble_nothing,
            ..BASE
        },
        Scenario {
            name: "directory becomes file after",
            build: plain,
            turn: edit_plain,
            after: file_becomes_directory,
            ..BASE
        },
        Scenario {
            name: "ignored workspace",
            build: ignored_workspace,
            cwd: "repo/build",
            turn: edit_ignored_workspace,
            after: |root| {
                write(&r(root), "build/tracked.txt", "x\n");
                write(&r(root), "build/junk.txt", "j\n");
            },
            ..BASE
        },
        Scenario {
            name: "wholly ignored workspace",
            build: wholly_ignored_workspace,
            cwd: "repo/build",
            ..BASE
        },
        Scenario {
            name: "linked worktree",
            build: linked_worktree,
            cwd: "linked",
            turn: edit_linked,
            after: |root| write(&root.join("linked"), "b.txt", "x\n"),
            ..BASE
        },
        Scenario {
            name: "exotic index",
            build: exotic_index,
            turn: edit_plain,
            after: scramble,
            ..BASE
        },
        Scenario {
            name: "filters",
            build: hooks_and_filters,
            turn: edit_filtered,
            after: scramble,
            ..BASE
        },
        Scenario {
            name: "same size same second",
            build: plain,
            turn: racy,
            after: scramble,
            ..BASE
        },
    ];
    list.push(Scenario {
        name: "diff config",
        build: diff_config,
        turn: edit_media,
        after: scramble,
        ..BASE
    });
    list.push(Scenario {
        name: "failing filter",
        build: failing_filter,
        turn: edit_rejected,
        after: scramble,
        ..BASE
    });
    if lfs_available() {
        list.push(Scenario {
            name: "lfs",
            build: lfs,
            turn: edit_lfs,
            after: scramble,
            ..BASE
        });
    } else {
        println!("lfs: git-lfs is not installed, skipped");
    }
    #[cfg(windows)]
    list.push(Scenario {
        name: "junctions",
        build: plain,
        turn: junctions,
        after: scramble_junctions,
        ..BASE
    });
    if symlinks_allowed() {
        list.push(Scenario {
            name: "symlinks",
            build: links,
            turn: edit_links,
            after: scramble,
            ..BASE
        });
    } else {
        println!("symlinks: not allowed here, skipped");
    }
    list
}

fn scramble_nothing(root: &Path) {
    write(&r(root), "after.txt", "after\n");
}

/// An answer in a form both sides can produce.
fn answer<T>(result: Result<T, VcsError>, encode: impl FnOnce(T) -> Value) -> Value {
    match result {
        Ok(value) => json!({ "ok": encode(value) }),
        Err(error) => json!({ "error": { "tag": error.tag(), "detail": error.detail() } }),
    }
}

/// A range without the commit ids and times, which differ between runs.
fn range_shape(mut reply: Value) -> Value {
    if let Some(range) = reply.get_mut("ok").and_then(Value::as_object_mut) {
        range.remove("from");
        range.remove("to");
        range.remove("fromCapturedAt");
    }
    reply
}

struct Side {
    root: PathBuf,
    cwd: PathBuf,
}

struct Comparison<'a> {
    name: &'static str,
    oracle: &'a mut Oracle,
    checkpoints: Checkpoints,
    ts: Side,
    port: Side,
    failures: Vec<String>,
    steps: usize,
}

fn checkpoint(turn: usize) -> String {
    format!("refs/vanish/orchestration-v2/checkpoints/thread/turn/{turn}")
}

fn first_difference(left: &str, right: &str) -> String {
    let left: Vec<&str> = left.lines().collect();
    let right: Vec<&str> = right.lines().collect();
    let at = left
        .iter()
        .zip(&right)
        .position(|(a, b)| a != b)
        .unwrap_or(left.len().min(right.len()));
    let window = |lines: &[&str]| {
        lines
            .iter()
            .skip(at.saturating_sub(2))
            .take(8)
            .map(|line| format!("      {line}"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    format!(
        "    typescript:\n{}\n    rust:\n{}",
        window(&left),
        window(&right)
    )
}

impl Comparison<'_> {
    fn expect_same(&mut self, step: &str, ts: Value, port: Value) {
        self.steps += 1;
        let ts = support::normalize_root(&self.ts.root, &ts.to_string());
        let port = support::normalize_root(&self.port.root, &port.to_string());
        if ts != port {
            self.failures.push(format!(
                "{}: {step}: answers differ\n    typescript: {ts}\n    rust:       {port}",
                self.name
            ));
        }
        let ts = snapshot(&self.ts.root);
        let port = snapshot(&self.port.root);
        if ts != port {
            self.failures.push(format!(
                "{}: {step}: state differs\n{}",
                self.name,
                first_difference(&ts, &port)
            ));
        }
    }

    fn input(&self, extra: Value) -> Value {
        let mut input = json!({ "cwd": self.ts.cwd });
        for (key, value) in extra.as_object().unwrap() {
            input[key] = value.clone();
        }
        input
    }

    async fn capture(
        &mut self,
        step: &str,
        turn: usize,
        previous: Option<usize>,
        excludes: &[String],
    ) {
        let mut extra = json!({ "checkpointRef": checkpoint(turn), "excludePaths": excludes });
        if let Some(previous) = previous {
            extra["previousCheckpointRef"] = checkpoint(previous).into();
        }
        let ts = self.oracle.call("captureCheckpoint", self.input(extra));
        let port = self
            .checkpoints
            .capture(
                CaptureInput {
                    cwd: self.port.cwd.clone(),
                    checkpoint_ref: checkpoint(turn),
                    previous_checkpoint_ref: previous.map(checkpoint),
                    exclude_paths: excludes.to_vec(),
                },
                None,
            )
            .await;
        let port = answer(port, |range: Option<CheckpointRange>| json!(range));
        self.expect_same(step, range_shape(ts), range_shape(port));
    }

    async fn compare_turns(&mut self, from: usize, to: usize, excludes: &[String]) {
        for (format, ts_format, whitespace) in [
            (DiffFormat::Patch, "patch", false),
            (DiffFormat::Numstat, "numstat", false),
            (DiffFormat::Patch, "patch", true),
        ] {
            let ts = self.oracle.call(
                "diffCheckpoints",
                self.input(json!({
                    "fromCheckpointRef": checkpoint(from),
                    "toCheckpointRef": checkpoint(to),
                    "ignoreWhitespace": whitespace,
                    "format": ts_format,
                    "excludePaths": excludes,
                })),
            );
            let port = self
                .checkpoints
                .diff(&DiffInput {
                    cwd: self.port.cwd.clone(),
                    from_checkpoint_ref: checkpoint(from),
                    to_checkpoint_ref: checkpoint(to),
                    ignore_whitespace: whitespace,
                    format,
                    exclude_paths: excludes.to_vec(),
                    ..DiffInput::default()
                })
                .await;
            self.expect_same(
                &format!("diff {from}..{to} {ts_format}"),
                ts,
                answer(port, Value::String),
            );
        }
        // Cut-off output, and a diff limited to some paths.
        for (format, ts_format, limit, files) in [
            (DiffFormat::Patch, "patch", Some(120), None),
            (DiffFormat::Numstat, "numstat", Some(12), None),
            (
                DiffFormat::Patch,
                "patch",
                None,
                Some(vec!["a.txt", "dir/c.txt", "nowhere"]),
            ),
            (DiffFormat::Numstat, "numstat", None, Some(Vec::new())),
        ] {
            let mut extra = json!({
                "fromCheckpointRef": checkpoint(from),
                "toCheckpointRef": checkpoint(to),
                "ignoreWhitespace": false,
                "format": ts_format,
                "excludePaths": excludes,
                "fallbackFromToHead": true,
            });
            if let Some(limit) = limit {
                extra["maxOutputBytes"] = limit.into();
            }
            if let Some(files) = &files {
                extra["filePaths"] = json!(files);
            }
            let ts = self.oracle.call("diffCheckpoints", self.input(extra));
            let port = self
                .checkpoints
                .diff(&DiffInput {
                    cwd: self.port.cwd.clone(),
                    from_checkpoint_ref: checkpoint(from),
                    to_checkpoint_ref: checkpoint(to),
                    fallback_from_to_head: true,
                    format,
                    max_output_bytes: limit,
                    file_paths: files.map(|files| files.into_iter().map(str::to_owned).collect()),
                    exclude_paths: excludes.to_vec(),
                    ..DiffInput::default()
                })
                .await;
            self.expect_same(
                &format!("diff {from}..{to} {ts_format} limited"),
                ts,
                answer(port, Value::String),
            );
        }
        let ts = self.oracle.call(
            "listAuthoredPaths",
            self.input(json!({
                "fromCheckpointRef": checkpoint(from),
                "toCheckpointRef": checkpoint(to),
            })),
        );
        let port = self
            .checkpoints
            .authored_paths(&AuthoredPathsInput {
                cwd: self.port.cwd.clone(),
                from_checkpoint_ref: checkpoint(from),
                to_checkpoint_ref: checkpoint(to),
                range: None,
            })
            .await;
        let port = answer(port, |paths: Option<HashSet<String>>| {
            paths.map_or(Value::Null, |paths| {
                let mut paths: Vec<String> = paths.into_iter().collect();
                paths.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
                json!(paths)
            })
        });
        self.expect_same(&format!("authored paths {from}..{to}"), ts, port);
    }

    async fn restore(&mut self, step: &str, turn: usize, fallback: bool, excludes: &[String]) {
        let ts = self.oracle.call(
            "restoreCheckpoint",
            self.input(json!({
                "checkpointRef": checkpoint(turn),
                "fallbackToHead": fallback,
                "excludePaths": excludes,
            })),
        );
        let port = self
            .checkpoints
            .restore(RestoreInput {
                cwd: self.port.cwd.clone(),
                checkpoint_ref: checkpoint(turn),
                fallback_to_head: fallback,
                exclude_paths: excludes.to_vec(),
            })
            .await;
        self.expect_same(step, ts, answer(port, Value::Bool));
    }

    async fn clean_head_and_copies(&mut self, excludes: &[String]) {
        let ts = self.oracle.call("resolveCleanHead", self.input(json!({})));
        let port = self.checkpoints.resolve_clean_head(&self.port.cwd).await;
        self.expect_same("resolve clean head", ts, answer(port, |head| json!(head)));

        let ts = self.oracle.call(
            "copyCheckpointRefIfUnchanged",
            self.input(json!({
                "fromCheckpointRef": checkpoint(3),
                "toCheckpointRef": checkpoint(4),
                "excludePaths": excludes,
            })),
        );
        let port = self
            .checkpoints
            .copy_ref_if_unchanged(&self.port.cwd, &checkpoint(3), &checkpoint(4), excludes)
            .await;
        self.expect_same("copy if unchanged", ts, answer(port, Value::Bool));

        let ts = self.oracle.call(
            "copyCheckpointRef",
            self.input(json!({
                "fromCheckpointRef": checkpoint(1),
                "toCheckpointRef": checkpoint(5),
            })),
        );
        let port = self
            .checkpoints
            .copy_ref(&self.port.cwd, &checkpoint(1), &checkpoint(5))
            .await;
        self.expect_same("copy ref", ts, answer(port, Value::Bool));
    }

    /// Writes the blobs a first capture will need, without publishing anything.
    async fn prepare(&mut self) {
        let ts = self.oracle.call("prepareCheckpoint", self.input(json!({})));
        self.checkpoints.prepare(&self.port.cwd).await;
        self.expect_same("prepare", ts, json!({ "ok": null }));
    }

    async fn capture_head(&mut self) {
        let head = self.checkpoints.resolve_clean_head(&self.port.cwd).await;
        let Ok(Some(head)) = head else {
            return;
        };
        let ts = self.oracle.call(
            "captureHeadCheckpoint",
            self.input(json!({ "checkpointRef": checkpoint(6), "head": head })),
        );
        let port = self
            .checkpoints
            .capture_head(&self.port.cwd, &checkpoint(6), &head, None)
            .await;
        self.expect_same("capture head", ts, answer(port, |()| Value::Null));
    }

    /// A ref naming an object that is not there, as after an interrupted write.
    async fn broken_ref(&mut self) {
        for side in [&self.ts, &self.port] {
            let folder = side
                .root
                .join("repo/.git/refs/vanish/orchestration-v2/checkpoints/thread/turn");
            if folder.is_dir() {
                std::fs::write(folder.join("8"), format!("{}\n", "1".repeat(40))).unwrap();
            }
        }
        self.restore("restore broken ref", 8, false, &[]).await;
    }

    async fn delete(&mut self) {
        let refs: Vec<String> = (1..=7).map(checkpoint).collect();
        let ts = self.oracle.call(
            "deleteCheckpointRefs",
            self.input(json!({ "checkpointRefs": refs })),
        );
        let port = self.checkpoints.delete_refs(&self.port.cwd, &refs).await;
        self.expect_same("delete refs", ts, answer(port, |()| Value::Null));
    }
}

async fn compare(
    scenario: &Scenario,
    base: &Path,
    index: usize,
    oracle: &mut Oracle,
) -> (usize, Vec<String>) {
    // Same length, so paths hash and wrap alike.
    let side = |letter: &str| {
        let root = base.join(format!("{index:02}{letter}"));
        std::fs::create_dir_all(&root).unwrap();
        (scenario.build)(&root);
        Side {
            cwd: root.join(scenario.cwd),
            root,
        }
    };
    let ts = side("t");
    let port = side("r");
    // The TypeScript side reads its cwd from the request.
    let ts_root = ts.root.clone();
    let port_root = port.root.clone();
    let mut comparison = Comparison {
        name: scenario.name,
        oracle,
        checkpoints: Checkpoints::new(git()),
        ts,
        port,
        failures: Vec::new(),
        steps: 0,
    };
    let excludes: Vec<String> = scenario.excludes.iter().map(|&s| s.to_owned()).collect();
    comparison.expect_same("setup", Value::Null, Value::Null);
    if !comparison.failures.is_empty() {
        return (comparison.steps, comparison.failures);
    }
    let both = |change: fn(&Path)| {
        change(&ts_root);
        change(&port_root);
    };
    comparison.prepare().await;
    {
        let _held = ((scenario.hold)(&ts_root), (scenario.hold)(&port_root));
        comparison
            .capture("first capture", 1, None, &excludes)
            .await;
    }
    both(scenario.turn);
    {
        let _held = ((scenario.hold)(&ts_root), (scenario.hold)(&port_root));
        comparison
            .capture("second capture", 2, Some(1), &excludes)
            .await;
    }
    comparison.compare_turns(1, 2, &excludes).await;
    comparison
        .capture("unchanged capture", 3, Some(2), &excludes)
        .await;
    comparison.clean_head_and_copies(&excludes).await;
    both(scenario.after);
    {
        let _held = ((scenario.hold)(&ts_root), (scenario.hold)(&port_root));
        comparison
            .restore("restore first", 1, false, &excludes)
            .await;
    }
    comparison
        .capture("capture after restore", 7, Some(3), &excludes)
        .await;
    both(scenario.after);
    {
        let _held = ((scenario.hold)(&ts_root), (scenario.hold)(&port_root));
        comparison
            .restore("restore second", 2, false, &excludes)
            .await;
    }
    comparison
        .restore("restore missing", 99, false, &excludes)
        .await;
    comparison.capture_head().await;
    both(scenario.after);
    comparison
        .restore("restore missing to head", 99, true, &excludes)
        .await;
    comparison.broken_ref().await;
    comparison.delete().await;
    (comparison.steps, comparison.failures)
}

#[test]
fn checkpoints_match_typescript() {
    if Oracle::start().is_none() {
        println!("TypeScript reference not available; differential test skipped");
        return;
    }
    let base = tempfile::Builder::new().prefix("vgd").tempdir().unwrap();
    let base_path = dunce::canonicalize(base.path()).unwrap();
    let only = std::env::var("VANISH_SCENARIO").ok();
    let all: Vec<(usize, Scenario)> = scenarios()
        .into_iter()
        .enumerate()
        .filter(|(_, scenario)| {
            only.as_ref()
                .is_none_or(|only| only.split(',').any(|part| scenario.name.contains(part)))
        })
        .collect();
    let next = AtomicUsize::new(0);
    let steps = AtomicUsize::new(0);
    let failures = Mutex::new(Vec::new());
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get().min(6));
    std::thread::scope(|scope| {
        for _ in 0..workers.min(all.len()) {
            scope.spawn(|| {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                    .unwrap();
                let mut oracle = Oracle::start().unwrap();
                while let Some((index, scenario)) = all.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let started = std::time::Instant::now();
                    let (ran, failed) =
                        runtime.block_on(compare(scenario, &base_path, *index, &mut oracle));
                    println!(
                        "{:<36} {ran} steps, {} differences, {:?}",
                        scenario.name,
                        failed.len(),
                        started.elapsed()
                    );
                    steps.fetch_add(ran, Ordering::Relaxed);
                    failures.lock().unwrap().extend(failed);
                }
            });
        }
    });
    let failures = failures.into_inner().unwrap();
    println!(
        "{} scenarios, {} compared steps",
        all.len(),
        steps.load(Ordering::Relaxed)
    );
    assert!(
        failures.is_empty(),
        "{} differences:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
