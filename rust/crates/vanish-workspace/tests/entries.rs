//! Listing, searching and browsing, with the cases of `WorkspaceEntries.test.ts`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::*;
use vanish_workspace::entries::Workspaces;
use vanish_workspace::types::{ContentMatches, ContentQuery, EntryKind, ProjectEntry};

fn workspaces() -> Workspaces {
    Workspaces::new(git(), "")
}

fn repository() -> Temp {
    let folder = temp();
    run_git(&folder.path, &["init"]);
    folder
}

fn commit(cwd: &str) {
    run_git(cwd, &["add", "."]);
    run_git(cwd, &["commit", "--allow-empty", "-m", "init"]);
}

fn entry(path: &str, kind: EntryKind) -> ProjectEntry {
    ProjectEntry::new(path, kind)
}

fn ignored(path: &str, kind: EntryKind) -> ProjectEntry {
    ProjectEntry {
        ignored: true,
        ..ProjectEntry::new(path, kind)
    }
}

fn paths(entries: &[ProjectEntry]) -> Vec<&str> {
    entries.iter().map(|entry| entry.path.as_str()).collect()
}

fn sorted(mut paths: Vec<String>) -> Vec<String> {
    paths.sort();
    paths
}

fn search(w: &Workspaces, cwd: &str, query: &str, kind: Option<EntryKind>) -> Vec<String> {
    let found = w.search(cwd, query, 100, kind, false).unwrap();
    found.entries.into_iter().map(|entry| entry.path).collect()
}

#[test]
fn lists_one_folder_with_ignored_entries_labelled() {
    use EntryKind::{Directory, File};
    let project = repository();
    let cwd = &project.path;
    put(cwd, "tracked.txt", "");
    run_git(cwd, &["add", "tracked.txt"]);
    put(cwd, ".gitignore", "node_modules/\n.env\ntracked.txt\n");
    put(cwd, ".env", "secret=value");
    put(cwd, "node_modules/pkg/index.js", "");
    put(cwd, "node_modules/pkg/[id].js", "");
    put(cwd, "src/index.ts", "");
    mkdir(cwd, "empty");
    run_git(cwd, &["init", "sub"]);
    put(cwd, "sub/.gitignore", "dist/\n");
    put(cwd, "sub/dist/out.js", "");
    let gitlink = run_git(cwd, &["hash-object", "tracked.txt"]);
    run_git(
        cwd,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{gitlink},sub"),
        ],
    );
    run_git(cwd, &["init", "node_modules/pkg"]);
    run_git(cwd, &["init", "sub/dist"]);

    let w = workspaces();
    let root = w.list(cwd, Some("")).unwrap();
    for expected in [
        ignored(".env", File),
        ignored("node_modules", Directory),
        entry("src", Directory),
        entry("empty", Directory),
        entry("tracked.txt", File),
    ] {
        assert!(
            root.entries.contains(&expected),
            "{expected:?} in {:?}",
            root.entries
        );
    }
    assert!(
        !paths(&root.entries)
            .iter()
            .any(|p| p.contains('/') || *p == ".git")
    );
    assert!(!root.truncated);
    let package = w.list(cwd, Some("node_modules/pkg")).unwrap();
    for name in ["index.js", "[id].js"] {
        let expected = ignored(&format!("node_modules/pkg/{name}"), File);
        assert!(package.entries.contains(&expected), "{:?}", package.entries);
    }
    let sub = w.list(cwd, Some("sub")).unwrap().entries;
    assert!(sub.contains(&entry("sub/.gitignore", File)), "{sub:?}");
    assert!(sub.contains(&ignored("sub/dist", Directory)), "{sub:?}");
    assert_eq!(
        w.list(cwd, Some("sub/dist")).unwrap().entries,
        vec![ignored("sub/dist/out.js", File)]
    );
    assert!(w.list(cwd, Some("empty")).unwrap().entries.is_empty());
}

#[test]
fn refuses_to_list_outside_or_inside_git() {
    let project = temp();
    let outside = temp();
    put(&project.path, ".git/HEAD", "");
    put(&outside.path, "repo/.git/HEAD", "");
    link_dir(
        &at(&outside.path, "repo/.git"),
        &at(&project.path, "external"),
    );
    let w = workspaces();
    for folder in [
        "../",
        "..",
        outside.path.as_str(),
        ".git",
        ".GIT",
        "missing",
        "external",
        "//attacker.test/s",
    ] {
        assert!(w.list(&project.path, Some(folder)).is_err(), "{folder}");
    }
}

#[test]
fn lists_folder_links_as_folders() {
    let project = temp();
    let outside = temp();
    let cwd = &project.path;
    put(cwd, "realdir/nested.txt", "");
    put(&outside.path, "outside.txt", "");
    link_dir(&at(cwd, "realdir"), &at(cwd, "linkdir"));
    link_dir(&outside.path, &at(cwd, "outside-link"));
    let w = workspaces();
    let root = w.list(cwd, Some("")).unwrap().entries;
    assert_eq!(paths(&root), ["linkdir", "outside-link", "realdir"]);
    assert_eq!(
        w.list(cwd, Some("linkdir")).unwrap().entries,
        vec![entry("linkdir/nested.txt", EntryKind::File)]
    );
    assert_eq!(
        w.list(cwd, Some("outside-link")).unwrap().entries,
        vec![entry("outside-link/outside.txt", EntryKind::File)]
    );
    // Search does not walk through a link that leaves the project.
    let all = search(&w, cwd, "", None);
    assert!(all.contains(&"linkdir".to_owned()), "{all:?}");
    assert!(!all.iter().any(|p| p.contains("outside")), "{all:?}");
}

#[test]
fn indexes_binary_files_and_filters_images() {
    let project = temp();
    let cwd = &project.path;
    let images = ["photo.jpeg", "photo.jpg", "photo.png"];
    let all = [
        "archive.zip",
        "data.bin",
        "document.pdf",
        "notes.txt",
        "photo.jpeg",
        "photo.jpg",
        "photo.png",
    ];
    for name in all {
        put(cwd, name, b"\0binary contents\n");
    }
    let w = workspaces();
    let listed = w.list(cwd, None).unwrap();
    assert_eq!(
        sorted(listed.entries.into_iter().map(|e| e.path).collect()),
        all
    );
    assert_eq!(sorted(search(&w, cwd, "", Some(EntryKind::File))), all);
    let found = w.search(cwd, "", 100, None, true).unwrap();
    assert!(!found.truncated);
    assert_eq!(
        sorted(found.entries.into_iter().map(|e| e.path).collect()),
        images
    );
}

#[test]
fn lists_ignored_files_with_sizes() {
    let project = repository();
    let cwd = &project.path;
    put(cwd, ".gitignore", "node_modules/\n.env*\n");
    put(cwd, ".env", "A=1");
    put(cwd, "apps/web/index.ts", "y");
    run_git(cwd, &["add", "apps/web/index.ts"]);
    put(cwd, "apps/web/.env.local", "B=22");
    put(cwd, "node_modules/pkg/index.js", "x");
    let found = workspaces().list_ignored_files(cwd, None).unwrap();
    let files: Vec<(&str, u64)> = found
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.byte_length))
        .collect();
    assert_eq!(files, [(".env", 3), ("apps/web/.env.local", 4)]);
    assert!(!found.truncated);
}

#[test]
fn filters_by_kind_before_limiting() {
    let project = temp();
    put(&project.path, "src/index.ts", "");
    put(&project.path, "src/internal.ts", "");
    let found = workspaces()
        .search(&project.path, "src", 1, Some(EntryKind::File), false)
        .unwrap();
    assert_eq!(found.entries.len(), 1);
    assert_eq!(found.entries[0].kind, EntryKind::File);
    assert!(found.truncated);
}

#[test]
fn takes_glob_characters_in_a_query_literally() {
    let project = temp();
    let cwd = &project.path;
    for name in [
        "src/app/game/[id]/index.tsx",
        "src/foo{bar}.ts",
        "src/main.ts",
        "src/notes.md",
    ] {
        put(cwd, name, "");
    }
    let w = workspaces();
    let find = |query: &str| sorted(search(&w, cwd, query, None));
    for query in ["game/[i", "game/[id]"] {
        assert!(
            find(query).contains(&"src/app/game/[id]/index.tsx".to_owned()),
            "{query}"
        );
    }
    assert!(find("foo{bar}.ts").contains(&"src/foo{bar}.ts".to_owned()));
    assert_eq!(
        find("*.{ts,tsx}"),
        [
            "src/app/game/[id]/index.tsx",
            "src/foo{bar}.ts",
            "src/main.ts"
        ]
    );
    assert_eq!(find("*.{ts}"), ["src/foo{bar}.ts", "src/main.ts"]);
    assert_eq!(find("src/{main}.ts"), ["src/main.ts"]);
    assert_eq!(find("src/{foo{bar},notes}.md"), ["src/notes.md"]);
    assert!(find(&format!("{}*b", "*a".repeat(12))).is_empty());
    let nested = format!("*{}a{}", "{".repeat(20_000), "}".repeat(20_000));
    assert!(find(&nested).is_empty());
}

#[test]
fn keeps_the_case_of_glob_words() {
    let project = temp();
    let cwd = &project.path;
    for name in [
        "README.md",
        "src/Components/Button.tsx",
        "src/Components/Modal.tsx",
        "src/index.ts",
    ] {
        put(cwd, name, "");
    }
    let w = workspaces();
    let find = |query: &str| sorted(search(&w, cwd, query, Some(EntryKind::File)));
    assert_eq!(find("*README*"), ["README.md"]);
    assert_eq!(
        find("src/Components/*.tsx"),
        ["src/Components/Button.tsx", "src/Components/Modal.tsx"]
    );
    assert_eq!(find("*.TS"), ["src/index.ts"]);
    assert_eq!(find("Readme"), ["README.md"]);
}

#[test]
fn leaves_out_what_git_ignores() {
    let project = repository();
    let cwd = &project.path;
    put(cwd, ".gitignore", ".convex/\nconvex/\nignored.txt\n");
    put(cwd, "src/keep.ts", "export {};");
    put(cwd, "ignored.txt", "ignore me");
    put(cwd, ".convex/local-storage/data.json", "{}");
    put(cwd, "convex/UOoS-l/modules/data.json", "{}");
    put(cwd, ".git/info/exclude", "info-excluded.txt\n");
    put(cwd, "info-excluded.txt", "ignore me");
    put(cwd, ".git/configured-excludes", "configured-excluded.txt\n");
    run_git(
        cwd,
        &["config", "core.excludesFile", ".git/configured-excludes"],
    );
    put(cwd, "configured-excluded.txt", "ignore me");
    let found = search(&workspaces(), cwd, "", None);
    assert!(found.contains(&"src".to_owned()) && found.contains(&"src/keep.ts".to_owned()));
    for name in [
        "ignored.txt",
        "info-excluded.txt",
        "configured-excluded.txt",
    ] {
        assert!(!found.contains(&name.to_owned()), "{name} in {found:?}");
    }
    assert!(
        !found
            .iter()
            .any(|p| p.starts_with(".convex/") || p.starts_with("convex/"))
    );
}

#[test]
fn leaves_out_the_git_file_of_a_worktree_or_submodule() {
    let project = temp();
    let git_dirs = temp();
    let cwd = &project.path;
    run_git(
        cwd,
        &[
            "init",
            &format!("--separate-git-dir={}/root", git_dirs.path),
        ],
    );
    run_git(
        cwd,
        &[
            "init",
            &format!("--separate-git-dir={}/sub", git_dirs.path),
            "vendor/sub",
        ],
    );
    put(cwd, ".gitmodules", "");
    put(cwd, "vendor/sub/lib.ts", "export {};");
    let found = search(&workspaces(), cwd, "git", None);
    assert!(found.contains(&".gitmodules".to_owned()), "{found:?}");
    assert!(!found.contains(&".git".to_owned()) && !found.contains(&"vendor/sub/.git".to_owned()));
}

#[test]
fn finds_files_of_nested_worktrees() {
    let project = repository();
    let cwd = &project.path;
    put(cwd, ".gitignore", ".worktrees/\nwt/\n");
    commit(cwd);
    let w = workspaces();
    assert!(search(&w, cwd, "src/only.ts", None).is_empty());
    run_git(cwd, &["worktree", "add", ".worktrees/x"]);
    run_git(cwd, &["worktree", "add", ".worktrees/xyz"]);
    put(cwd, ".worktrees/x/src/only.ts", "");
    put(cwd, ".worktrees/xyz/src/only.ts", "");
    w.refresh(cwd);
    let find = |query: &str| sorted(search(&w, cwd, query, Some(EntryKind::File)));
    assert_eq!(
        find(".worktrees/x/src/only.ts"),
        [".worktrees/x/src/only.ts"]
    );
    #[cfg(windows)]
    assert_eq!(
        find(r".worktrees\x\src\only.ts"),
        [".worktrees/x/src/only.ts"]
    );
    put(cwd, ".worktrees/x/.worktrees/x/inner.ts", "");
    assert_eq!(
        find(".worktrees/x/inner.ts"),
        [".worktrees/x/.worktrees/x/inner.ts"]
    );
    assert_eq!(
        find("src/only.ts"),
        [".worktrees/x/src/only.ts", ".worktrees/xyz/src/only.ts"]
    );
}

fn contents(w: &Workspaces, cwd: &str, query: &str, flags: [bool; 3]) -> ContentMatches {
    let [case_sensitive, whole_word, use_regex] = flags;
    w.search_contents(
        cwd,
        &ContentQuery {
            query: query.to_owned(),
            limit: 100,
            case_sensitive,
            whole_word,
            use_regex,
        },
    )
    .unwrap()
}

#[test]
fn searches_contents_with_lines_and_ranges() {
    let project = temp();
    let cwd = &project.path;
    put(
        cwd,
        "src/shapes.ts",
        "export const square = 4;\nexport const Square = 16;\nexport const squareSize = 8;\n",
    );
    put(cwd, "src/other.ts", "const circle = true;\n");
    let found = contents(&workspaces(), cwd, "Square", [false, true, false]);
    let lines: Vec<(&str, u64)> = found
        .matches
        .iter()
        .map(|m| (m.path.as_str(), m.line_number))
        .collect();
    assert_eq!(lines, [("src/shapes.ts", 1), ("src/shapes.ts", 2)]);
    let range = &found.matches[0].match_ranges;
    assert_eq!((range.len(), range[0].start, range[0].end), (1, 13, 19));
    assert!(!found.truncated);
}

#[test]
fn content_search_honours_case_and_ignore_rules() {
    let project = repository();
    let cwd = &project.path;
    put(cwd, ".gitignore", "ignored.txt\n");
    put(cwd, "src/keep.ts", "square\nSquare\n");
    put(cwd, "ignored.txt", "Square\n");
    put(cwd, ".git/info/exclude", "info-excluded.txt\n");
    put(cwd, "info-excluded.txt", "Square\n");
    let found = contents(&workspaces(), cwd, "Square", [true, false, false]);
    assert_eq!(found.matches.len(), 1);
    assert_eq!(
        (found.matches[0].path.as_str(), found.matches[0].line_number),
        ("src/keep.ts", 2)
    );
}

#[test]
fn an_invalid_regex_is_searched_as_text() {
    let project = temp();
    put(&project.path, "src/calls.ts", "call(Foo(bar));\n");
    let found = contents(&workspaces(), &project.path, "foo(", [false, false, true]);
    assert!(found.regex_fallback_error.is_some());
    let range = &found.matches[0].match_ranges[0];
    assert_eq!((found.matches.len(), range.start, range.end), (1, 5, 9));
}

#[test]
fn a_change_on_disk_shows_without_a_refresh() {
    let project = temp();
    let cwd = &project.path;
    put(cwd, "src/notes.ts", "const needle = 1;\n");
    let w = workspaces();
    assert_eq!(search(&w, cwd, "later", None), Vec::<String>::new());
    put(cwd, "src/later.ts", "const needle = 2;\n");
    let started = std::time::Instant::now();
    while search(&w, cwd, "later", None).is_empty() {
        assert!(
            started.elapsed().as_secs() < 10,
            "the watcher reported nothing"
        );
        std::thread::yield_now();
    }
    assert_eq!(
        contents(&w, cwd, "needle", [true, false, false])
            .matches
            .len(),
        2
    );
}

#[test]
fn browses_folders_with_hidden_and_numeric_order() {
    let project = temp();
    let cwd = &project.path;
    for name in [
        ".config/a",
        "config/a",
        "item10/a",
        "item2/a",
        "item1/a",
        "plain.txt",
    ] {
        put(cwd, name, "");
    }
    let outside = temp();
    link_dir(&outside.path, &at(cwd, "personal"));
    let w = workspaces();
    let with_separator = format!("{cwd}{}", std::path::MAIN_SEPARATOR);
    let all = w.browse(&with_separator, None).unwrap();
    let names: Vec<&str> = all.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(
        names,
        [".config", "config", "item1", "item2", "item10", "personal"]
    );
    let hidden = w.browse(&format!("{with_separator}.c"), None).unwrap();
    assert_eq!(&hidden.parent_path, cwd);
    assert_eq!(hidden.entries.len(), 1);
    assert_eq!(hidden.entries[0].full_path, at(cwd, ".config"));
    assert!(w.browse("./x", None).is_err());
}
