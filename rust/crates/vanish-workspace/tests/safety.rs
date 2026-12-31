//! Every way a client's path could reach outside its project.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::*;
use vanish_workspace::files::{FileError, Files, READ_MAX_BYTES, content_revision};
use vanish_workspace::known::{self, KnownRoots};
use vanish_workspace::paths::{self, ServerPaths};
use vanish_workspace::root::{RootError, normalize_root, resolve_within};
use vanish_workspace::types::MetadataKind;

fn files(home: &str) -> Files {
    Files::new(ServerPaths {
        home: home.to_owned(),
        state_dir: at(home, "state"),
        secrets_dir: at(home, "state/secrets"),
    })
}

fn write(files: &Files, cwd: &str, path: &str, contents: &str) -> Result<bool, FileError> {
    files
        .write(&roots(cwd), &git(), cwd, path, contents, None)
        .map(|written| written.created)
}

#[test]
fn move_confirmation_refuses_only_saves_inside_the_real_checkout() {
    let project = temp();
    let root = &project.path;
    let checkout = mkdir(root, "dir with spaces");
    let file = put(&checkout, "notes/file", "first");
    link_dir(&checkout, &at(root, "alias"));
    let leases = vanish_workspace::lease::Leases::default();
    let files = Files::with_leases(ServerPaths::default(), leases.clone());
    let mut snapshot = leases.try_snapshot(&[checkout]).unwrap();
    write(&files, root, "alias/notes/file", "reviewed").unwrap();
    assert!(snapshot.try_block_saves());
    for path in ["alias/notes/file", "dir with spaces/new/file"] {
        assert!(matches!(
            write(&files, root, path, "edit"),
            Err(FileError::Moving)
        ));
    }
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "reviewed");
    assert!(!std::path::Path::new(&at(root, "dir with spaces/new")).exists());
    write(&files, root, "another/file", "elsewhere").unwrap();
    drop(snapshot);
    write(&files, root, "alias/notes/file", "edit").unwrap();
    assert_eq!(std::fs::read_to_string(file).unwrap(), "edit");
}

#[test]
fn metadata_describes_files_and_folders_and_nothing_else() {
    let project = temp();
    let p = &project.path;
    let custom = put(p, "custom-name", "abc");
    let npmrc = put(p, ".npmrc", "x=1");
    let folder = mkdir(p, "folder.ts");
    let missing = at(p, "missing");
    let asked = vec![
        custom.clone(),
        npmrc.clone(),
        folder.clone(),
        custom.clone(),
        missing.clone(),
        "relative".to_owned(),
    ];
    let found = files(p).metadata(&asked);
    assert_eq!(found[&custom].as_ref().unwrap().byte_length, Some(3));
    assert!(matches!(
        found[&npmrc].as_ref().unwrap().kind,
        MetadataKind::File
    ));
    assert!(matches!(
        found[&folder].as_ref().unwrap().kind,
        MetadataKind::Directory
    ));
    assert!(found[&missing].is_none());
    assert!(found["relative"].is_none());
}

#[test]
fn metadata_types_scripts_by_their_first_line() {
    let project = temp();
    let p = &project.path;
    let cases = [
        ("lf", "#!/bin/sh\n", Some("text/x-shellscript")),
        ("crlf", "#!/bin/dash\r\n", Some("text/x-shellscript")),
        ("none", "#!/usr/bin/run-dash\n", None),
        ("ruby", "#!/usr/bin/ruby3.3\n", Some("text/x-ruby")),
        ("env", "#!/usr/bin/env ruby3.2\n", Some("text/x-ruby")),
        ("other", "#!/usr/bin/rubyist\n", None),
    ];
    for (name, contents, expected) in cases {
        let path = put(p, name, contents);
        let found = files(p).metadata(std::slice::from_ref(&path));
        assert_eq!(
            found[&path].as_ref().unwrap().mime_type.as_deref(),
            expected,
            "{name}"
        );
    }
}

#[test]
fn network_paths_are_never_stated() {
    let project = temp();
    let asked: Vec<String> = [
        r"\\attacker.test\s\a.ts",
        "//attacker.test/s/a.ts",
        r"/\attacker.test\s",
    ]
    .map(str::to_owned)
    .to_vec();
    let started = std::time::Instant::now();
    let found = files(&project.path).metadata(&asked);
    assert!(found.values().all(Option::is_none));
    assert!(started.elapsed() < std::time::Duration::from_millis(500));
    for path in &asked {
        assert!(paths::is_network_path(path), "{path}");
    }
    #[cfg(windows)]
    for path in [
        r"\??\UNC\host\s",
        "/??/UNC/host/s",
        r"\\?\UNC\host\s",
        r"\\.\pipe\x",
    ] {
        assert!(paths::is_network_path(path), "{path}");
    }
}

#[test]
fn reads_keep_byte_order_marks_and_odd_names() {
    let project = temp();
    let p = &project.path;
    put(p, "bom.txt", "\u{feff}hello");
    put(p, " report.txt", "spaced");
    let files = files(p);
    let read = files.read(p, "bom.txt", false).unwrap();
    assert_eq!((read.contents.as_str(), read.byte_length), ("hello", 8));
    assert_eq!(
        files.read(p, " report.txt", false).unwrap().contents,
        "spaced"
    );
    // Writing keeps the mark the file had.
    write(&files, p, "bom.txt", "bye").unwrap();
    assert_eq!(
        std::fs::read(at(p, "bom.txt")).unwrap(),
        "\u{feff}bye".as_bytes()
    );
}

#[test]
fn absolute_paths_outside_the_project_can_be_read() {
    let project = temp();
    let other = temp();
    let outside = put(&other.path, "notes.md", "outside");
    let read = files(&project.path)
        .read(&project.path, &outside, false)
        .unwrap();
    assert_eq!(read.read_only, None);
    assert_eq!((read.contents.as_str(), read.byte_length), ("outside", 7));
}

#[test]
fn home_relative_reads_come_from_the_server_home() {
    let project = temp();
    let home = temp();
    put(&home.path, ".claude/CLAUDE.md", "home");
    put(&project.path, "~/.claude/CLAUDE.md", "decoy");
    let read = files(&home.path)
        .read(&project.path, "~/.claude/CLAUDE.md", false)
        .unwrap();
    assert_eq!(read.contents, "home");
}

#[test]
fn server_state_cannot_be_read() {
    let project = temp();
    let home = temp();
    let files = files(&home.path);
    for name in [
        "state/secrets/key",
        "state/statev2.sqlite",
        "state/statev2.sqlite-wal",
    ] {
        let path = put(&home.path, name, "secret");
        assert!(files.read(&project.path, &path, false).is_err(), "{name}");
        assert!(
            files.metadata(std::slice::from_ref(&path))[&path].is_none(),
            "{name}"
        );
    }
    // A link in the project does not open them either.
    link_dir(&at(&home.path, "state/secrets"), &at(&project.path, "peek"));
    assert!(files.read(&project.path, "peek/key", false).is_err());
}

#[cfg(windows)]
#[test]
fn git_bash_drive_paths_are_read() {
    let project = temp();
    let path = put(&project.path, "a.txt", "drive");
    let posix = format!(
        "/{}{}",
        path.chars().next().unwrap().to_ascii_lowercase(),
        path[2..].replace('\\', "/")
    );
    let read = files(&project.path)
        .read(&project.path, &posix, false)
        .unwrap();
    assert_eq!(read.contents, "drive");
}

#[test]
fn a_network_path_outside_the_workspace_is_refused_unread() {
    let project = temp();
    let files = files(&project.path);
    let started = std::time::Instant::now();
    for (cwd, path) in [
        (project.path.as_str(), "//attacker.test/s/a.md"),
        ("//nas.test/share/project", "//attacker.test/s/a.md"),
        (project.path.as_str(), r"\\attacker.test\s\a.md"),
    ] {
        assert!(files.read(cwd, path, false).is_err(), "{cwd} {path}");
    }
    assert!(started.elapsed() < std::time::Duration::from_millis(500));
}

#[cfg(windows)]
#[test]
fn dot_dot_cannot_climb_off_a_unc_share() {
    let root = r"\\?\UNC\nas.test\share\project";
    let path = r"\\?\UNC\attacker.test\s\..\..\nas.test\share\project\a.md";
    let resolved = paths::resolve(root, path);
    assert_eq!(resolved, r"\\?\UNC\nas.test\share\project\a.md");
}

#[test]
fn a_link_out_of_the_project_is_readable_but_marked_read_only() {
    let project = temp();
    let other = temp();
    put(&other.path, "shared/a.md", "shared");
    link_dir(&at(&other.path, "shared"), &at(&project.path, "linked"));
    let files = files(&project.path);
    let read = files.read(&project.path, "linked/a.md", false).unwrap();
    assert_eq!(read.read_only, Some(true));
    assert_eq!(read.contents, "shared");
    let missing = files.read(&project.path, "linked/new.md", true).unwrap();
    assert_eq!(missing.exists, Some(false));
}

#[test]
fn large_and_binary_files() {
    let project = temp();
    let p = &project.path;
    let mut text = "a".repeat(READ_MAX_BYTES as usize - 1);
    text.push('é');
    text.push_str("tail");
    put(p, "big.txt", &text);
    put(p, "zero.bin", b"a\0b");
    put(p, "latin1.txt", [0x66, 0xe9, 0x66]);
    let files = files(p);
    let read = files.read(p, "big.txt", false).unwrap();
    assert!(read.truncated);
    assert_eq!(read.contents.len(), READ_MAX_BYTES as usize - 1);
    assert_eq!(read.byte_length, text.len() as u64);
    for name in ["zero.bin", "latin1.txt"] {
        let error = files.read(p, name, false).unwrap_err();
        assert!(matches!(error, FileError::Binary { .. }), "{name}: {error}");
    }
}

#[test]
fn writes_need_a_known_workspace_and_a_relative_path() {
    let project = temp();
    let other = temp();
    let files = files(&project.path);
    let error = files
        .write(
            &roots(&project.path),
            &git(),
            &other.path,
            "a.txt",
            "x",
            None,
        )
        .unwrap_err();
    assert!(matches!(error, FileError::UnknownWorkspace(_)), "{error}");
    let absolute = at(&project.path, "a.txt");
    let error = write(&files, &project.path, &absolute, "x").unwrap_err();
    assert!(matches!(error, FileError::OutsideRoot(_)), "{error}");
    assert!(write(&files, &project.path, "deep/new.txt", "x").unwrap());
    assert!(!write(&files, &project.path, "deep/new.txt", "y").unwrap());
}

#[test]
fn revisions_guard_saves() {
    let project = temp();
    let p = &project.path;
    let files = files(p);
    let save = |path: &str, contents: &str, revisions: &[String]| {
        files.write(&roots(p), &git(), p, path, contents, Some(revisions))
    };
    put(p, "a.txt", "one");
    let error = save("a.txt", "two", &[content_revision("other")]).unwrap_err();
    assert!(matches!(error, FileError::Changed { .. }), "{error}");
    save("a.txt", "two", &[content_revision("one")]).unwrap();
    let revision = [content_revision("two")];
    let results: Vec<bool> = std::thread::scope(|scope| {
        (0..8)
            .map(|i| {
                let save = &save;
                let revision = &revision;
                scope.spawn(move || save("a.txt", &format!("writer {i}"), revision).is_ok())
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .collect()
    });
    assert_eq!(results.iter().filter(|saved| **saved).count(), 1);
    let big = "x".repeat(3 * 1024 * 1024);
    put(p, "big.txt", &big);
    save("big.txt", "small", &[content_revision(&big)]).unwrap();
    std::fs::remove_file(at(p, "a.txt")).unwrap();
    let error = save("a.txt", "three", &revision).unwrap_err();
    assert!(matches!(error, FileError::Changed { .. }), "{error}");
}

#[test]
fn dot_dot_is_refused() {
    let project = temp();
    let files = files(&project.path);
    for path in [
        "../escape.md",
        "../escape.md ",
        " folder/../../escape.md",
        "a/../../escape.md",
        ".",
        "",
        "a/..",
    ] {
        let error = write(&files, &project.path, path, "x").unwrap_err();
        assert!(
            matches!(error, FileError::OutsideRoot(_)),
            "{path:?}: {error}"
        );
        assert!(resolve_within(&project.path, path).is_err(), "{path:?}");
    }
}

#[cfg(windows)]
#[test]
fn windows_spellings_are_refused() {
    let project = temp();
    let files = files(&project.path);
    let drive = &project.path[..2];
    let mut paths: Vec<String> = [
        r"..\escape.md",
        r"a\..\..\escape.md",
        r"\escape.md",
        r"\\host\share\a",
        r"\\?\C:\escape.md",
        r"\??\C:\escape.md",
        "C:escape.md",
        "a.txt::$DATA",
        "a.txt:stream",
        "... ",
        ".. /escape.md",
        "...",
        "NUL",
        "con.txt",
        "dir/COM1",
        "LPT¹",
        "a\0b",
    ]
    .map(str::to_owned)
    .to_vec();
    paths.push(format!("{drive}escape.md"));
    for path in paths {
        let error = write(&files, &project.path, &path, "x").unwrap_err();
        assert!(
            matches!(error, FileError::OutsideRoot(_)),
            "{path:?}: {error}"
        );
    }
    // Case and drive letters name the same folder, not a way out or a second project.
    let upper = project.path.to_uppercase();
    write(&files, &upper, "Case.txt", "x").unwrap();
    assert!(known::assert_contains(&roots(&project.path), &SystemGit, &upper).is_ok());
    assert_eq!(
        files
            .read(&project.path, "case.TXT", false)
            .unwrap()
            .contents,
        "x"
    );
}

/// The 8.3 name of a path, where the volume still makes them.
#[cfg(windows)]
fn short_name(path: &str) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let output = std::process::Command::new("cmd")
        .raw_arg(format!("/c for %I in (\"{path}\") do @echo %~sI"))
        .output()
        .ok()?;
    let short = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (short.contains('~') && short != path).then_some(short)
}

#[cfg(windows)]
#[test]
fn short_names_cannot_reach_git_folders() {
    let project = temp();
    let p = &project.path;
    put(p, ".git/config", "x");
    put(p, "a long folder name/x.txt", "x");
    let files = files(p);
    for path in [
        "GIT~1/config",
        "git~1/config",
        ".git./config",
        ".GIT /config",
    ] {
        assert!(write(&files, p, path, "y").is_err(), "{path}");
    }
    assert_eq!(std::fs::read(at(p, ".git/config")).unwrap(), b"x");
    match short_name(&at(p, "a long folder name")) {
        Some(short) => {
            let name = short.rsplit('\\').next().unwrap();
            write(&files, p, &format!("{name}/x.txt"), "y").unwrap();
            assert_eq!(
                std::fs::read(at(p, "a long folder name/x.txt")).unwrap(),
                b"y"
            );
        }
        None => eprintln!("SKIPPED: this volume makes no short names"),
    }
}

#[test]
fn writes_do_not_follow_links_out() {
    let project = temp();
    let other = temp();
    let p = &project.path;
    put(&other.path, "file.md", "keep");
    put(&other.path, "folder/inner/a.md", "keep");
    link_dir(&at(&other.path, "folder"), &at(p, "linked-dir"));
    let files = files(p);
    for path in [
        "linked-dir/new.md",
        "linked-dir/inner/a.md",
        "linked-dir/deep/er/new.md",
    ] {
        let error = write(&files, p, path, "x").unwrap_err();
        assert!(
            matches!(error, FileError::ResolvedOutsideRoot { .. }),
            "{path}: {error}"
        );
    }
    assert!(!std::path::Path::new(&at(&other.path, "folder/new.md")).exists());
    assert!(!std::path::Path::new(&at(&other.path, "folder/deep")).exists());
    assert_eq!(
        std::fs::read(at(&other.path, "folder/inner/a.md")).unwrap(),
        b"keep"
    );
    if link_file(&at(&other.path, "file.md"), &at(p, "linked-file.md")) {
        assert!(write(&files, p, "linked-file.md", "x").is_err());
        assert_eq!(std::fs::read(at(&other.path, "file.md")).unwrap(), b"keep");
    }
    if link_file(&at(&other.path, "not-yet.md"), &at(p, "dangling.md")) {
        assert!(write(&files, p, "dangling.md", "x").is_err());
        assert!(!std::path::Path::new(&at(&other.path, "not-yet.md")).exists());
    }
    // A link that stays inside is written through.
    put(p, "real/a.md", "old");
    link_dir(&at(p, "real"), &at(p, "inside"));
    write(&files, p, "inside/a.md", "new").unwrap();
    assert_eq!(std::fs::read(at(p, "real/a.md")).unwrap(), b"new");
}

#[test]
fn git_folders_cannot_be_written() {
    let project = temp();
    let p = &project.path;
    put(p, ".git/config", "x");
    mkdir(p, "sub/.git");
    put(p, ".bare/HEAD", "ref: refs/heads/main\n");
    put(p, ".bare/objects/info/packs", "");
    mkdir(p, ".bare/refs/heads/main");
    mkdir(p, ".bare/hooks/.git");
    put(p, ".bare/worktrees/main/HEAD", "x");
    put(p, ".bare/worktrees/main/commondir", "../..");
    mkdir(p, "docs");
    link_dir(&at(p, ".git"), &at(p, "docs/link"));
    let files = files(p);
    for path in [
        ".git/config",
        ".git/hooks/pre-commit",
        "sub/.git",
        "sub/.git/config",
        ".GIT/config",
        ".g\u{131}t/config",
        ".git. /config",
        ".git::$INDEX_ALLOCATION/config",
        "GIT~1/config",
        ".bare/config",
        "docs/link/config",
    ] {
        assert!(write(&files, p, path, "y").is_err(), "{path}");
    }
    for (cwd, path) in [
        (".git", "config"),
        (".bare", "hooks/post-checkout"),
        (".bare/hooks", "post-checkout"),
        (".bare/worktrees/main", "commondir"),
    ] {
        let cwd = at(p, cwd);
        let result = files.write(&roots(p), &git(), &cwd, path, "y", None);
        assert!(result.is_err(), "{cwd} {path}");
    }
    assert_eq!(std::fs::read(at(p, ".git/config")).unwrap(), b"x");
}

#[test]
fn files_beside_git_folders_can_be_written() {
    let parent = temp();
    let p = &at(&parent.path, "repo.git");
    put(p, "HEAD", "ref: refs/heads/main\n");
    mkdir(p, "objects");
    mkdir(p, "refs");
    put(p, "main/.git", "gitdir: ../worktrees/main\n");
    let files = files(p);
    let main = at(p, "main");
    for path in [
        ".gitignore",
        ".gitattributes",
        ".github/workflows/ci.yml",
        "vendor/lib.git/README.md",
        ".github/CODEOWNERS",
    ] {
        files
            .write(&roots(p), &git(), &main, path, "x", None)
            .unwrap_or_else(|error| panic!("{path}: {error}"));
    }
    write(&files, p, "main/plan.md", "x").unwrap();
}

#[test]
fn roots_are_validated() {
    let project = temp();
    let p = &project.path;
    let file = put(p, "a.txt", "x");
    assert!(matches!(
        normalize_root(&at(p, "no"), p, false),
        Err(RootError::NotExists(_))
    ));
    assert!(matches!(
        normalize_root(&file, p, false),
        Err(RootError::NotDirectory(_))
    ));
    assert_eq!(
        normalize_root(&at(p, "made"), p, true).unwrap(),
        at(p, "made")
    );
    assert_eq!(normalize_root("~/made", p, false).unwrap(), at(p, "made"));
    let resolved = resolve_within(p, "a/./b/../c.txt").unwrap();
    assert_eq!(
        (resolved.absolute, resolved.relative),
        (at(p, "a/c.txt"), "a/c.txt".to_owned())
    );
}

#[test]
fn the_drive_or_file_system_root_is_not_a_workspace() {
    let root = if cfg!(windows) { r"C:\" } else { "/" };
    let known = KnownRoots {
        project_roots: vec![root.to_owned()],
        ..KnownRoots::default()
    };
    assert!(known::assert_contains(&known, &SystemGit, root).is_err());
}
