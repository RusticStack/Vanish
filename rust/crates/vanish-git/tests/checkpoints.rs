//! Every checkpoint operation on repositories of many kinds, as recorded: the answers and the
//! complete resulting tree, index and refs.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failed step fails the test"
)]

mod support;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};
use support::{
    Recording, commit_all, git, init, normalized, remove, run, snapshot, try_run, write,
};
use vanish_git::VcsError;
use vanish_git::checkpoint::{
    AuthoredPathsInput, CaptureInput, CheckpointRange, Checkpoints, DiffFormat, DiffInput,
    RestoreInput,
};

/// Keeps something held open during an operation.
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

/// The lock keeps Git from reading `a.txt`, which it must do while the file is as new as the index.
fn plain_an_hour_old(root: &Path) {
    plain(root);
    let repo = r(root);
    let file = std::fs::File::options()
        .write(true)
        .open(repo.join("a.txt"))
        .unwrap();
    file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600))
        .unwrap();
    drop(file);
    run(&repo, &["update-index", "--refresh"]);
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

/// An open file is never locked on Linux: one without any rights cannot be read either.
#[cfg(unix)]
fn unreadable(path: PathBuf) -> Held {
    use std::os::unix::fs::PermissionsExt;

    struct Unreadable(PathBuf);
    fn set(path: &Path, mode: u32) {
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
    }
    impl Drop for Unreadable {
        fn drop(&mut self) {
            set(&self.0, 0o644);
        }
    }
    set(&path, 0o000);
    Box::new(Unreadable(path))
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
    unreadable(path)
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
    unreadable(repo.join("locked-new.txt"))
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
    // A message without the upstream's path, which differs from run to run.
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
    let available = try_run(&std::env::temp_dir(), &["lfs", "version"]).0;
    assert!(
        available || std::env::var_os("CI").is_none(),
        "CI needs git-lfs"
    );
    available
}

fn local_lfs(root: &Path) -> PathBuf {
    plain(root);
    let repo = r(root);
    run(&repo, &["lfs", "install", "--local", "--skip-repo"]);
    run(&repo, &["config", "lfs.storage", "checkpoint cache"]);
    // Never call a smudge filter with the fixture's third-party URL, even on a regression.
    run(&repo, &["config", "--unset", "filter.lfs.process"]);
    run(
        &repo,
        &[
            "config",
            "filter.lfs.smudge",
            "test \"$(git config --get lfs.url)\" = file:///dev/null && test \"$(git config --get lfs.standalonetransferagent)\" = lfs-standalone-file && git-lfs smudge -- %f",
        ],
    );
    write(&repo, ".gitattributes", "*.big filter=lfs -text\n");
    write(
        &repo,
        ".lfsconfig",
        "[lfs]\nurl = https://never.invalid/files\n",
    );
    write(&repo, "in/model one.big", "large bytes from HEAD\n");
    write(&repo, "out/other.big", "bytes outside the scope\n");
    commit_all(&repo, "store large files");
    repo
}

fn remove_cached_object(repo: &Path, path: &str) {
    let pointer = run(repo, &["show", &format!("HEAD:{path}")]);
    let oid = pointer
        .lines()
        .find_map(|line| line.strip_prefix("oid sha256:"))
        .unwrap();
    let object = repo
        .join(".git/checkpoint cache/objects")
        .join(&oid[..2])
        .join(&oid[2..4])
        .join(oid);
    std::fs::remove_file(object).unwrap();
}

#[tokio::test]
async fn restores_cached_checkpoint_bytes_without_consulting_the_new_lfs_address() {
    if !lfs_available() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let repo = local_lfs(root.path());
    let checkpoints = Checkpoints::new(git());
    write(
        &repo,
        "in/model one.big",
        "the checkpoint bytes, not HEAD\n",
    );
    let range = checkpoints
        .capture(
            CaptureInput {
                cwd: repo.clone(),
                checkpoint_ref: checkpoint(1),
                ..CaptureInput::default()
            },
            None,
        )
        .await
        .unwrap();
    assert!(range.is_none(), "no earlier checkpoint to compare against");
    write(&repo, "out/other.big", "staged outside\n");
    run(&repo, &["add", "out/other.big"]);
    let staged = run(&repo, &["show", ":out/other.big"]);
    remove_cached_object(&repo, "out/other.big");
    write(&repo, "out/other.big", "edited outside\n");
    write(&repo, "in/model one.big", "later changes\n");
    write(
        &repo,
        ".lfsconfig",
        "[lfs]\nurl = https://old.invalid/files\n",
    );
    let restored = checkpoints
        .restore(RestoreInput {
            cwd: repo.clone(),
            checkpoint_ref: checkpoint(1),
            exclude_paths: vec!["out".to_owned()],
            ..RestoreInput::default()
        })
        .await
        .unwrap();
    assert!(restored);
    assert_eq!(
        std::fs::read_to_string(repo.join("in/model one.big")).unwrap(),
        "the checkpoint bytes, not HEAD\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("out/other.big")).unwrap(),
        "edited outside\n"
    );
    assert_eq!(run(&repo, &["show", ":out/other.big"]), staged);
    assert!(
        std::fs::read_to_string(repo.join(".lfsconfig"))
            .unwrap()
            .contains("never.invalid")
    );
    assert!(!try_run(&repo, &["config", "--get", "lfs.url"]).0);
}

#[tokio::test]
async fn a_prepared_rewind_uses_the_checked_commits_even_if_the_refs_move() {
    let root = tempfile::tempdir().unwrap();
    with_submodule(root.path());
    let repo = r(root.path());
    let child = repo.join("vendor");
    let checkpoints = Checkpoints::new(git());
    edit_submodule(root.path());
    checkpoints
        .capture(
            CaptureInput {
                cwd: repo.clone(),
                checkpoint_ref: checkpoint(1),
                ..CaptureInput::default()
            },
            None,
        )
        .await
        .unwrap();
    let plan = checkpoints
        .prepare_restore(RestoreInput {
            cwd: repo.clone(),
            checkpoint_ref: checkpoint(1),
            ..RestoreInput::default()
        })
        .await
        .unwrap()
        .unwrap();
    for path in [&repo, &child] {
        run(path, &["update-ref", &checkpoint(1), "HEAD"]);
    }
    scramble_submodule(root.path());
    checkpoints.restore_prepared(vec![plan]).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(repo.join("a.txt")).unwrap(),
        "outer\n"
    );
    assert_eq!(
        std::fs::read_to_string(child.join("m.txt")).unwrap(),
        "module changed\n"
    );
    assert!(!child.join("extra/file.txt").exists());
    for path in [&repo, &child] {
        assert_eq!(run(path, &["diff", "--cached", "--name-only"]), "");
        assert!(!run(path, &["for-each-ref", "--format=%(refname)"]).contains("pre-rewind"));
    }
}

#[tokio::test]
async fn missing_lfs_object_refuses_undo_before_staging_or_files_change() {
    if !lfs_available() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let repo = local_lfs(root.path());
    write(&repo, "a.txt", "staged before undo\n");
    run(&repo, &["add", "a.txt"]);
    write(&repo, "a.txt", "edited again\n");
    write(&repo, "in/model one.big", "uncommitted large file\n");
    write(&repo, "new.txt", "untracked\n");
    remove(&repo, ".gitattributes");
    // Refreshing a racy index during git add can run the clean filter and repopulate the cache.
    remove_cached_object(&repo, "in/model one.big");
    let error = Checkpoints::new(git())
        .restore(RestoreInput {
            cwd: repo.clone(),
            checkpoint_ref: checkpoint(9),
            fallback_to_head: true,
            ..RestoreInput::default()
        })
        .await
        .unwrap_err();
    assert!(error.detail().contains("Git LFS"), "{error}");
    assert_eq!(run(&repo, &["show", ":a.txt"]), "staged before undo\n");
    for (name, bytes) in [
        ("a.txt", "edited again\n"),
        ("in/model one.big", "uncommitted large file\n"),
        ("new.txt", "untracked\n"),
    ] {
        assert_eq!(std::fs::read_to_string(repo.join(name)).unwrap(), bytes);
    }
    assert!(!repo.join(".gitattributes").exists());
}

#[tokio::test]
async fn inherited_file_url_rewrites_cannot_redirect_checkpoint_undo() {
    if !lfs_available() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let repo = local_lfs(root.path());
    write(&repo, "in/model one.big", "edited before undo\n");
    let mut env: Vec<_> = support::git_env()
        .into_iter()
        .map(|(key, value)| (key, Some(value)))
        .collect();
    env.extend([
        ("GIT_CONFIG_COUNT".into(), Some("1".into())),
        (
            "GIT_CONFIG_KEY_0".into(),
            Some("url.file:///other/.insteadOf".into()),
        ),
        ("GIT_CONFIG_VALUE_0".into(), Some("file:///".into())),
    ]);
    let git = vanish_git::Git::new(vanish_git::GitOptions {
        env,
        ..Default::default()
    });
    let error = Checkpoints::new(git)
        .restore(RestoreInput {
            cwd: repo.clone(),
            checkpoint_ref: checkpoint(9),
            fallback_to_head: true,
            ..RestoreInput::default()
        })
        .await
        .unwrap_err();
    assert!(error.detail().contains("redirect"), "{error}");
    assert_eq!(
        std::fs::read_to_string(repo.join("in/model one.big")).unwrap(),
        "edited before undo\n"
    );
}

#[tokio::test]
async fn missing_lfs_objects_outside_sparse_checkout_do_not_block_undo() {
    if !lfs_available() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let repo = local_lfs(root.path());
    run(&repo, &["sparse-checkout", "set", "--cone", "in"]);
    remove_cached_object(&repo, "out/other.big");
    write(&repo, "in/model one.big", "locally changed\n");
    Checkpoints::new(git())
        .restore(RestoreInput {
            cwd: repo.clone(),
            checkpoint_ref: checkpoint(9),
            fallback_to_head: true,
            ..RestoreInput::default()
        })
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(repo.join("in/model one.big")).unwrap(),
        "large bytes from HEAD\n"
    );
    assert!(!repo.join("out/other.big").exists());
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
            build: plain_an_hour_old,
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

fn answer<T>(result: Result<T, VcsError>, encode: impl FnOnce(T) -> Value) -> Value {
    match result {
        Ok(value) => json!({ "ok": encode(value) }),
        Err(error) => json!({ "error": { "tag": support::tag(&error), "detail": error.detail() } }),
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

struct Case<'a> {
    recorded: support::Scenario<'a>,
    checkpoints: Checkpoints,
    root: PathBuf,
    cwd: PathBuf,
}

fn checkpoint(turn: usize) -> String {
    format!("refs/vanish/orchestration-v2/checkpoints/thread/turn/{turn}")
}

impl Case<'_> {
    fn check(&mut self, step: &str, answer: &Value) {
        self.recorded.answer(step, &normalized(&self.root, answer));
        self.recorded.state(step, snapshot(&self.root));
    }

    async fn capture(
        &mut self,
        step: &str,
        turn: usize,
        previous: Option<usize>,
        excludes: &[String],
    ) {
        let range = self
            .checkpoints
            .capture(
                CaptureInput {
                    cwd: self.cwd.clone(),
                    checkpoint_ref: checkpoint(turn),
                    previous_checkpoint_ref: previous.map(checkpoint),
                    exclude_paths: excludes.to_vec(),
                },
                None,
            )
            .await;
        let range = answer(range, |range: Option<CheckpointRange>| json!(range));
        self.check(step, &range_shape(range));
    }

    async fn compare_turns(&mut self, from: usize, to: usize, excludes: &[String]) {
        let input = DiffInput {
            cwd: self.cwd.clone(),
            from_checkpoint_ref: checkpoint(from),
            to_checkpoint_ref: checkpoint(to),
            exclude_paths: excludes.to_vec(),
            ..DiffInput::default()
        };
        for (step, format, ignore_whitespace) in [
            ("patch", DiffFormat::Patch, false),
            ("numstat", DiffFormat::Numstat, false),
            ("patch without whitespace", DiffFormat::Patch, true),
        ] {
            let diff = DiffInput {
                ignore_whitespace,
                format,
                ..input.clone()
            };
            let diff = self.checkpoints.diff(&diff).await;
            self.check(step, &answer(diff, Value::String));
        }
        let some = ["a.txt", "dir/c.txt", "nowhere"].map(str::to_owned);
        let has_from = self
            .checkpoints
            .has_ref(&self.cwd, &input.from_checkpoint_ref)
            .await
            .unwrap_or(false);
        for (step, format, max_output_bytes, file_paths) in [
            ("patch cut off", DiffFormat::Patch, Some(120), None),
            ("numstat cut off", DiffFormat::Numstat, Some(12), None),
            (
                "patch of some",
                DiffFormat::Patch,
                None,
                Some(some.to_vec()),
            ),
            (
                "numstat of none",
                DiffFormat::Numstat,
                None,
                Some(Vec::new()),
            ),
        ] {
            // Recorded from HEAD instead, which the server never asks for.
            if !has_from {
                self.recorded.skip(step);
                self.recorded.state(step, snapshot(&self.root));
                continue;
            }
            let diff = DiffInput {
                format,
                max_output_bytes,
                file_paths,
                ..input.clone()
            };
            let diff = self.checkpoints.diff(&diff).await;
            self.check(step, &answer(diff, Value::String));
        }
        let paths = self
            .checkpoints
            .authored_paths(&AuthoredPathsInput {
                cwd: self.cwd.clone(),
                from_checkpoint_ref: input.from_checkpoint_ref,
                to_checkpoint_ref: checkpoint(to),
                range: None,
            })
            .await;
        let paths = answer(paths, |paths: Option<HashSet<String>>| {
            paths.map_or(Value::Null, |paths| {
                let mut paths: Vec<String> = paths.into_iter().collect();
                paths.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
                json!(paths)
            })
        });
        self.check("authored paths", &paths);
    }

    async fn restore(&mut self, step: &str, turn: usize, fallback: bool, excludes: &[String]) {
        let restored = self
            .checkpoints
            .restore(RestoreInput {
                cwd: self.cwd.clone(),
                checkpoint_ref: checkpoint(turn),
                fallback_to_head: fallback,
                exclude_paths: excludes.to_vec(),
            })
            .await;
        self.check(step, &answer(restored, Value::Bool));
    }

    async fn clean_head_and_copies(&mut self, excludes: &[String]) {
        let head = self.checkpoints.resolve_clean_head(&self.cwd).await;
        self.check("resolve clean head", &answer(head, |head| json!(head)));
        let copied = self
            .checkpoints
            .copy_ref_if_unchanged(&self.cwd, &checkpoint(3), &checkpoint(4), excludes)
            .await;
        self.check("copy if unchanged", &answer(copied, Value::Bool));
        let copied = self
            .checkpoints
            .copy_ref(&self.cwd, &checkpoint(1), &checkpoint(5))
            .await;
        self.check("copy ref", &answer(copied, Value::Bool));
    }

    async fn capture_head(&mut self) {
        let head = self.checkpoints.resolve_clean_head(&self.cwd).await;
        let Ok(Some(head)) = head else {
            return;
        };
        let captured = self
            .checkpoints
            .capture_head(&self.cwd, &checkpoint(6), &head, None)
            .await;
        self.check("capture head", &answer(captured, |()| Value::Null));
    }

    /// A ref naming an object that is not there, as after an interrupted write.
    async fn broken_ref(&mut self) {
        let folder = self
            .root
            .join("repo/.git/refs/vanish/orchestration-v2/checkpoints/thread/turn");
        if folder.is_dir() {
            std::fs::write(folder.join("8"), format!("{}\n", "1".repeat(40))).unwrap();
        }
        self.restore("restore broken ref", 8, false, &[]).await;
    }

    async fn delete(&mut self) {
        let refs: Vec<String> = (1..=7).map(checkpoint).collect();
        let deleted = self.checkpoints.delete_refs(&self.cwd, &refs).await;
        self.check("delete refs", &answer(deleted, |()| Value::Null));
    }
}

async fn play(scenario: &Scenario, root: &Path, recording: &Recording) {
    std::fs::create_dir_all(root).unwrap();
    (scenario.build)(root);
    let mut case = Case {
        recorded: recording.scenario(scenario.name),
        checkpoints: Checkpoints::new(git()),
        root: root.to_owned(),
        cwd: root.join(scenario.cwd),
    };
    let excludes: Vec<String> = scenario.excludes.iter().map(|&s| s.to_owned()).collect();
    case.check("setup", &Value::Null);
    case.recorded.skip("prepare");
    case.recorded.state("prepare", snapshot(root));
    {
        let _held = (scenario.hold)(root);
        case.capture("first capture", 1, None, &excludes).await;
    }
    (scenario.turn)(root);
    {
        let _held = (scenario.hold)(root);
        case.capture("second capture", 2, Some(1), &excludes).await;
    }
    case.compare_turns(1, 2, &excludes).await;
    case.capture("unchanged capture", 3, Some(2), &excludes)
        .await;
    case.clean_head_and_copies(&excludes).await;
    (scenario.after)(root);
    {
        let _held = (scenario.hold)(root);
        case.restore("restore first", 1, false, &excludes).await;
    }
    case.capture("capture after restore", 7, Some(3), &excludes)
        .await;
    (scenario.after)(root);
    {
        let _held = (scenario.hold)(root);
        case.restore("restore second", 2, false, &excludes).await;
    }
    case.restore("restore missing", 99, false, &excludes).await;
    case.capture_head().await;
    (scenario.after)(root);
    case.restore("restore missing to head", 99, true, &excludes)
        .await;
    case.broken_ref().await;
    case.delete().await;
}

#[test]
#[ignore = "checkpoints are off by default"]
fn checkpoints_as_recorded() {
    let recording = Recording::open("checkpoints");
    let base = tempfile::Builder::new().prefix("vgd").tempdir().unwrap();
    let base = dunce::canonicalize(base.path()).unwrap();
    let all = scenarios();
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get().min(6));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                    .unwrap();
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(scenario) = all.get(index) else {
                        return;
                    };
                    let root = base.join(format!("{index:02}"));
                    runtime.block_on(play(scenario, &root, &recording));
                }
            });
        }
    });
}
