//! `vanish.json`, project icons and the repositories inside a project folder.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::*;
use vanish_workspace::favicon::Favicons;
use vanish_workspace::folders::{self, FolderSource};
use vanish_workspace::project;
use vanish_workspace::types::TrackedFolder;

fn icon(cwd: &str) -> Option<String> {
    Favicons::new("").resolve(cwd, None).unwrap()
}

/// A project holding `files`, and the icon found in it as a relative path.
fn found(files: &[(&str, &str)]) -> Option<String> {
    let project = temp();
    for (name, contents) in files {
        put(&project.path, name, contents);
    }
    icon(&project.path).map(|path| path[project.path.len() + 1..].replace('\\', "/"))
}

#[test]
fn a_bad_utf8_byte_does_not_hide_the_project_settings() {
    let project = temp();
    put(
        &project.path,
        "vanish.json",
        b"{\"iconPath\":\"brand/\xff.svg\"}",
    );
    let file = project::load(&project.path).unwrap();
    assert_eq!(file.icon_path.as_deref(), Some("brand/\u{fffd}.svg"));
}

#[test]
fn icons_come_from_the_project_file_then_well_known_places() {
    let mark = found(&[
        ("vanish.json", r#"{ "iconPath": "brand/mark.svg" }"#),
        ("brand/mark.svg", "<svg/>"),
        ("favicon.svg", "<svg/>"),
    ]);
    assert_eq!(mark.as_deref(), Some("brand/mark.svg"));
    for (files, expected) in [
        (
            vec![("web/public/favicon.svg", "")],
            "web/public/favicon.svg",
        ),
        (vec![("static/favicon.png", "")], "static/favicon.png"),
        (
            vec![("src/lib/assets/favicon.svg", "")],
            "src/lib/assets/favicon.svg",
        ),
        (
            vec![("static/favicon.svg", ""), ("public/favicon.ico", "")],
            "public/favicon.ico",
        ),
        (
            vec![
                ("static/favicon.svg", ""),
                ("index.html", r#"<link rel="icon" href="/brand.svg">"#),
                ("public/brand.svg", ""),
            ],
            "public/brand.svg",
        ),
        (
            vec![
                ("web/index.html", r#"<link rel="icon" href="/brand.svg">"#),
                ("web/public/brand.svg", ""),
            ],
            "web/public/brand.svg",
        ),
    ] {
        assert_eq!(found(&files).as_deref(), Some(expected), "{files:?}");
    }
}

#[test]
fn a_chosen_icon_may_be_outside_the_project_but_a_declared_one_may_not() {
    let project = temp();
    let pictures = temp();
    let custom = put(&pictures.path, "custom.png", "image");
    let resolved = Favicons::new("")
        .resolve(&project.path, Some(&custom))
        .unwrap();
    assert_eq!(resolved, Some(custom));

    let parent = temp();
    let cwd = mkdir(&parent.path, "a/app");
    put(&parent.path, "a/secret.svg", "<svg/>");
    put(&parent.path, "outside.svg", "<svg/>");
    put(&cwd, "vanish.json", r#"{ "iconPath": "../secret.svg" }"#);
    put(
        &cwd,
        "index.html",
        r#"<link rel="icon" href="../../outside.svg"><link rel="icon" href="/%2e%2e%2f%2e%2e%2foutside.svg">"#,
    );
    put(
        &cwd,
        "src/index.html",
        r#"<link rel="icon" href="../../outside.svg">"#,
    );
    assert_eq!(icon(&cwd), None);
}

#[test]
fn icon_links_in_html() {
    let data = format!(
        r#"<link rel="icon" href="data:image/png;base64,{}">"#,
        "A".repeat(5000)
    );
    let page = format!(
        "{data}\n{}",
        [
            "https://cdn.example.com/icon.svg",
            "/missing.svg",
            "//cdn.example.com/icon.svg",
            "/index.html/icon.svg",
            "/a%00b.svg",
            "/brand/logo.svg#mark",
            "/brand/late.svg",
        ]
        .map(|href| format!(r#"<link rel="icon" href="{href}">"#))
        .join("\n")
    );
    let project = temp();
    let p = &project.path;
    put(p, "index.html", page);
    put(p, "public/brand/logo.svg", "");
    put(p, "public/brand/late.svg", "");
    put(p, "public/cdn.example.com/icon.svg", "");
    put(p, "web/favicon.png", "flutter");
    let cache = Favicons::new("");
    assert_eq!(
        cache.resolve(p, None).unwrap(),
        Some(at(p, "public/brand/logo.svg"))
    );
    // A remembered icon whose folder became a file falls back instead of failing.
    std::fs::remove_dir_all(at(p, "public")).unwrap();
    put(p, "public", "not a folder");
    assert_eq!(
        cache.resolve(p, None).unwrap(),
        Some(at(p, "web/favicon.png"))
    );

    let one = |page: &str, others: &[&str]| {
        let mut files = vec![("index.html", page)];
        files.extend(others.iter().map(|name| (*name, "x")));
        found(&files)
    };
    assert_eq!(
        one(
            r#"<link rel="icon" href=" brand/custom.svg ">"#,
            &["brand/custom.svg"]
        )
        .as_deref(),
        Some("brand/custom.svg")
    );
    let cases = [
        "<link rel=\"apple-touch-icon\" href=\"touch.css\"><link rel=\"icon's\" href=\"touch.css\"><link rel=\"Icon\tshortcut\" href=\"brand.svg\">",
        r#"<link rel=stylesheet data-rel=icon href=app.css><link href=app.css rel=icon/><link rel=icon href={icon} /><link rel=icon data-href=app.css title="href=app.css" href=brand.svg/>"#,
        r#"<link rel="icon" title='preview href=app.css < primary' media="(width > 600px)" href="brand.svg">"#,
        r#"<link rel=stylesheet title=O'Reilly><link rel="icon" href="brand.svg"><!-- it's -->"#,
        r#"<!-- <link rel="icon" href="app.css"> --><!--><link rel="icon" href="brand.svg">"#,
    ];
    for page in cases {
        let resolved = one(page, &["brand.svg", "app.css", "touch.css"]);
        assert_eq!(resolved.as_deref(), Some("brand.svg"), "{page}");
    }
    assert_eq!(
        one(
            r#"<link rel="icon" href="/team%20mark.svg">"#,
            &["public/team mark.svg"]
        )
        .as_deref(),
        Some("public/team mark.svg")
    );
    assert_eq!(
        one(
            r#"<link rel="icon" href="/100%.svg">"#,
            &["public/100%.svg"]
        )
        .as_deref(),
        Some("public/100%.svg")
    );
}

#[test]
fn icon_links_with_character_references() {
    for (href, file, rel) in [
        ("/brand/logo.svg&#35;mark", "logo.svg", "icon"),
        (
            "/brand/design&amp;dev.svg&#x3f;v=2",
            "design&dev.svg",
            "icon",
        ),
        ("/brand/logo%23mark.svg&quest;v=2", "logo#mark.svg", "icon"),
        ("/brand/&#128;.svg", "\u{20ac}.svg", "icon"),
        ("/brand/design&amp-dev.svg", "design&-dev.svg", "icon"),
        ("/brand/a&copy=b.svg", "a&copy=b.svg", "icon"),
        ("/brand/&ampdev.svg", "&ampdev.svg", "icon"),
        ("/brand/&apos.svg", "&apos.svg", "icon"),
        ("/brand/primary.svg", "primary.svg", "ic&#111;n"),
        ("/brand/secondary.svg", "secondary.svg", "shortcut&Tab;icon"),
    ] {
        let page = format!(r#"<link rel="{rel}" href="{href}">"#);
        let name = format!("public/brand/{file}");
        let resolved = found(&[("index.html", &page), (&name, "x")]);
        assert_eq!(resolved.as_deref(), Some(name.as_str()), "{href}");
    }
}

#[test]
fn icon_links_in_source_files() {
    let jsx = r#"<link rel="shortcut&Tab;icon" href="/brand/other.svg" /><link rel="icon" href="/brand/a&amp-b.svg" />"#;
    let resolved = found(&[
        ("app/root.tsx", jsx),
        ("public/brand/other.svg", ""),
        ("public/brand/a&amp-b.svg", ""),
    ]);
    assert_eq!(resolved.as_deref(), Some("public/brand/a&amp-b.svg"));

    // A regex holding `/*` must not hide the live declarations from the comment scan.
    let commented = r#"const special = /[/*]/;
if (import.meta.env.DEV) /[/*]/.test("x");
// { rel: "icon", href: "/old.svg" },
export const links = () => [
  { rel: "icon", href: "/current.svg" /* primary */ },
  { rel: "icon", href: "/secondary.svg" },
];
export const Head = () => <head>{/* <link rel="icon" href="/old.svg" /> */}</head>;"#;
    let resolved = found(&[
        ("app/root.tsx", commented),
        ("public/old.svg", ""),
        ("public/current.svg", ""),
        ("public/secondary.svg", ""),
    ]);
    assert_eq!(resolved.as_deref(), Some("public/current.svg"));

    let links = r#"const links = [{ rel: "icon" }, { rel: "icon", href: "/brand/logo.svg" }];"#;
    let resolved = found(&[("src/root.tsx", links), ("public/brand/logo.svg", "")]);
    assert_eq!(resolved.as_deref(), Some("public/brand/logo.svg"));
}

#[test]
fn the_project_file_is_lenient_about_comments_only() {
    let file = project::parse(
        "\u{feff}{\n// note\n\"iconPath\": \" a//b.svg \", /* x */\n\"scripts\": [{\"name\":\"n\",\"command\":\"c\",\"async\":false,},],\n\"extra\": 1,\n}",
    )
    .unwrap();
    assert_eq!(file.icon_path.as_deref(), Some("a//b.svg"));
    let scripts = file.scripts.unwrap();
    assert_eq!((scripts.len(), scripts[0].run_async), (1, Some(false)));
    for broken in [
        "[]",
        "{,}",
        "{\"scripts\": [,]}",
        "{\"iconPath\": null}",
        "{\"iconPath\": \"  \"}",
        "{\"worktreeSubmodules\": \"all\"}",
        "{\"scripts\": [{\"name\": \"n\"}]}",
        "{\"scripts\": [[\"n\", \"c\"]]}",
        "{ /* open",
    ] {
        assert!(project::parse(broken).is_none(), "{broken}");
    }
}

#[test]
fn gitmodules_are_read_as_git_reads_them() {
    let text = [
        "[include]",
        "\tpath = extra/repo",
        "[submodule \"sub\"]",
        "\tpath = unrelated",
        "\tpath = sub",
        "[submodule \"hash\"]",
        "\tpath = libs/hash # pinned",
        "[submodule \"semi\"]",
        "\tpath = libs/semi ; pinned",
        "[submodule \"quoted\"]",
        "\tpath = \"libs/a#b\"",
        "[submodule \"cont\"]",
        "\tpath = libs/\\",
        "cont",
        "[submodule \"inline\"] path = libs/inline",
        "[submodule \"joined\"]",
        "\turl = https://example.test/joined.git\\",
        "\tpath = extra/joined",
    ]
    .join("\r\n");
    assert_eq!(
        folders::gitmodules_paths(&text),
        [
            "sub",
            "libs/hash",
            "libs/semi",
            "libs/a#b",
            "libs/cont",
            "libs/inline"
        ]
    );
}

#[test]
fn scans_child_repositories_and_code_workspace_folders() {
    let tmp = temp();
    let root = mkdir(&tmp.path, "wrapper");
    let outside = at(&tmp.path, "outside");
    let cut = format!("{}\u{1f680}", "a".repeat(127));
    let flag = format!("{}\u{1f1e9}\u{1f1ea}", "c".repeat(126));
    for folder in [
        ".git",
        "api/.git",
        "web/.git",
        "unrelated/.git",
        "sub/.git",
        "extra/repo/.git",
        " notes",
        "notes",
        "src/svc/.git",
        "tree",
        ".hidden/.git",
        ".cache/inner/.git",
        "node_modules/.git",
        "../outside/.git",
    ] {
        mkdir(&root, folder);
    }
    mkdir(&root, &format!("{cut}/.git"));
    mkdir(&root, &format!("{flag}/.git"));
    link_dir(&outside, &at(&root, "linked"));
    link_dir(&root, &at(&root, "self"));
    put(
        &root,
        "tree/.git",
        format!("gitdir: {}\n", at(&root, "api/.git/worktrees/tree")),
    );
    put(&root, ".gitmodules", "[submodule \"sub\"]\n\tpath = sub\n");
    put(&root, "old.code-workspace", "{ this file is incomplete");
    put(&root, "settings.code-workspace", "{ \"settings\": {} }");
    let gone: String = (0..130)
        .map(|i| format!("{{ \"path\": \"gone-{i}\" }},"))
        .collect();
    put(
        &root,
        "team.code-workspace",
        format!(
            "{{ // comment\n \"folders\": [ {gone}
              {{ \"path\": \"api\", \"name\": \"API\" }},
              {{ \"path\": \" notes\", \"name\": \"Intended\" }},
              {{ \"path\": \"notes \", \"name\": \"TrailingSpace\" }},
              {{ \"path\": \"notes\" }},
              {{ \"path\": \"../outside\" }},
              {{ \"path\": \".\" }},
            ], }}"
        ),
    );
    let scan = folders::scan(&format!("{root}{}", std::path::MAIN_SEPARATOR), "").unwrap();
    assert_eq!(scan.workspace_root, root);
    assert!(scan.is_git_repository);
    assert_eq!(
        scan.code_workspace_file,
        Some(at(&root, "team.code-workspace"))
    );
    let listed: Vec<(String, &str, bool, bool)> = scan
        .folders
        .iter()
        .map(|f| {
            (
                f.path.clone(),
                f.name.as_str(),
                f.is_git_repository,
                f.source == FolderSource::CodeWorkspace,
            )
        })
        .collect();
    let a = "a".repeat(127);
    let c = "c".repeat(126);
    assert_eq!(
        listed,
        [
            (at(&root, "api"), "API", true, true),
            (at(&root, " notes"), "Intended", false, true),
            (at(&root, "notes"), "notes", false, true),
            (outside.clone(), "outside", true, true),
            (at(&root, ".hidden"), ".hidden", true, false),
            (at(&root, &cut), a.as_str(), true, false),
            (at(&root, &flag), c.as_str(), true, false),
            (at(&root, "extra/repo"), "repo", true, false),
            (at(&root, "src/svc"), "svc", true, false),
            (at(&root, "unrelated"), "unrelated", true, false),
            (at(&root, "web"), "web", true, false),
        ]
    );
    assert!(folders::scan(&at(&root, "gone"), "").is_err());
}

fn separate_git_directory(path: &str) {
    mkdir(path, "objects");
    mkdir(path, "refs");
    put(path, "HEAD", "ref: refs/heads/main\n");
}

#[test]
fn discovers_repositories_from_disk() {
    let tmp = temp();
    let root = mkdir(&tmp.path, "wrapper");
    for folder in [
        "src/api/.git",
        "src/notes",
        "docs/.git",
        "vendor/big/.git",
        "tree",
        "separate",
    ] {
        mkdir(&root, folder);
    }
    let git_dir = at(&tmp.path, "metadata");
    separate_git_directory(&git_dir);
    put(&root, "separate/.git", "gitdir: ../../metadata\n");
    mkdir(&tmp.path, ".git");
    put(
        &tmp.path,
        ".gitmodules",
        "[submodule \"submodule\"]\n\tpath = wrapper/submodule\n",
    );
    put(&root, "submodule/.git", "gitdir: ../../metadata\n");
    put(
        &root,
        "tree/.git",
        format!("gitdir: {}\n", at(&root, "docs/.git/worktrees/tree")),
    );
    put(
        &root,
        "team.code-workspace",
        r#"{"folders":[{"path":"tree"}]}"#,
    );
    let outside = temp();
    mkdir(&outside.path, ".git");
    link_dir(&outside.path, &at(&root, "linked"));
    put(
        &root,
        "vanish.json",
        r#"{"ignoreRepositories":["vendor/big"]}"#,
    );
    let names = |found: &[TrackedFolder]| -> Vec<(String, String)> {
        found
            .iter()
            .map(|f| (f.name.clone(), f.path.clone()))
            .collect()
    };
    let expected =
        |names: [(&str, &str); 3]| names.map(|(name, path)| (name.to_owned(), at(&root, path)));
    let found = folders::discover(&root, "");
    assert_eq!(
        names(&found),
        expected([
            ("docs", "docs"),
            ("separate", "separate"),
            ("api", "src/api")
        ])
    );

    let tracked = [
        TrackedFolder {
            path: at(&root, "gone"),
            name: "gone".to_owned(),
            discovered: Some(true),
        },
        TrackedFolder {
            path: outside.path.clone(),
            name: "Outside".to_owned(),
            discovered: None,
        },
    ];
    let merged = folders::merge(found, &tracked);
    assert_eq!(merged.len(), 4);
    assert_eq!(merged[3].name, "Outside");

    mkdir(&root, "src/web/.git");
    std::fs::remove_dir_all(at(&root, "src/api")).unwrap();
    let found = folders::discover(&root, "");
    assert_eq!(
        names(&found),
        expected([
            ("docs", "docs"),
            ("separate", "separate"),
            ("web", "src/web")
        ])
    );
}

#[test]
fn discovery_leaves_out_mix_dependencies_and_ignored_folders() {
    let project = temp();
    let p = &project.path;
    put(p, "mix.exs", "");
    for folder in [".git", "deps/heroicons/.git", "code/.git"] {
        mkdir(p, folder);
    }
    let found = folders::discover(p, "");
    assert_eq!(
        found.iter().map(|f| &f.path).collect::<Vec<_>>(),
        [&at(p, "code")]
    );

    let project = temp();
    let p = &project.path;
    for folder in [
        "apps/web/.git",
        "packages/big/.git",
        "packages/small/.git",
        "vendor/a/.git",
    ] {
        mkdir(p, folder);
    }
    put(
        p,
        "vanish.json",
        r#"{"ignoreRepositories":["vendor","packages/big"]}"#,
    );
    let found: Vec<String> = folders::discover(p, "")
        .into_iter()
        .map(|f| f.path)
        .collect();
    assert_eq!(found, [at(p, "apps/web"), at(p, "packages/small")]);
    put(p, "vanish.json", r#"{"ignoreRepositories":["."]}"#);
    assert!(folders::discover(p, "").is_empty());
}

#[test]
fn folder_states_and_thread_submodules() {
    let project = temp();
    let p = &project.path;
    mkdir(p, "plain");
    let empty = mkdir(p, "empty");
    run_git(&empty, &["init"]);
    let tracked = |name: &str| TrackedFolder {
        path: at(p, name),
        name: name.to_owned(),
        discovered: None,
    };
    let states = folders::classify(
        &SystemGit,
        vec![tracked("plain"), tracked("empty"), tracked("no")],
    );
    let states: Vec<String> = states
        .iter()
        .map(|s| format!("{:?} {:?}", s.state, s.has_commits))
        .collect();
    assert_eq!(states, ["Plain None", "Git Some(false)", "Missing None"]);

    put(
        p,
        ".gitmodules",
        "[submodule \"a\"]\n path = libs/a\n[submodule \"x\"]\n path = ../x\n",
    );
    mkdir(p, "libs/a/.git");
    put(p, "libs/a/.gitmodules", "[submodule \"b\"]\n path = b\n");
    mkdir(p, "libs/a/b/.git");
    let found = folders::thread_submodules(&[(p.clone(), p.clone())]);
    let paths: Vec<&str> = found.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, [at(p, "libs/a"), at(p, "libs/a/b")]);
}
