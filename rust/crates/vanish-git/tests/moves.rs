//! A chat's git work moves from the laptop's checkout to the desk's clone of the same repository:
//! the commits the remote lacks, the edits, the staging and the new files, exactly. Nothing on the
//! desk is overwritten, and what fails leaves no trace there.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failed step fails the test"
)]

mod support;

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use support::{commit_all, git_env, init, remove, run, try_run, write};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use vanish_git::moves::{
    Applied, AppliedBranch, ApplyInput, ExtraWork, MAX_BUNDLE_BYTES, MoveError, MoveGit, PackInput,
    Package, TrackedFolder,
};
use vanish_git::worktree::SubmoduleMode;
use vanish_git::{Git, GitOptions};

const V1: &str = "export const version = 1;\n";
const V2: &str = "export const version = 2;\n";
const V3: &str = "export const version = 3;\n";

/// An origin, the laptop's repository that made it, and the desk's clone.
struct World {
    _folder: tempfile::TempDir,
    root: PathBuf,
    laptop: PathBuf,
    desk: PathBuf,
    moves: MoveGit,
    cancel: CancellationToken,
}

fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Git's output without the line end.
fn sh(cwd: &Path, args: &[&str]) -> String {
    run(cwd, args).trim_end().to_owned()
}

fn status(checkout: &Path) -> Vec<String> {
    let status = run(checkout, &["status", "--porcelain", "-uall"]);
    let mut lines: Vec<String> = status.lines().map(str::to_owned).collect();
    lines.sort();
    lines
}

/// What the user sees in a checkout: the index, and the changes in the index and on disk.
fn state(checkout: &Path) -> (Vec<String>, String, String) {
    (
        status(checkout),
        run(checkout, &["ls-files", "--stage"]),
        run(checkout, &["diff"]),
    )
}

/// Refs, worktrees and config of a repository, and what a move could leave in its git directory.
fn repository(checkout: &Path) -> String {
    let git_dir = PathBuf::from(sh(
        checkout,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    ));
    let mut scratch: Vec<String> = std::fs::read_dir(&git_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains("vanish"))
        .collect();
    scratch.sort();
    format!(
        "{}\n{}\n{}\n{scratch:?}",
        run(checkout, &["for-each-ref"]),
        run(checkout, &["worktree", "list", "--porcelain"]),
        std::fs::read_to_string(git_dir.join("config")).unwrap()
    )
}

fn read(root: &Path, path: &str) -> String {
    std::fs::read_to_string(root.join(path)).unwrap()
}

/// Publishes a repository as `<name>.git` beside it and makes that its origin.
fn publish(repository: &Path) -> PathBuf {
    let root = repository.parent().unwrap();
    let bare = repository.with_extension("git");
    let (from, to) = (slashed(repository), slashed(&bare));
    run(root, &["clone", "-q", "--bare", &from, &to]);
    run(repository, &["remote", "add", "origin", &to]);
    run(repository, &["fetch", "-q", "origin"]);
    bare
}

impl World {
    fn new() -> Self {
        Self::with(&[("app.ts", V1), ("old.ts", "export const gone = true;\n")])
    }

    fn with(files: &[(&str, &str)]) -> Self {
        let folder = tempfile::Builder::new().prefix("vmv").tempdir().unwrap();
        let root = dunce::canonicalize(folder.path()).unwrap();
        let laptop = root.join("laptop");
        init(&laptop, files);
        std::fs::rename(&laptop, root.join("origin")).unwrap();
        publish(&root.join("origin"));
        std::fs::rename(root.join("origin"), &laptop).unwrap();
        run(
            &root,
            &["clone", "-q", &slashed(&root.join("origin.git")), "desk"],
        );
        std::fs::create_dir(root.join("out")).unwrap();
        // The submodules here are folders, which git clones only for what the user typed.
        write(
            &root,
            "gitconfig",
            "[protocol \"file\"]\n\tallow = always\n[http]\n\tproxy =\n",
        );
        let mut env: Vec<_> = git_env()
            .into_iter()
            .map(|(name, value)| (name, Some(value)))
            .collect();
        env.push((
            "GIT_CONFIG_GLOBAL".into(),
            Some(root.join("gitconfig").into()),
        ));
        let git = Git::new(GitOptions {
            ceiling_directory: None,
            env,
        });
        Self {
            _folder: folder,
            laptop,
            desk: root.join("desk"),
            moves: MoveGit::new(git),
            cancel: CancellationToken::new(),
            root,
        }
    }

    /// An unpushed commit on a branch, then uncommitted work.
    fn work_on_laptop(&self) {
        run(&self.laptop, &["checkout", "-q", "-b", "fix/login"]);
        write(&self.laptop, "app.ts", V2);
        commit_all(&self.laptop, "unpushed: bump version");
        write(&self.laptop, "app.ts", V3);
        remove(&self.laptop, "old.ts");
        write(&self.laptop, "new.ts", "export const fresh = true;\n");
        run(&self.laptop, &["add", "new.ts"]);
    }

    fn pack_input(&self, id: &str) -> PackInput {
        PackInput {
            cwd: self.laptop.clone(),
            move_id: id.to_owned(),
            out_dir: self.root.join("out"),
            ..PackInput::default()
        }
    }

    async fn pack(&self, id: &str) -> Package {
        let input = self.pack_input(id);
        self.moves.pack(input, &self.cancel).await.unwrap()
    }

    /// The text of the refusal to pack.
    async fn unpackable(&self, id: &str) -> String {
        let input = self.pack_input(id);
        let refused = self.moves.pack(input, &self.cancel).await.unwrap_err();
        assert!(!run(&self.laptop, &["for-each-ref"]).contains("refs/vanish"));
        refused.to_string()
    }

    fn worktree(&self, id: &str) -> PathBuf {
        self.root.join(format!("worktree-{id}"))
    }

    fn apply_input(&self, id: &str, package: &Package) -> ApplyInput {
        ApplyInput {
            repo_root: self.desk.clone(),
            worktree_path: self.worktree(id),
            move_id: id.to_owned(),
            bundle_path: package.bundle_path.clone(),
            branch: package.branch.clone(),
            tip: package.tip.clone(),
            snapshot: package.snapshot.clone(),
            submodules: None,
            extras: Vec::new(),
        }
    }

    async fn apply(&self, input: ApplyInput) -> Applied {
        let folder = input.worktree_path.clone();
        let applied = self.moves.apply(input, &self.cancel).await.unwrap();
        assert!(folder.exists());
        assert!(!run(&self.desk, &["for-each-ref"]).contains("refs/vanish/moves"));
        applied
    }

    /// The refusal to apply, after checking that the desk is as it was before.
    async fn refused(&self, input: ApplyInput) -> MoveError {
        let folder = input.worktree_path.clone();
        let (before, existed) = (repository(&self.desk), folder.exists());
        let refused = self.moves.apply(input, &self.cancel).await.unwrap_err();
        assert_eq!(repository(&self.desk), before, "after: {refused}");
        assert_eq!(folder.exists(), existed, "after: {refused}");
        refused
    }
}

fn assert_contains(text: &str, part: &str) {
    assert!(text.contains(part), "{part:?} is not in {text:?}");
}

#[tokio::test]
async fn preview_includes_a_detached_child_once_and_skips_unavailable_checkouts() {
    let world = World::new();
    let child = world.root.join("detached child");
    run(
        &world.laptop,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            &slashed(&child),
            "main",
        ],
    );
    let subdir = child.join("nested");
    write(&child, "nested/new file", "one");
    write(&child, "app.ts", V2);
    let unborn = world.root.join("unborn");
    init(&unborn, &[]);
    write(&unborn, "notes", "stay here");
    let other = world.root.join("another repo");
    init(&other, &[("file", "other")]);
    write(&other, "new", "outside");
    let extras = [
        subdir,
        other,
        unborn,
        world.laptop.clone(),
        world.root.join("gone"),
    ];
    let preview = world
        .moves
        .preview(&world.laptop, &extras, &world.cancel)
        .await
        .unwrap();
    let top = sh(&child, &["rev-parse", "--show-toplevel"]);
    assert_eq!(preview.untracked, [format!("[{top}] nested/new file")]);
    assert_eq!(preview.estimated_bytes, (V2.len() + 3) as u64);
}

#[tokio::test(flavor = "multi_thread")]
async fn preview_and_revalidation_preserve_staging_and_cover_the_whole_checkout() {
    let world = World::new();
    let source = &world.laptop;
    write(source, ".gitignore", "*.secret\n");
    write(source, "private.secret", "local only");
    write(source, "app.ts", V2);
    run(source, &["add", "app.ts", ".gitignore"]);
    write(source, "app.ts", V3);
    write(source, "notes/a b.md", "one\n");
    let index = source.join(".git/index");
    let before = std::fs::read(&index).unwrap();
    let preview = world
        .moves
        .preview(&source.join("notes"), &[], &world.cancel)
        .await
        .unwrap();
    assert_eq!(preview.untracked, ["notes/a b.md"]);
    assert_eq!(preview.ignored, 1);
    assert!(preview.estimated_bytes >= 4 + V3.len() as u64);
    assert_eq!(
        std::fs::read_dir(world.root.join("out")).unwrap().count(),
        0
    );
    assert_eq!(std::fs::read(&index).unwrap(), before);

    let package = world.pack("capture").await;
    let verify = || world.moves.revalidate(&package.capture, &world.cancel);
    write(source, "private.secret", "still local");
    verify().await.unwrap();
    write(source, "notes/a b.md", "two\n");
    assert!(matches!(verify().await, Err(MoveError::Changed)));
    write(source, "notes/a b.md", "one\n");
    write(source, "app.ts", "export const version = 4;\n");
    assert!(matches!(verify().await, Err(MoveError::Changed)));
    assert_eq!(std::fs::read(&index).unwrap(), before);

    // Keep the working files fixed while changing only the staged contents.
    run(source, &["add", "app.ts"]);
    write(source, "app.ts", V3);
    assert!(matches!(verify().await, Err(MoveError::Changed)));
    let package = world.pack("branch").await;
    run(source, &["switch", "-q", "-c", "same-tip"]);
    assert!(matches!(
        world
            .moves
            .revalidate(&package.capture, &world.cancel)
            .await,
        Err(MoveError::Changed)
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ignored_file_removed_from_the_index_never_returns_through_head() {
    let world = World::with(&[(".env", "example\n"), ("kept.txt", "keep\n")]);
    let source = &world.laptop;
    run(source, &["rm", "--cached", ".env"]);
    write(source, ".gitignore", ".env\n");
    write(source, ".env", "local value\n");
    let index = source.join(".git/index");
    let before = std::fs::read(&index).unwrap();
    let error = world
        .moves
        .preview(source, &[], &world.cancel)
        .await
        .unwrap_err();
    assert_contains(&error.to_string(), ".env is staged for removal");
    let result = world
        .moves
        .pack(world.pack_input("private"), &world.cancel)
        .await;
    assert!(matches!(result, Err(MoveError::Changed)), "{result:?}");
    assert!(!world.root.join("out/private.bundle").exists());
    assert_eq!(std::fs::read(&index).unwrap(), before);
    assert_eq!(read(source, ".env"), "local value\n");

    // A real deletion does not put anything back on disk.
    remove(source, ".env");
    let package = world.pack("removed").await;
    write(source, ".env", "reappeared during transfer\n");
    assert!(matches!(
        world
            .moves
            .revalidate(&package.capture, &world.cancel)
            .await,
        Err(MoveError::Changed)
    ));
    remove(source, ".env");
    world
        .moves
        .revalidate(&package.capture, &world.cancel)
        .await
        .unwrap();
    let applied = world.apply(world.apply_input("removed", &package)).await;
    assert!(!world.worktree("removed").join(".env").exists());
    applied.undo().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rename_must_disclose_the_old_path_even_in_a_sparse_checkout() {
    let world = World::with(&[
        ("local dir/name.txt", "template\n"),
        ("hidden/kept", "keep\n"),
    ]);
    let source = &world.laptop;
    run(
        source,
        &["sparse-checkout", "set", "--no-cone", "/*", "!/hidden/"],
    );
    assert_eq!(
        sh(source, &["ls-files", "-v", "hidden/kept"]),
        "S hidden/kept"
    );
    run(source, &["mv", "local dir/name.txt", "template.txt"]);
    write(source, ".gitignore", "local dir/\n");
    write(source, "local dir/name.txt", "private\n");
    let before = std::fs::read(source.join(".git/index")).unwrap();
    let result = world
        .moves
        .pack(world.pack_input("hidden"), &world.cancel)
        .await;
    assert!(matches!(result, Err(MoveError::Changed)), "{result:?}");
    assert_eq!(std::fs::read(source.join(".git/index")).unwrap(), before);
    assert!(!world.root.join("out/hidden.bundle").exists());

    remove(source, ".gitignore");
    let preview = world
        .moves
        .preview(source, &[], &world.cancel)
        .await
        .unwrap();
    assert_eq!(preview.untracked, ["local dir/name.txt"]);
    let package = world.pack("disclosed").await;
    let applied = world.apply(world.apply_input("disclosed", &package)).await;
    let there = world.worktree("disclosed");
    assert_eq!(read(&there, "template.txt"), "template\n");
    assert_eq!(read(&there, "local dir/name.txt"), "private\n");
    assert_eq!(read(&there, "hidden/kept"), "keep\n");
    applied.undo().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edit_during_git_add_stops_the_move_and_discards_the_bundle() {
    let world = World::new();
    let source = &world.laptop;
    write(source, ".gitattributes", "*.trigger filter=edit\n");
    write(source, "a.txt", "before");
    write(source, "z.trigger", "trigger\n");
    // An untracked file reaches the clean filter only in the private index.
    run(
        source,
        &["config", "filter.edit.clean", "printf edited > a.txt; cat"],
    );
    let index = source.join(".git/index");
    let before = std::fs::read(&index).unwrap();
    let result = world
        .moves
        .pack(world.pack_input("changed"), &world.cancel)
        .await;
    assert!(matches!(result, Err(MoveError::Changed)), "{result:?}");
    assert_eq!(read(source, "a.txt"), "edited");
    assert_eq!(std::fs::read(&index).unwrap(), before);
    assert!(!world.root.join("out/changed.bundle").exists());
    assert!(!run(source, &["for-each-ref"]).contains("refs/vanish/moves"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_transient_tracked_edit_during_add_cannot_enter_the_bundle() {
    let world = World::with(&[
        (".gitattributes", "a.txt filter=edit\nz.txt filter=undo\n"),
        ("a.txt", "a\n"),
        ("middle.txt", "original\n"),
        ("z.txt", "z\n"),
    ]);
    let source = &world.laptop;
    for (name, value) in [("edit", "unreviewed"), ("undo", "reviewed")] {
        let filter = format!(
            "case \"$GIT_INDEX_FILE\" in *vanish-move-index-*) printf {value} > middle.txt; printf {name} >> .git/edits ;; esac; cat"
        );
        run(
            source,
            &["config", &format!("filter.{name}.clean"), &filter],
        );
    }
    write(source, "a.txt", "changed a");
    write(source, "middle.txt", "reviewed");
    write(source, "z.txt", "changed z");
    let before = state(source);
    let result = world
        .moves
        .pack(world.pack_input("undo"), &world.cancel)
        .await;
    assert_contains(&read(source, ".git/edits"), "editundo");
    assert_eq!(read(source, "middle.txt"), "reviewed");
    assert_eq!(state(source), before);
    assert!(matches!(result, Err(MoveError::Changed)), "{result:?}");
    assert!(!world.root.join("out/undo.bundle").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn review_checks_the_clean_blob_without_sending_the_unfiltered_file() {
    let world = World::with(&[(".gitattributes", "*.note filter=publish\n")]);
    let source = &world.laptop;
    let filter = |text| {
        run(
            source,
            &[
                "config",
                "filter.publish.clean",
                &format!("cat >/dev/null; printf {text}"),
            ],
        );
    };
    filter("published");
    write(source, "notes/my draft.note", "local only");
    let package = world.pack("clean").await;
    let applied = world.apply(world.apply_input("clean", &package)).await;
    assert_eq!(
        read(&world.worktree("clean"), "notes/my draft.note"),
        "published"
    );
    assert_eq!(read(source, "notes/my draft.note"), "local only");
    // The private add must not substitute the original bytes for a filter's output.
    run(
        source,
        &[
            "config",
            "filter.publish.clean",
            "case \"$GIT_INDEX_FILE\" in *vanish-move-index-*) cat ;; *) cat >/dev/null; printf published ;; esac",
        ],
    );
    assert!(matches!(
        world
            .moves
            .pack(world.pack_input("unfiltered"), &world.cancel)
            .await,
        Err(MoveError::Changed)
    ));
    assert!(!world.root.join("out/unfiltered.bundle").exists());
    filter("different");
    assert!(matches!(
        world
            .moves
            .revalidate(&package.capture, &world.cancel)
            .await,
        Err(MoveError::Changed)
    ));
    applied.undo().await;
}

#[cfg(unix)]
#[tokio::test]
async fn review_keeps_an_unchanged_non_text_name_and_handles_quoted_edits() {
    use std::os::unix::ffi::OsStrExt as _;

    let world = World::new();
    let source = &world.laptop;
    let name = std::ffi::OsStr::from_bytes(b"not-utf8-\xff");
    std::fs::write(source.join(name), "original").unwrap();
    commit_all(source, "unusual name");
    let path = "line\nbreak\t\"quote\"";
    write(source, path, "before");
    let package = world.pack("odd").await;
    assert_eq!(package.capture.files.untracked, [path]);
    let applied = world.apply(world.apply_input("odd", &package)).await;
    let tree = world.worktree("odd");
    assert_eq!(std::fs::read(tree.join(name)).unwrap(), b"original");
    assert_eq!(read(&tree, path), "before");
    applied.undo().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_case_conflict_in_the_index_must_survive_or_refuse_the_whole_move() {
    let world = World::new();
    let source = &world.laptop;
    run(source, &["config", "core.ignorecase", "false"]);
    let blob = sh(source, &["rev-parse", "HEAD:app.ts"]);
    let duplicate = format!("100644,{blob},APP.ts");
    run(
        source,
        &["update-index", "--add", "--cacheinfo", &duplicate],
    );
    let before = run(source, &["ls-files", "--stage"]);
    assert!(before.contains("APP.ts") && before.contains("app.ts"));
    if source.join("APP.ts").exists() {
        // Both names see app.ts. Status reports APP.ts as present, but rebuilding the
        // working tree drops it. The sender must refuse that unreviewed deletion.
        let input = world.pack_input("aliased");
        let original = repository(source);
        assert!(matches!(
            world.moves.pack(input, &world.cancel).await,
            Err(MoveError::Changed)
        ));
        assert_eq!(repository(source), original);
        assert_eq!(run(source, &["ls-files", "--stage"]), before);
        assert_eq!(read(source, "app.ts"), V1);

        // With both deletions visible, the two names can travel in the index alone.
        remove(source, "app.ts");
    }
    let package = world.pack("case").await;
    let input = world.apply_input("case", &package);
    if world.root.join("DESK").exists() {
        let error = world.refused(input).await;
        assert_contains(&error.to_string(), "differ only by case");
    } else {
        let applied = world.apply(input).await;
        assert_eq!(
            run(&world.worktree("case"), &["ls-files", "--stage"]),
            before
        );
        applied.undo().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn checkout_space_counts_every_path_and_a_refusal_rolls_back_the_claim() {
    let bytes = "a".repeat(1024 * 1024);
    let world = World::with(&[("a file", &bytes), ("folder/second", &bytes)]);
    run(&world.laptop, &["checkout", "-q", "-b", "new-branch"]);
    write(&world.laptop, "new file", "uncommitted");
    let package = world.pack("space").await;
    let required = 2 * bytes.len() as u64 + "uncommitted".len() as u64;
    assert!(package.bundle_bytes < required);
    let before = repository(&world.desk);
    let input = world.apply_input("space", &package);
    let path = input.worktree_path.clone();
    let refused = world
        .moves
        .apply_with_space(input, &world.cancel, |folder, size| {
            std::future::ready(if folder == path {
                assert_eq!(size, required);
                assert!(!path.join("a file").exists());
                Err("Not enough checkout space.")
            } else {
                assert!(folder.ends_with(".git"));
                assert_eq!(size, package.bundle_bytes);
                Ok(())
            })
        })
        .await
        .unwrap_err();
    assert_eq!(refused.to_string(), "Not enough checkout space.");
    assert!(!path.exists());
    assert_eq!(repository(&world.desk), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn carries_commits_edits_staging_and_new_files_exactly() {
    let world = World::new();
    let laptop = &world.laptop;
    let desk_before = repository(&world.desk);
    world.work_on_laptop();
    write(laptop, "both.ts", "staged\n");
    run(laptop, &["add", "both.ts"]);
    write(laptop, "both.ts", "unstaged\n");
    write(laptop, ".gitignore", ".env\nfixture.txt\nfolder\n");
    write(laptop, ".env", "SECRET=1\n");
    write(laptop, "fixture.txt", "staged\n");
    // An ignored file that the user added, which is a folder by now.
    write(laptop, "folder", "a file\n");
    run(laptop, &["add", "-f", "fixture.txt", "folder"]);
    write(laptop, "fixture.txt", "unstaged\n");
    remove(laptop, "folder");
    write(laptop, "folder/secret.env", "token\n");
    write(laptop, "packages/lib.ts", "export const lib = 1;\n");

    // A first try came as far as fetching its snapshot. The retry packs another one.
    let first = world.pack("one").await;
    let name = "refs/vanish/moves/one/snapshot";
    let bundle = slashed(&first.bundle_path);
    let spec = format!("{name}:{name}");
    run(&world.desk, &["fetch", "-q", "--no-tags", &bundle, &spec]);
    write(laptop, "ünï cödé/späce here.ts", "export {};\n");

    let (before, sent) = (repository(laptop), state(laptop));
    let package = world
        .moves
        .pack(
            PackInput {
                cwd: laptop.join("packages"),
                ..world.pack_input("one")
            },
            &world.cancel,
        )
        .await
        .unwrap();
    assert_eq!((repository(laptop), state(laptop)), (before, sent.clone()));
    assert_ne!(package.snapshot, first.snapshot);
    assert_eq!(package.branch.as_deref(), Some("fix/login"));
    assert_eq!(package.tip, sh(laptop, &["rev-parse", "HEAD"]));
    assert!(package.uncommitted && !package.lfs);
    assert_eq!(
        package.base_remote_url,
        Some(slashed(&world.root.join("origin.git")))
    );
    assert_eq!(
        package.bundle_bytes,
        std::fs::metadata(&package.bundle_path).unwrap().len()
    );

    let applied = world.apply(world.apply_input("one", &package)).await;
    let worktree = world.worktree("one");
    assert_eq!(applied.branch.as_deref(), Some("fix/login"));
    assert_eq!(sh(&worktree, &["rev-parse", "HEAD"]), package.tip);
    assert_eq!(sh(&worktree, &["branch", "--show-current"]), "fix/login");
    assert_eq!(state(&worktree), sent);
    assert_eq!(read(&worktree, "both.ts"), "unstaged\n");
    assert_eq!(read(&worktree, "fixture.txt"), "unstaged\n");
    assert!(!worktree.join(".env").exists() && !worktree.join("folder").exists());

    // On a task of its own, as a server runs it.
    tokio::spawn(applied.undo()).await.unwrap();
    assert!(!worktree.exists());
    assert_eq!(repository(&world.desk), desk_before);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_moved_chat_gets_the_ignored_files_of_the_computer_it_arrives_on() {
    let world = World::new();
    write(&world.laptop, ".gitignore", ".env\n");
    write(&world.laptop, ".env", "of the laptop\n");
    world.work_on_laptop();
    write(&world.desk, ".worktreeinclude", ".env\n");
    write(&world.desk, ".git/info/exclude", ".env\n");
    write(&world.desk, ".env", "of the desk\n");
    let package = world.pack("one").await;
    world.apply(world.apply_input("one", &package)).await;
    assert_eq!(read(&world.worktree("one"), ".env"), "of the desk\n");
}

/// After a move git shows the same changes, whatever the settings on either computer do with line
/// ends. A file that has CRLF only because git made it so follows the settings there; any other
/// arrives byte for byte.
#[tokio::test(flavor = "multi_thread")]
async fn line_ends_arrive_so_that_git_shows_the_same_changes() {
    let exact = [
        ("lf.txt", "one\ntwo\n"),
        ("mixed.txt", "one\r\ntwo\n"),
        ("kept crlf.txt", "one\r\ntwo\r\n"),
        ("run.bat", "echo\n"),
        ("raw.dat", "one\r\ntwo\r\n"),
        ("binary", "one\r\n\0\r\n"),
        ("new lf.txt", "new\n"),
        ("new mixed.txt", "new\r\nmixed\n"),
    ];
    let all_crlf = [
        ("crlf.txt", "one\r\ntwo\r\n"),
        ("dir/staged.txt", "staged\r\n"),
        ("new crlf.txt", "new\r\n"),
    ];
    // Its attributes, the same on both computers, want LF.
    let script = ("run.sh", "echo\r\n");
    for (here, there) in [
        ("true", "true"),
        ("true", "false"),
        ("false", "true"),
        ("false", "false"),
        ("input", "true"),
    ] {
        let settings = format!("from autocrlf={here} to autocrlf={there}");
        let world = World::with(&[
            (
                ".gitattributes",
                "*.bat text eol=crlf\n*.sh text eol=lf\n*.dat -text\n",
            ),
            ("lf.txt", "one\n"),
            ("mixed.txt", "one\n"),
            ("kept crlf.txt", "one\r\n"),
            ("crlf.txt", "one\n"),
            ("raw.dat", "one\n"),
            ("run.bat", "\n"),
            ("run.sh", "\n"),
            ("untouched.txt", "one\n"),
        ]);
        let laptop = &world.laptop;
        run(laptop, &["config", "core.autocrlf", here]);
        run(&world.desk, &["config", "core.autocrlf", there]);
        for (path, text) in exact.into_iter().chain(all_crlf).chain([script]) {
            write(laptop, path, text);
        }
        run(laptop, &["add", "dir/staged.txt"]);
        run(laptop, &["update-index", "--chmod=+x", "run.sh"]);
        let sent = state(laptop);
        let shown = ["diff", "HEAD", "--", "crlf.txt", "dir/staged.txt", "run.sh"];
        let changes = run(laptop, &shown);

        let package = world.pack("ends").await;
        assert_eq!(state(laptop), sent, "{settings}");
        world.apply(world.apply_input("ends", &package)).await;
        let worktree = world.worktree("ends");
        for (path, text) in exact {
            assert_eq!(read(&worktree, path), text, "{path} {settings}");
        }
        assert_eq!(status(&worktree), sent.0, "{settings}");
        if here == there {
            assert_eq!(state(&worktree), sent, "{settings}");
        }
        let is_converted = here != "false";
        if is_converted {
            assert_eq!(run(&worktree, &shown), changes, "{settings}");
        }
        for (path, text) in all_crlf {
            let text = if is_converted && there == "false" {
                text.replace('\r', "")
            } else {
                text.to_owned()
            };
            assert_eq!(read(&worktree, path), text, "{path} {settings}");
        }
        assert_eq!(read(&worktree, script.0), "echo\n", "{settings}");
        let untouched = if there == "true" { "one\r\n" } else { "one\n" };
        assert_eq!(read(&worktree, "untouched.txt"), untouched, "{settings}");
        let git_dir = PathBuf::from(sh(&worktree, &["rev-parse", "--absolute-git-dir"]));
        assert!(!git_dir.join("vanish-move-files").exists());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn moves_a_branch_here_only_forward() {
    let world = World::new();
    let desk = &world.desk;
    world.work_on_laptop();
    let package = world.pack("b").await;
    let input = || world.apply_input("b", &package);
    let branch = || sh(desk, &["rev-parse", "fix/login"]);
    let main = sh(desk, &["rev-parse", "main"]);

    // The desk has a commit of its own on the branch.
    run(desk, &["checkout", "-q", "-b", "fix/login"]);
    write(desk, "desk.ts", "export const mine = 1;\n");
    commit_all(desk, "desk-only work");
    let own = branch();
    write(desk, "old.ts", "export const gone = false;\n");
    let desk_state = state(desk);

    // While it is checked out there, the work arrives detached.
    let applied = world.apply(input()).await;
    assert_eq!(applied.branch, None);
    assert_eq!(
        sh(&world.worktree("b"), &["rev-parse", "HEAD"]),
        package.tip
    );
    assert_eq!(sh(&world.worktree("b"), &["branch", "--show-current"]), "");
    assert_eq!(state(&world.worktree("b")), state(&world.laptop));
    applied.undo().await;
    assert!(!world.worktree("b").exists());
    assert_eq!((branch(), state(desk)), (own, desk_state));

    run(desk, &["checkout", "-q", "-f", "main"]);
    let diverged = world.refused(input()).await;
    assert!(matches!(&diverged, MoveError::BranchDiverged { branch } if branch == "fix/login"));
    assert_eq!(
        diverged.to_string(),
        "fix/login here has commits the handed-off work lacks. Reconcile the branches, then hand off again."
    );

    // Behind the sent tip it moves forward, and back when the folder turns out to be taken.
    run(desk, &["branch", "-q", "-f", "fix/login", "main"]);
    write(&world.worktree("b"), "keep.txt", "mine\n");
    let taken = world.refused(input()).await.to_string();
    assert_eq!(taken, "A checkout already sits where this one would go.");
    assert_eq!(read(&world.worktree("b"), "keep.txt"), "mine\n");
    remove(&world.root, "worktree-b");

    // A snapshot sent with a tip it was not made on.
    let mismatched = ApplyInput {
        tip: main.clone(),
        ..input()
    };
    assert_eq!(
        world.refused(mismatched).await.to_string(),
        "The snapshot was not made on the commit it was sent with."
    );
    let unknown = ApplyInput {
        snapshot: main.clone(),
        ..input()
    };
    assert_eq!(
        world.refused(unknown).await.to_string(),
        "The bundle does not hold the snapshot it was sent with."
    );

    let applied = world.apply(input()).await;
    assert_eq!(applied.branch.as_deref(), Some("fix/login"));
    assert_eq!(branch(), package.tip);
    applied.undo().await;
    assert_eq!(branch(), main);

    // Someone moves the branch after the apply: taking it back leaves that alone.
    let applied = world.apply(input()).await;
    let other = sh(desk, &["commit-tree", "-m", "other", "main^{tree}"]);
    run(desk, &["update-ref", "refs/heads/fix/login", &other]);
    applied.undo().await;
    assert_eq!(branch(), other);
    assert!(!world.worktree("b").exists());

    // A detached checkout, with nothing uncommitted.
    run(&world.laptop, &["stash", "-q", "-u"]);
    run(&world.laptop, &["checkout", "-q", "--detach"]);
    let package = world.pack("d").await;
    assert_eq!(package.branch, None);
    assert!(!package.uncommitted);
    let applied = world.apply(world.apply_input("d", &package)).await;
    assert_eq!(applied.branch, None);
    assert_eq!(
        sh(&world.worktree("d"), &["rev-parse", "HEAD"]),
        package.tip
    );
    assert_eq!(status(&world.worktree("d")), [] as [&str; 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn fetches_the_commits_a_bundle_builds_on() {
    let world = World::new();
    let (laptop, desk) = (&world.laptop, &world.desk);
    // Pushed after the desk cloned, so the bundle leaves it out.
    write(laptop, "pushed.ts", "export const p = 1;\n");
    commit_all(laptop, "pushed later");
    run(laptop, &["push", "-q", "origin", "main"]);
    let published = sh(laptop, &["rev-parse", "HEAD"]);
    world.work_on_laptop();
    // The desk does not know this remote, so its commits travel.
    let fork = slashed(&world.root.join("fork.git"));
    run(&world.root, &["init", "-q", "--bare", &fork]);
    run(laptop, &["remote", "add", "fork", &fork]);
    run(laptop, &["push", "-q", "-u", "fork", "fix/login"]);
    let package = world.pack("base").await;
    let origin = slashed(&world.root.join("origin.git"));
    assert_eq!(package.base_remote_url.as_deref(), Some(origin.as_str()));
    let bundle = std::fs::read(&package.bundle_path).unwrap();
    let header = String::from_utf8_lossy(&bundle[..bundle.len().min(4096)]).into_owned();
    assert_contains(&header, &format!("\n-{published}"));

    let input = || world.apply_input("base", &package);
    run(desk, &["remote", "remove", "origin"]);
    let missing = world.refused(input()).await;
    assert!(matches!(missing, MoveError::MissingBase));
    assert_contains(&missing.to_string(), "even after fetching. Push the branch");

    // A remote that cannot be asked may have them: nothing says that they were never pushed.
    let gone = slashed(&world.root.join("gone.git"));
    run(desk, &["remote", "add", "origin", &gone]);
    let unasked = world.refused(input()).await.to_string();
    assert_contains(&unasked, "fetching them from origin failed");
    assert_contains(&unasked, "hand off again");
    assert!(!unasked.contains("Push the branch"), "{unasked}");

    // Nor does a bundle that cannot be read say anything about commits.
    let unreadable = ApplyInput {
        bundle_path: world.root.join("gitconfig"),
        ..input()
    };
    let unreadable = world.refused(unreadable).await;
    assert!(matches!(unreadable, MoveError::Step { .. }), "{unreadable}");

    // An origin that is gone does not keep another remote from being asked.
    run(desk, &["remote", "add", "backup", &origin]);
    let applied = world.apply(input()).await;
    assert_eq!(applied.branch.as_deref(), Some("fix/login"));
    assert!(world.worktree("base").join("pushed.ts").exists());
    assert_eq!(state(&world.worktree("base")), state(laptop));

    let nowhere = world.root.join("out");
    assert!(!world.moves.can_pack(&nowhere, &world.cancel).await);
    let refused = PackInput {
        cwd: nowhere.clone(),
        ..world.pack_input("none")
    };
    let refused = world.moves.pack(refused, &world.cancel).await.unwrap_err();
    assert_eq!(
        refused.to_string(),
        format!("{} is not a git checkout with a commit.", nowhere.display())
    );
    assert!(world.moves.can_pack(laptop, &world.cancel).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn each_clone_uses_its_own_primary_for_the_bundle_base_and_lfs() {
    let world = World::new();
    let (laptop, desk) = (&world.laptop, &world.desk);
    let primary = slashed(&world.root.join("primary.git"));
    run(&world.root, &["init", "-q", "--bare", &primary]);
    run(laptop, &["config", "vanish.primaryRemote", "publish"]);
    run(laptop, &["config", "vanish.mirrorRemote", "origin"]);
    let choose = "Choose an existing primary Git remote";
    assert_contains(&world.unpackable("stale").await, choose);

    run(laptop, &["remote", "add", "publish", &primary]);
    write(laptop, ".gitattributes", "*.bin filter=lfs\n");
    write(laptop, "asset.bin", pointer('a'));
    commit_all(laptop, "a large file");
    run(laptop, &["push", "-q", "--no-verify", "origin", "main"]);
    assert_contains(&world.unpackable("mirror").await, "not on the remote yet");
    run(laptop, &["push", "-q", "--no-verify", "publish", "main"]);
    write(laptop, "note.md", "draft\n");
    let package = world.pack("primary").await;
    assert!(package.lfs);
    assert_eq!(package.base_remote_url.as_deref(), Some(primary.as_str()));

    // The branch tracks origin, which has the missing commit. Only home may supply it.
    let input = || world.apply_input("primary", &package);
    let mirror = sh(desk, &["rev-parse", "origin/main"]);
    run(desk, &["config", "vanish.primaryRemote", "home"]);
    run(desk, &["config", "vanish.mirrorRemote", "origin"]);
    assert_contains(&world.refused(input()).await.to_string(), choose);
    let gone = slashed(&world.root.join("gone.git"));
    run(desk, &["remote", "add", "home", &gone]);
    assert!(matches!(
        world.refused(input()).await,
        MoveError::BaseNotFetched { remote, .. } if remote == "home"
    ));

    run(desk, &["remote", "set-url", "home", &primary]);
    world.apply(input()).await;
    assert_eq!(sh(desk, &["rev-parse", "origin/main"]), mirror);
    assert_eq!(read(&world.worktree("primary"), "asset.bin"), pointer('a'));
    assert_eq!(read(&world.worktree("primary"), "note.md"), "draft\n");
}

/// Bytes that do not compress.
fn noise(length: u64) -> Vec<u8> {
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let words = usize::try_from(length / 8 + 1).unwrap();
    std::iter::repeat_with(|| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed.to_le_bytes()
    })
    .take(words)
    .flatten()
    .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn leaves_out_and_then_refuses_what_does_not_fit() {
    let world = World::new();
    let side = world.root.join("side");
    run(
        &world.laptop,
        &["worktree", "add", "-q", "--detach", &slashed(&side)],
    );
    let big = noise(MAX_BUNDLE_BYTES + 1024);
    write(&side, "big.bin", &big);
    write(&world.laptop, "app.ts", V2);
    let mut input = world.pack_input("big");
    input.extras = vec![ExtraWork {
        branch: "vanish/moved/big/1".to_owned(),
        cwd: Some(side),
    }];
    let package = world.moves.pack(input, &world.cancel).await.unwrap();
    assert!(package.bundle_bytes < 10_000);
    assert_eq!(package.extras[0].commit, None);
    assert_eq!(
        package.extras[0].left.as_deref(),
        Some("It did not fit in the move beside the thread's own work.")
    );

    write(&world.laptop, "big.bin", &big);
    let input = world.pack_input("big");
    let refused = world.moves.pack(input, &world.cancel).await.unwrap_err();
    assert!(matches!(refused, MoveError::TooLarge { .. }));
    assert_eq!(
        refused.to_string(),
        "The unpushed work is 51 MiB, over the 50 MiB a handoff carries. Push the branch, then hand off again."
    );
    assert!(!world.root.join("out/big.bundle").exists());
}

/// A server that takes every connection and never answers: its address, and a message for each.
fn silent_server() -> (String, mpsc::UnboundedReceiver<()>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/repository.git", listener.local_addr().unwrap());
    let (connected, connections) = mpsc::unbounded_channel();
    std::thread::spawn(move || {
        let mut open = Vec::new();
        while let Ok((connection, _)) = listener.accept() {
            open.push(connection);
            if connected.send(()).is_err() {
                return;
            }
        }
    });
    (address, connections)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_leaves_nothing_behind() {
    const PATIENCE: Duration = Duration::from_secs(60);
    let world = World::new();
    let (laptop, desk) = (&world.laptop, &world.desk);
    let (address, mut connections) = silent_server();
    let main = sh(laptop, &["rev-parse", "HEAD"]);
    run(laptop, &["checkout", "-q", "-b", "with-module"]);
    write(
        laptop,
        ".gitmodules",
        format!("[submodule \"module\"]\n\tpath = module\n\turl = {address}\n"),
    );
    std::fs::create_dir(laptop.join("module")).unwrap();
    let pin = format!("160000,{main},module");
    run(laptop, &["update-index", "--add", "--cacheinfo", &pin]);
    commit_all(laptop, "a submodule that never answers");

    // While git adds the files.
    let started = world.root.join("filter-started");
    let filter = format!("touch '{}'; sleep 3; cat", slashed(&started));
    run(laptop, &["config", "filter.slow.clean", &filter]);
    write(laptop, ".gitattributes", "*.slow filter=slow\n");
    write(laptop, "x.slow", "x\n");
    let before = (
        repository(laptop),
        std::fs::read(laptop.join(".git/index")).unwrap(),
    );
    let cancel = CancellationToken::new();
    let packing = tokio::spawn({
        let (moves, input, cancel) = (world.moves.clone(), world.pack_input("c"), cancel.clone());
        async move { moves.pack(input, &cancel).await }
    });
    tokio::time::timeout(PATIENCE, async {
        while !started.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    cancel.cancel();
    assert!(matches!(packing.await.unwrap(), Err(MoveError::Cancelled)));
    assert_eq!(
        (
            repository(laptop),
            std::fs::read(laptop.join(".git/index")).unwrap()
        ),
        before
    );
    let stopped = world.moves.pack(world.pack_input("c"), &cancel).await;
    assert!(matches!(stopped, Err(MoveError::Cancelled)));
    run(laptop, &["config", "--unset", "filter.slow.clean"]);

    // While the submodule is cloned: the branch and the worktree exist by then.
    let package = world.pack("c").await;
    let desk_before = repository(desk);
    let cancel = CancellationToken::new();
    let applying = |input: ApplyInput, cancel: &CancellationToken| {
        let (moves, cancel) = (world.moves.clone(), cancel.clone());
        tokio::spawn(async move { moves.apply(input, &cancel).await.map(drop) })
    };
    let task = applying(world.apply_input("c", &package), &cancel);
    tokio::time::timeout(PATIENCE, connections.recv())
        .await
        .unwrap();
    assert!(world.worktree("c").join("app.ts").exists());
    assert!(try_run(desk, &["rev-parse", "--verify", "with-module"]).0);
    cancel.cancel();
    let error = task.await.unwrap().unwrap_err();
    assert_eq!(error.to_string(), "The move was cancelled.");
    assert!(!world.worktree("c").exists());
    assert_eq!(repository(desk), desk_before);

    // While the base is fetched.
    write(laptop, "pushed.ts", "export {};\n");
    commit_all(laptop, "pushed later");
    run(laptop, &["push", "-q", "origin", "HEAD:main"]);
    write(laptop, "app.ts", V2);
    let package = world.pack("c").await;
    run(desk, &["remote", "set-url", "origin", &address]);
    let desk_before = repository(desk);
    while connections.try_recv().is_ok() {}
    let cancel = CancellationToken::new();
    let task = applying(world.apply_input("c", &package), &cancel);
    tokio::time::timeout(PATIENCE, connections.recv())
        .await
        .unwrap();
    cancel.cancel();
    assert!(matches!(task.await.unwrap(), Err(MoveError::Cancelled)));
    assert!(!world.worktree("c").exists());
    assert_eq!(repository(desk), desk_before);
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_no_hook() {
    let hooks = [
        "post-checkout",
        "reference-transaction",
        "post-index-change",
    ];
    let folder = tempfile::Builder::new().prefix("vmh").tempdir().unwrap();
    let ran = dunce::canonicalize(folder.path()).unwrap().join("ran");
    let touch = format!("touch '{}'", slashed(&ran));
    let script = format!("#!/bin/sh\n{touch}\n");
    let names = hooks.map(|hook| format!(".hooks/{hook}"));
    let mut files = vec![("app.ts", V1), ("old.ts", "")];
    files.extend(names.iter().map(|name| (name.as_str(), script.as_str())));
    let world = World::with(&files);
    world.work_on_laptop();
    // The hooks are in the working tree, so the moved files bring them along.
    #[cfg(unix)]
    for name in &names {
        use std::os::unix::fs::PermissionsExt;
        for checkout in [&world.laptop, &world.desk] {
            let mode = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(checkout.join(name), mode).unwrap();
        }
    }
    let scoped = world.root.join("scoped.gitconfig");
    let section = |name: &str| {
        format!("[hook \"{name}\"]\n\tevent = post-checkout\n\tcommand = \"{touch}\"\n")
    };
    std::fs::write(&scoped, section("scoped")).unwrap();
    for checkout in [&world.laptop, &world.desk] {
        run(checkout, &["config", "core.hooksPath", ".hooks"]);
        let mut config = std::fs::File::options()
            .append(true)
            .open(checkout.join(".git/config"))
            .unwrap();
        let include = format!(
            "{}[includeIf \"onbranch:fix/login\"]\n\tpath = {}\n",
            section("own"),
            slashed(&scoped)
        );
        config.write_all(include.as_bytes()).unwrap();
    }
    let _ = std::fs::remove_file(&ran);

    let package = world.pack("h").await;
    let applied = world.apply_input("h", &package);
    let applied = world.moves.apply(applied, &world.cancel).await.unwrap();
    applied.undo().await;
    assert!(!ran.exists(), "a hook ran");
    assert!(!world.worktree("h").exists());

    // They do run for anyone else.
    run(&world.desk, &["checkout", "-q", "-b", "control"]);
    assert!(ran.exists());
}

fn moved(name: &str) -> String {
    format!("vanish/moved/x/{name}")
}

fn extra(name: &str, cwd: Option<&Path>) -> ExtraWork {
    ExtraWork {
        branch: moved(name),
        cwd: cwd.map(Path::to_path_buf),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_undisclosed_path_on_a_subagent_branch_stops_the_whole_move() {
    let world = World::new();
    let child = world.root.join("child");
    run(
        &world.laptop,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            &slashed(&child),
            "main",
        ],
    );
    run(&child, &["rm", "--cached", "app.ts"]);
    write(&child, ".gitignore", "app.ts\n");
    write(&child, "app.ts", "private\n");
    let mut input = world.pack_input("x");
    input.extras = vec![extra("child", Some(&child))];
    let result = world.moves.pack(input, &world.cancel).await;
    assert!(matches!(result, Err(MoveError::Changed)), "{result:?}");
    assert!(!world.root.join("out/x.bundle").exists());
    assert_eq!(read(&child, "app.ts"), "private\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn brings_the_work_of_subagents_as_branches() {
    let world = World::new();
    let (laptop, desk) = (&world.laptop, &world.desk);
    world.work_on_laptop();
    let [busy, idle, gone, foreign] =
        ["busy", "idle", "gone", "foreign"].map(|name| world.root.join(name));
    let path = slashed(&busy);
    run(
        laptop,
        &["worktree", "add", "-q", "-b", "sub/bisect", &path, "main"],
    );
    let path = slashed(&idle);
    run(
        laptop,
        &["worktree", "add", "-q", "--detach", &path, "main"],
    );
    init(&foreign, &[("f.txt", "f\n")]);
    write(&busy, "bisect.md", "# first bad commit\n");
    commit_all(&busy, "subagent: bisect notes");
    write(&busy, "scratch.txt", "half done\n");

    let mut input = world.pack_input("x");
    input.extras = vec![
        extra("busy", Some(&busy)),
        extra("idle", Some(&idle)),
        extra("gone", Some(&gone)),
        extra("foreign", Some(&foreign)),
        extra("same", Some(laptop)),
        extra("branch", None),
    ];
    let package = world.moves.pack(input, &world.cancel).await.unwrap();
    assert!(!run(laptop, &["for-each-ref"]).contains("refs/vanish"));
    assert_eq!(status(&busy), ["?? scratch.txt"]);
    let [carried, rest @ ..] = &*package.extras else {
        panic!("no extras")
    };
    assert!(carried.uncommitted && !carried.separate_index && carried.left.is_none());
    assert!(rest.iter().all(|extra| extra.commit.is_none()));
    let left: Vec<_> = rest.iter().map(|extra| extra.left.as_deref()).collect();
    assert_eq!(
        left,
        [
            None,
            Some("The checkout is no longer available."),
            Some("It is a checkout of another repository."),
            None,
            Some("The branch no longer exists here."),
        ]
    );

    let branch = moved("busy");
    let commit = carried.commit.clone().unwrap();
    let with_extra = |id: &str, package: &Package, branch: &str, commit: &str| ApplyInput {
        extras: vec![AppliedBranch {
            branch: branch.to_owned(),
            commit: commit.to_owned(),
        }],
        ..world.apply_input(id, package)
    };
    // Only under the prefix that moves use.
    let refused = world
        .refused(with_extra("x", &package, "main", &commit))
        .await;
    assert_contains(&refused.to_string(), "does not hold the subagent work");
    let desk_before = repository(desk);
    let applied = world
        .apply(with_extra("x", &package, &branch, &commit))
        .await;
    let show = |what: &str| sh(desk, &["show", &format!("{branch}{what}")]);
    assert_eq!(show(":scratch.txt"), "half done");
    assert_eq!(show(":bisect.md"), "# first bad commit");
    let parent = format!("{branch}~1");
    assert_eq!(
        sh(desk, &["log", "-1", "--format=%s", &parent]),
        "subagent: bisect notes"
    );

    // Onward from the desk: the branch has no checkout there. The third computer has it from an
    // earlier visit, behind the arriving work.
    let mut onward = world.pack_input("y");
    onward.cwd = world.worktree("x");
    onward.extras = vec![extra("busy", None)];
    let onward = world.moves.pack(onward, &world.cancel).await.unwrap();
    assert_eq!(onward.extras[0].commit.as_deref(), Some(commit.as_str()));
    let third = world.root.join("third");
    run(&world.root, &["clone", "-q", "origin.git", "third"]);
    run(&third, &["branch", &branch, "main"]);
    let third_before = repository(&third);
    let to_third = || ApplyInput {
        repo_root: third.clone(),
        ..with_extra("y", &onward, &branch, &commit)
    };
    let returned = world.moves.apply(to_third(), &world.cancel).await.unwrap();
    assert_eq!(sh(&third, &["rev-parse", &branch]), commit);
    returned.undo().await;
    assert_eq!(repository(&third), third_before);
    // A checkout there keeps the branch where it is.
    let path = slashed(&world.root.join("third-busy"));
    run(&third, &["worktree", "add", "-q", &path, &branch]);
    let third_before = repository(&third);
    let refused = world
        .moves
        .apply(to_third(), &world.cancel)
        .await
        .unwrap_err();
    assert!(matches!(&refused, MoveError::BranchCheckedOut { branch: name } if *name == branch));
    assert_contains(
        &refused.to_string(),
        "is checked out in another worktree here and differs.",
    );
    assert_eq!(repository(&third), third_before);

    applied.undo().await;
    assert_eq!(repository(desk), desk_before);

    // A file that is staged but gone from the folder, and work that the remote has.
    write(&idle, "index.md", "staged only\n");
    run(&idle, &["add", "index.md"]);
    remove(&idle, "index.md");
    remove(&busy, "scratch.txt");
    run(&busy, &["push", "-q", "origin", "HEAD"]);
    let mut input = world.pack_input("z");
    input.extras = vec![extra("idle", Some(&idle)), extra("busy", Some(&busy))];
    let package = world.moves.pack(input, &world.cancel).await.unwrap();
    assert!(package.extras[0].separate_index && package.extras[0].uncommitted);
    let staged = format!("{}^:index.md", package.extras[0].commit.as_ref().unwrap());
    assert_eq!(sh(laptop, &["show", &staged]), "staged only");
    assert_eq!(package.extras[1].commit, None);
    assert_eq!(
        package.extras[1].pushed_commit,
        Some(sh(&busy, &["rev-parse", "HEAD"]))
    );
}

/// `inner`, and `outer` with `inner` as `nested`, both published beside the origin.
fn submodule_sources(world: &World) -> (PathBuf, PathBuf) {
    let (inner, outer) = (world.root.join("inner"), world.root.join("outer"));
    init(&inner, &[("inner.ts", "export const inner = 1;\n")]);
    publish(&inner);
    init(&outer, &[("outer.ts", "export const outer = 1;\n")]);
    publish(&outer);
    run(
        &outer,
        &["submodule", "add", "-q", "../inner.git", "nested"],
    );
    commit_all(&outer, "nested submodule");
    run(&outer, &["push", "-q", "origin", "main"]);
    (inner, outer)
}

fn add_submodule(checkout: &Path) {
    run(
        checkout,
        &["submodule", "add", "-q", "../outer.git", "module"],
    );
    run(
        checkout,
        &["submodule", "update", "-q", "--init", "--recursive"],
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn checks_out_submodules_as_the_receiver_wants_them() {
    let world = World::new();
    let (laptop, desk) = (&world.laptop, &world.desk);
    let (_, outer) = submodule_sources(&world);
    // Neither the template's hooks nor its config may reach a clone.
    let ran = slashed(&world.root.join("ran"));
    write(
        &world.root,
        "template/config",
        format!("[hook \"template\"]\n\tevent = post-checkout\n\tcommand = \"touch '{ran}'\"\n"),
    );
    let mut config = std::fs::File::options()
        .append(true)
        .open(world.root.join("gitconfig"))
        .unwrap();
    let template = slashed(&world.root.join("template"));
    writeln!(config, "[init]\n\ttemplateDir = {template}").unwrap();
    drop(config);

    run(laptop, &["checkout", "-q", "-b", "with-module"]);
    add_submodule(laptop);
    // A pin without a declaration stays what it is.
    let pin = format!("160000,{},orphan/sub", sh(laptop, &["rev-parse", "HEAD"]));
    std::fs::create_dir_all(laptop.join("orphan/sub")).unwrap();
    run(laptop, &["update-index", "--add", "--cacheinfo", &pin]);
    commit_all(laptop, "submodule and orphan");
    // The checkout of the submodule is ahead of its pin, and has a stash.
    write(&outer, "outer.ts", "export const outer = 2;\n");
    commit_all(&outer, "bump outer");
    run(&outer, &["push", "-q", "origin", "main"]);
    let module = laptop.join("module");
    run(&module, &["pull", "-q", "origin", "main"]);
    run(&module, &["config", "status.showStash", "true"]);
    write(&module, "outer.ts", "saved for later\n");
    run(&module, &["stash", "-q"]);
    let bumped = sh(&module, &["rev-parse", "HEAD"]);

    // Only the chosen primary has the sibling repositories named by
    // relative URLs. The receiving branch still tracks the mirror.
    run(
        desk,
        &[
            "remote",
            "add",
            "source",
            &slashed(&world.root.join("origin.git")),
        ],
    );
    run(
        desk,
        &[
            "remote",
            "set-url",
            "origin",
            &slashed(&world.root.join("elsewhere/origin.git")),
        ],
    );
    run(desk, &["config", "vanish.primaryRemote", "source"]);
    run(desk, &["config", "vanish.mirrorRemote", "origin"]);
    let package = world.pack("s").await;
    let input = |mode: Option<SubmoduleMode>| ApplyInput {
        submodules: mode,
        ..world.apply_input("s", &package)
    };
    let worktree = world.worktree("s");
    let desk_before = repository(desk);
    let there = worktree.join("module");
    let checks = std::sync::Mutex::new(Vec::new());
    let applied = world
        .moves
        .apply_with_space(input(None), &world.cancel, |folder, size| {
            checks.lock().unwrap().push((folder, size));
            std::future::ready(Ok(()))
        })
        .await
        .unwrap();
    let checks = checks.into_inner().unwrap();
    assert!(worktree.exists());
    assert!(!run(desk, &["for-each-ref"]).contains("refs/vanish/moves"));
    assert!(
        checks
            .iter()
            .any(|(path, size)| path == &there && *size > 0)
    );
    assert!(checks.contains(&(
        there.join("nested"),
        "export const inner = 1;\n".len() as u64
    )));
    assert_eq!(sh(&there, &["rev-parse", "HEAD"]), bumped);
    assert_eq!(read(&there, "outer.ts"), "export const outer = 2;\n");
    assert_eq!(read(&there, "nested/inner.ts"), "export const inner = 1;\n");
    assert_eq!(status(&worktree), [" M module"]);
    assert!(!sh(&there, &["config", "--local", "--list"]).contains("template"));
    assert!(!Path::new(&ran).exists());
    applied.undo().await;
    assert!(!worktree.exists());
    assert_eq!(repository(desk), desk_before);

    let applied = world.apply(input(Some(SubmoduleMode::TopLevel))).await;
    assert!(there.join("outer.ts").exists());
    assert!(!there.join("nested/.git").exists());
    applied.undo().await;

    // The change of the pin would be lost.
    let skipped = world.refused(input(Some(SubmoduleMode::None))).await;
    assert_eq!(
        skipped.to_string(),
        "This move changes submodule module, but worktree submodules are set to Skip here. Enable submodules in project settings, then move again."
    );

    // Without leave to use folders as remotes, the clone fails and nothing stays.
    let strict = World {
        moves: MoveGit::new(support::git()),
        ..world
    };
    let world = strict;
    let refused = world.refused(ApplyInput {
        submodules: None,
        ..world.apply_input("s", &package)
    });
    assert_eq!(
        refused.await.to_string(),
        format!(
            "Submodule module at commit {} could not be checked out here. Push the submodule commits and check repository access on this machine, then move again.",
            &bumped[..12]
        )
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_receivers_own_config_decides_about_known_submodules() {
    let world = World::new();
    let (laptop, desk) = (&world.laptop, &world.desk);
    submodule_sources(&world);
    add_submodule(laptop);
    commit_all(laptop, "submodule");
    run(laptop, &["push", "-q", "origin", "main"]);
    run(desk, &["pull", "-q", "origin", "main"]);
    run(laptop, &["checkout", "-q", "-b", "work"]);
    write(laptop, "app.ts", V2);
    let package = world.pack("k").await;
    let there = world.worktree("k").join("module");
    let input = || world.apply_input("k", &package);

    // A mirror that the desk set for the submodule.
    let mirror = slashed(&world.root.join("mirror.git"));
    run(
        &world.root,
        &["clone", "-q", "--bare", "outer.git", &mirror],
    );
    run(desk, &["config", "submodule.module.url", &mirror]);
    let applied = world.apply(input()).await;
    assert_eq!(sh(&there, &["remote", "get-url", "origin"]), mirror);
    applied.undo().await;

    // Opted out here, in an included file.
    let included = slashed(&world.root.join("included"));
    run(
        desk,
        &["config", "-f", &included, "submodule.module.update", "none"],
    );
    run(desk, &["config", "include.path", &included]);
    let applied = world.apply(input()).await;
    assert!(!there.join(".git").exists());
    assert_eq!(status(&world.worktree("k")), [" M app.ts"]);
    applied.undo().await;

    // The desk's own vanish.json, not one that arrives.
    run(desk, &["config", "--unset", "include.path"]);
    write(
        desk,
        "vanish.json",
        "{ \"worktreeSubmodules\": \"none\", }\n",
    );
    commit_all(desk, "no submodules here");
    let applied = world.apply(input()).await;
    assert!(!there.join(".git").exists());
    applied.undo().await;

    // A commit that only another remote has can be packed, but not checked out there.
    let module = laptop.join("module");
    write(&module, "outer.ts", "export const outer = 3;\n");
    commit_all(&module, "only on the fork");
    let fork = slashed(&world.root.join("outer-fork.git"));
    run(&world.root, &["init", "-q", "--bare", &fork]);
    run(&module, &["remote", "add", "fork", &fork]);
    run(&module, &["push", "-q", "fork", "HEAD:main"]);
    let package = world.pack("k").await;
    let changed = |mode| ApplyInput {
        submodules: Some(mode),
        ..world.apply_input("k", &package)
    };
    let refused = world.refused(changed(SubmoduleMode::Recursive)).await;
    assert_contains(&refused.to_string(), "Submodule module at commit");
    run(desk, &["config", "submodule.module.update", "none"]);
    let refused = world.refused(changed(SubmoduleMode::Recursive)).await;
    assert_eq!(
        refused.to_string(),
        "This move changes submodule module, which is configured with update = none. Commit the submodule change or override its update setting, then move again."
    );
}

fn pointer(digit: char) -> String {
    format!(
        "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize 123\n",
        digit.to_string().repeat(64)
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn refuses_submodules_with_work_that_would_stay_behind() {
    let world = World::new();
    let laptop = &world.laptop;
    let (inner, outer) = submodule_sources(&world);
    add_submodule(laptop);
    write(laptop, "packages/pkg.ts", "export {};\n");
    commit_all(laptop, "submodule");
    let module = laptop.join("module");

    // Whatever the submodule's own config hides.
    run(&module, &["config", "status.showUntrackedFiles", "no"]);
    write(&module, "draft.ts", "export {};\n");
    let refused = world.moves.pack(
        PackInput {
            cwd: laptop.join("packages"),
            ..world.pack_input("dirty")
        },
        &world.cancel,
    );
    assert_eq!(
        refused.await.unwrap_err().to_string(),
        "Submodule module has uncommitted changes. Commit and push them in the submodule, then move again."
    );
    remove(&module, "draft.ts");
    write(&module, "nested/draft.ts", "export {};\n");
    assert_contains(
        &world.unpackable("dirty").await,
        "Submodule module/nested has uncommitted changes.",
    );
    remove(&module, "nested/draft.ts");

    // A local tag does not make a commit pushed.
    let pushed = sh(&module, &["rev-parse", "HEAD"]);
    write(&module, "outer.ts", "export const outer = 2;\n");
    commit_all(&module, "local only");
    run(&module, &["tag", "local-only"]);
    let local = sh(&module, &["rev-parse", "HEAD"]);
    assert_eq!(
        world.unpackable("unpushed").await,
        format!(
            "Submodule module is at commit {}, which is not on any remote tracking branch. Push the submodule commits (or fetch/unshallow its remote branches), then move again.",
            &local[..12]
        )
    );

    // Staged at one commit while the checkout is at another, or staged for removal.
    run(laptop, &["add", "module"]);
    run(&module, &["checkout", "-q", &pushed]);
    assert_contains(
        &world.unpackable("staged").await,
        "Submodule module has a staged commit change that differs from its working tree.",
    );
    run(laptop, &["reset", "-q"]);
    run(laptop, &["rm", "-q", "--cached", "module"]);
    write(laptop, ".gitignore", "module/\n");
    assert_contains(
        &world.unpackable("removed").await,
        "Submodule module is staged for removal while its directory remains.",
    );
    remove(laptop, ".gitignore");
    run(laptop, &["reset", "-q"]);

    // Conflicts, in a submodule and in a file.
    let conflicted = |path: &str, mode: &str, id: &str| {
        // A merge leaves no plain entry beside the two sides.
        let none = "0".repeat(id.len());
        let stages = format!("0 {none}\t{path}\n{mode} {id} 2\t{path}\n{mode} {id} 3\t{path}\n");
        write(&world.root, "stages", stages);
        let updated = std::process::Command::new("git")
            .current_dir(laptop)
            .envs(git_env())
            .args(["update-index", "--index-info"])
            .stdin(std::fs::File::open(world.root.join("stages")).unwrap())
            .status()
            .unwrap();
        assert!(updated.success());
    };
    conflicted("module", "160000", &pushed);
    assert_contains(
        &world.unpackable("conflict").await,
        "Submodule module has merge conflicts. Resolve them, then move again.",
    );
    run(laptop, &["reset", "-q"]);
    conflicted(
        "app.ts",
        "100644",
        &sh(laptop, &["rev-parse", "HEAD:app.ts"]),
    );
    let unmerged = run(laptop, &["ls-files", "--unmerged"]);
    assert_eq!(
        world.unpackable("conflict").await,
        "Resolve the merge conflicts in app.ts, then move again."
    );
    assert_eq!(run(laptop, &["ls-files", "--unmerged"]), unmerged);
    run(laptop, &["reset", "-q"]);

    // A deleted folder is an ordinary change; files in an empty submodule are not.
    run(laptop, &["submodule", "deinit", "-q", "-f", "module"]);
    world.pack("empty").await;
    write(&module, "draft.ts", "export {};\n");
    assert_contains(
        &world.unpackable("draft").await,
        "Submodule module is not initialized but contains files that would be left behind.",
    );
    remove(laptop, "module");
    let package = world.pack("deleted").await;
    let applied = world.apply(world.apply_input("deleted", &package)).await;
    assert_eq!(status(&world.worktree("deleted")), [" D module"]);
    applied.undo().await;

    // A repository that is no submodule.
    init(&laptop.join("embedded"), &[("e.ts", "export {};\n")]);
    assert_eq!(
        world.unpackable("embedded").await,
        "embedded is an embedded git repository without a .gitmodules entry. Remove it or add it as a submodule, then move again."
    );
    remove(laptop, "embedded");

    // Beside the checkout, a repository that the project tracks.
    let tracked = |name: &str, path: &Path| TrackedFolder {
        path: path.to_path_buf(),
        name: name.to_owned(),
    };
    let mut input = world.pack_input("tracked");
    input.tracked_folders = vec![
        tracked("itself", &laptop.join("packages")),
        tracked("gone", &world.root.join("gone")),
        tracked("plain", &world.root.join("out")),
        tracked("inner", &inner),
    ];
    world
        .moves
        .pack(input.clone(), &world.cancel)
        .await
        .unwrap();
    write(&inner, "draft.ts", "export {};\n");
    let refused = world.moves.pack(input, &world.cancel).await.unwrap_err();
    assert_eq!(
        refused.to_string(),
        "Tracked repository inner has uncommitted changes that a move would leave behind. Commit and push them there, then move again."
    );

    // LFS files in a submodule: refused here, and there when it was not checked out here.
    write(&outer, "asset.bin", pointer('b').replace('\n', "\r\n"));
    commit_all(&outer, "an asset in LFS");
    run(&outer, &["push", "-q", "origin", "main"]);
    run(laptop, &["checkout", "-q", "--", "module"]);
    run(laptop, &["submodule", "update", "-q", "--init", "--remote"]);
    let lfs = "Thread moves do not support Git LFS files inside submodules.";
    assert_eq!(world.unpackable("lfs").await, lfs);
    commit_all(laptop, "pin the asset");
    run(laptop, &["submodule", "deinit", "-q", "-f", "module"]);
    let package = world.pack("lfs").await;
    let refused = world.refused(world.apply_input("lfs", &package)).await;
    assert_eq!(refused.to_string(), lfs);
}

#[tokio::test(flavor = "multi_thread")]
async fn moves_lfs_files_as_pointers_only_when_the_remote_has_them() {
    const NOT_THERE: &str = "Git LFS files changed here are not on the remote yet. Commit and push them, then move again.";
    let world = World::new();
    let (laptop, desk) = (&world.laptop, &world.desk);
    write(laptop, ".gitattributes", "*.bin filter=lfs\n");
    write(laptop, "asset.bin", pointer('a'));
    commit_all(laptop, "an asset in LFS");
    run(laptop, &["push", "-q", "--no-verify", "origin", "main"]);
    // On a pushed commit, and below unpushed work.
    write(laptop, "note.md", "draft\n");
    assert!(world.pack("pushed").await.lfs);
    world.work_on_laptop();
    let package = world.pack("lfs").await;
    assert!(package.lfs);

    // The desk's git-lfs does not run.
    for (key, value) in [
        ("process", "false"),
        ("smudge", "false"),
        ("required", "true"),
    ] {
        run(desk, &["config", &format!("filter.lfs.{key}"), value]);
    }
    world.apply(world.apply_input("lfs", &package)).await;
    assert_eq!(read(&world.worktree("lfs"), "asset.bin"), pointer('a'));

    // Only the laptop has the file that a changed or a new pointer stands for. More small files
    // than one search takes, and a larger file that quotes a pointer, change nothing about that.
    write(laptop, "asset.bin", pointer('b'));
    assert_eq!(world.unpackable("changed").await, NOT_THERE);
    write(laptop, "asset.bin", pointer('a'));
    for index in 0..300 {
        write(
            laptop,
            &format!("many/{index}.ts"),
            format!("export const n = {index};\n"),
        );
    }
    write(
        laptop,
        "notes.md",
        format!("{}{}", pointer('c'), "padding\n".repeat(200)),
    );
    world.pack("quoted").await;
    write(laptop, "zz.bin", pointer('c'));
    assert_eq!(world.unpackable("added").await, NOT_THERE);
    remove(laptop, "zz.bin");
    remove(laptop, "many");

    // Under another name it is still a file the remote has, once the index knows that name.
    std::fs::rename(laptop.join("asset.bin"), laptop.join("renamed.bin")).unwrap();
    assert_eq!(
        world.unpackable("renamed").await,
        "Stage the changes to Git LFS files before moving, so git lfs pull preserves the same files there."
    );
    run(laptop, &["add", "-A"]);
    assert!(world.pack("renamed").await.lfs);

    // Restored after it was removed: only the remote's history has it.
    run(laptop, &["rm", "-q", "-f", "renamed.bin"]);
    commit_all(laptop, "remove the asset");
    run(laptop, &["push", "-q", "--no-verify", "origin", "HEAD"]);
    write(laptop, "asset.bin", pointer('a'));
    run(laptop, &["add", "asset.bin"]);
    assert!(world.pack("restored").await.lfs);
}

#[tokio::test(flavor = "multi_thread")]
async fn moves_sparse_and_sha256_checkouts() {
    let world = World::with(&[("app.ts", V1), (".repos/ref/README.md", "ref\n")]);
    let (laptop, desk) = (&world.laptop, &world.desk);
    let head = sh(laptop, &["rev-parse", "HEAD"]);
    let pin = format!("160000,{head},.repos/ref/orphan");
    run(laptop, &["update-index", "--add", "--cacheinfo", &pin]);
    run(
        laptop,
        &[
            "commit",
            "-q",
            "-m",
            "an orphan outside the sparse checkout",
        ],
    );
    run(laptop, &["push", "-q", "origin", "main"]);
    run(desk, &["pull", "-q", "origin", "main"]);
    for checkout in [laptop, desk] {
        run(
            checkout,
            &["sparse-checkout", "set", "--no-cone", "/*", "!/.repos/"],
        );
    }
    // An edit that a flag in the index hides.
    run(laptop, &["update-index", "--assume-unchanged", "app.ts"]);
    write(laptop, "app.ts", V3);
    let package = world.pack("sparse").await;
    world.apply(world.apply_input("sparse", &package)).await;
    assert_eq!(status(&world.worktree("sparse")), [" M app.ts"]);
    assert_eq!(read(&world.worktree("sparse"), "app.ts"), V3);

    // Every file deleted.
    let sha256 = world.root.join("sha256");
    std::fs::create_dir(&sha256).unwrap();
    run(&sha256, &["init", "-q", "--object-format=sha256"]);
    write(&sha256, "only.ts", V1);
    commit_all(&sha256, "start");
    publish(&sha256);
    run(&world.root, &["clone", "-q", "sha256.git", "sha256-desk"]);
    run(&sha256, &["checkout", "-q", "-b", "delete-all"]);
    remove(&sha256, "only.ts");
    let input = PackInput {
        cwd: sha256,
        ..world.pack_input("sha256")
    };
    let package = world.moves.pack(input, &world.cancel).await.unwrap();
    let input = ApplyInput {
        repo_root: world.root.join("sha256-desk"),
        ..world.apply_input("sha256", &package)
    };
    world.apply(input).await;
    assert_eq!(status(&world.worktree("sha256")), [" D only.ts"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn discards_what_a_crash_left() {
    let world = World::new();
    let desk = &world.desk;
    world.work_on_laptop();
    let package = world.pack("crash").await;
    let worktree = world.worktree("crash");
    let before = repository(desk);

    // The apply finished but the chat was never committed. Simulate the temporary refs and
    // a locked worktree left behind by a crash.
    let input = world.apply_input("crash", &package);
    drop(world.apply(input).await);
    let bundle = slashed(&package.bundle_path);
    let refs = "refs/vanish/moves/crash/*:refs/vanish/moves/crash/*";
    run(desk, &["fetch", "-q", "--no-tags", &bundle, refs]);
    let path = slashed(&worktree);
    run(
        desk,
        &["worktree", "lock", "--reason", "initializing", &path],
    );
    write(&worktree, "half.ts", "export {};\n");

    // Another move's id and folder change nothing.
    let other = world.root.join("other");
    write(&other, "keep.txt", "mine\n");
    let crashed = repository(desk);
    world.moves.discard(desk, &worktree, "other").await;
    world.moves.discard(desk, &other, "other").await;
    world.moves.discard(desk, desk, "other").await;
    assert_eq!(repository(desk), crashed);
    assert_eq!(read(&worktree, "half.ts"), "export {};\n");
    assert!(other.join("keep.txt").exists() && desk.join("app.ts").exists());

    world.moves.discard(desk, &worktree, "crash").await;
    assert!(!worktree.exists());
    assert_eq!(sh(desk, &["rev-parse", "fix/login"]), package.tip);
    run(desk, &["branch", "-q", "-D", "fix/login"]);
    assert_eq!(repository(desk), before);

    // An older landing recorded a name before git claimed it. The same registration alone
    // must never authorize removal, even when the name matches and recovery runs twice.
    run(desk, &["worktree", "add", "-q", "--detach", &path]);
    write(&worktree, "keep.txt", "mine\n");
    let legacy = repository(desk);
    let (moves, repository_root) = (world.moves.clone(), desk.clone());
    let folder = worktree.clone();
    tokio::spawn(async move { moves.discard(&repository_root, &folder, "crash").await })
        .await
        .unwrap();
    world.moves.discard(desk, &worktree, "crash").await;
    assert_eq!(repository(desk), legacy);
    assert_eq!(read(&worktree, "keep.txt"), "mine\n");
    // Nothing to clean up in a folder that is no repository.
    world.moves.discard(&other, &worktree, "crash").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_committed_checkout_survives_a_second_landings_recovery() {
    let world = World::new();
    world.work_on_laptop();
    let package = world.pack("first").await;
    let input = world.apply_input("first", &package);
    let worktree = input.worktree_path.clone();
    // An older receiver picked the same folder for fix/login and fix-login. Leave its
    // second apply at the first space check, before it fetched or registered anything.
    let mut second = world.apply_input("second", &package);
    second.branch = Some("fix-login".to_owned());
    second.worktree_path.clone_from(&worktree);
    let checking = tokio::sync::Notify::new();
    let mut other = Box::pin(world.moves.apply_with_space(second, &world.cancel, |_, _| {
        checking.notify_one();
        std::future::pending()
    }));
    tokio::select! {
        () = checking.notified() => {}
        result = &mut other => panic!("second apply ended before the gate: {result:?}"),
    }
    world.apply(input).await.accept().await;
    write(&worktree, "keep.txt", "unsaved work\n");
    drop(other);
    let committed = repository(&world.desk);
    for id in ["second", "first", "second"] {
        world.moves.discard(&world.desk, &worktree, id).await;
        assert_eq!(repository(&world.desk), committed);
        assert_eq!(read(&worktree, "keep.txt"), "unsaved work\n");
    }
}
